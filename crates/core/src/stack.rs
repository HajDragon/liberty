//! The one object the app talks to: settings plus running services.

use crate::{
    catalog, certs,
    config::{self, NginxInput},
    hosts,
    services::{Cmd, Launch, State, Supervisor},
    settings::{Settings, Site},
    sites::{self, SiteInfo},
    util::{command, port_free, run, slashes, stamp, tail, text, unprotect, write_atomic, Root},
};
use anyhow::{anyhow, bail, Context, Result};
use base64::{engine::general_purpose::STANDARD, Engine};
use serde::Serialize;
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    sync::{Mutex, MutexGuard},
};

pub const DATABASES: [&str; 3] = ["mysql", "mariadb", "postgres"];
const PG_MARK: &str = "# liberty include";

#[derive(Serialize)]
pub struct Status {
    pub id: String,
    pub label: String,
    pub state: State,
    pub version: String,
    pub port: u16,
    pub enabled: bool,
    pub installed: bool,
    pub pid: Option<u32>,
    pub message: String,
}

pub struct Stack {
    pub root: Root,
    settings: Mutex<Settings>,
    pub services: Supervisor,
    /// Serialises config changes so two saves cannot interleave.
    changes: Mutex<()>,
    /// Sites with a public address, and the local port each is served on for it.
    shares: Mutex<BTreeMap<String, u16>>,
}

fn label(id: &str) -> String {
    match id {
        "nginx" => "Nginx".into(),
        "mysql" => "MySQL".into(),
        "mariadb" => "MariaDB".into(),
        "postgres" => "PostgreSQL".into(),
        "mailpit" => "Mailpit".into(),
        "redis" => "Redis".into(),
        "meilisearch" => "Meilisearch".into(),
        "rustfs" => "RustFS".into(),
        _ => id.replace("php:", "PHP "),
    }
}

const PHOTO: &str = "data:image/webp;base64,";

impl Stack {
    pub(crate) fn shared(&self) -> std::sync::MutexGuard<'_, BTreeMap<String, u16>> {
        self.shares.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Settings and paths only: takes over no server and tidies nothing.
    pub fn load(root: PathBuf) -> Result<Stack> {
        let root = Root(root);
        let settings = Settings::load(&root)?;
        Ok(Stack {
            services: Supervisor::new(root.clone()),
            root,
            settings: Mutex::new(settings),
            changes: Mutex::new(()),
            shares: Mutex::default(),
        })
    }

    pub fn open(root: PathBuf) -> Result<Stack> {
        Root(root.clone()).create_all()?;
        let stack = Stack::load(root)?;
        let index = stack.root.www().join("index.php");
        if !index.exists() && !stack.root.www().join("index.html").exists() {
            write_atomic(&index, include_str!("welcome.php"))?;
        }
        stack.adopt();
        stack.write_bridge()?;
        // Dev servers die with the app, but after a crash their marker file remains.
        for site in stack.sites().into_iter().filter(|s| s.laravel) {
            if crate::processes::stale_hot(&site.dir) {
                let _ = fs::remove_file(site.dir.join("public/hot"));
            }
        }
        Ok(stack)
    }

    fn adopt(&self) {
        for id in DATABASES.into_iter().chain(["redis"]) {
            if let Ok(launch) = self.launch(id) {
                self.services.adopt(id, &launch);
            }
        }
    }

    fn lock(&self) -> MutexGuard<'_, Settings> {
        self.settings.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn settings(&self) -> Settings {
        self.lock().clone()
    }

    /// Change settings that need no validation or restart.
    pub fn update(&self, change: impl FnOnce(&mut Settings)) -> Result<()> {
        let mut s = self.lock();
        let mut new = s.clone();
        change(&mut new);
        new.save(&self.root)?;
        *s = new;
        Ok(())
    }

    // ---------- the user's own background photo ----------

    pub fn set_background(&self, id: &str) -> Result<()> {
        // The id becomes part of a style in the window.
        if !id.chars().all(|c| c.is_ascii_lowercase() || c == '-') {
            bail!("unknown background");
        }
        self.update(|s| s.background = id.into())
    }

    /// Keeps the picture inside Liberty's folder and selects it; `None` removes it.
    /// The window has already shrunk it and re-saved it as WebP.
    pub fn set_photo(&self, data: Option<&str>) -> Result<()> {
        let file = self.root.config().join("background.webp");
        let Some(data) = data else {
            if file.exists() {
                std::fs::remove_file(&file)?;
            }
            return self.set_background("");
        };
        let bytes = data.strip_prefix(PHOTO).and_then(|b| STANDARD.decode(b).ok()).context("not a WebP picture")?;
        if bytes.len() > 8 << 20
            || bytes.get(..4) != Some(b"RIFF".as_slice())
            || bytes.get(8..12) != Some(b"WEBP".as_slice())
        {
            bail!("not a WebP picture of at most 8 MB");
        }
        write_atomic(&file, bytes)?;
        self.set_background("custom")
    }

    pub fn photo(&self) -> Option<String> {
        let bytes = std::fs::read(self.root.config().join("background.webp")).ok()?;
        Some(format!("{PHOTO}{}", STANDARD.encode(bytes)))
    }

    // ---------- versions ----------

    /// Installed PHP, newest patch of each series, newest first.
    pub fn php_versions(&self) -> Vec<String> {
        let mut seen = Vec::new();
        catalog::installed(&self.root, "php")
            .into_iter()
            .filter(|v| {
                let series = catalog::series("php", v);
                let new = !seen.contains(&series);
                seen.push(series);
                new
            })
            .collect()
    }

    fn version_with(&self, s: &Settings, id: &str) -> Option<String> {
        if let Some(series) = id.strip_prefix("php:") {
            let pinned = s.php.get(series).map(|p| p.version.clone()).unwrap_or_default();
            let all: Vec<String> = catalog::installed(&self.root, "php")
                .into_iter()
                .filter(|v| catalog::series("php", v) == series)
                .collect();
            return all.iter().find(|v| **v == pinned).or_else(|| all.first()).cloned();
        }
        let all = catalog::installed(&self.root, id);
        let pinned = s.server(id).map(|s| s.version.as_str()).unwrap_or("");
        all.iter().find(|v| *v == pinned).or_else(|| all.first()).cloned()
    }

    pub fn version(&self, id: &str) -> Option<String> {
        self.version_with(&self.settings(), id)
    }

    fn need_version(&self, s: &Settings, id: &str) -> Result<String> {
        self.version_with(s, id).ok_or_else(|| anyhow!("{} is not installed yet", label(id)))
    }

    /// Absolute path of a program belonging to the active version.
    pub fn tool(&self, id: &str, relative: &str) -> Result<PathBuf> {
        let s = self.settings();
        let version = self.need_version(&s, id)?;
        let dir = if id.starts_with("php:") { "php" } else { id };
        Ok(self.root.version_dir(dir, &version).join(relative))
    }

    pub fn password(&self, id: &str) -> Result<String> {
        unprotect(&self.settings().server(id).map(|s| s.password.clone()).unwrap_or_default())
    }

    // ---------- services ----------

    pub fn service_ids(&self) -> Vec<String> {
        let mut ids: Vec<String> = vec!["nginx".into()];
        ids.extend(self.php_versions().iter().map(|v| format!("php:{}", catalog::series("php", v))));
        ids.extend(DATABASES.iter().map(|s| s.to_string()));
        ids.extend(["mailpit", "redis", "meilisearch", "rustfs"].map(String::from));
        ids
    }

    /// PHP series that some site or the default needs.
    fn php_in_use(&self, s: &Settings) -> Vec<String> {
        let installed = self.php_versions();
        let mut used: Vec<String> = sites::list(&self.root, s, &installed)
            .into_iter()
            .filter_map(|x| x.php)
            .chain(sites::default_php(s, &installed))
            .collect();
        used.sort();
        used.dedup();
        used
    }

    fn enabled(&self, s: &Settings, id: &str) -> bool {
        match id.strip_prefix("php:") {
            Some(series) => s.nginx.enabled && self.php_in_use(s).iter().any(|x| x == series),
            None => s.server(id).is_some_and(|x| x.enabled),
        }
    }

    pub fn status(&self) -> Vec<Status> {
        self.services.tick();
        let s = self.settings();
        self.service_ids()
            .into_iter()
            .map(|id| {
                let version = self.version_with(&s, &id);
                let (state, message, pid) = self.services.state(&id);
                let port = match id.strip_prefix("php:") {
                    Some(series) => config::php_pool_port(series),
                    None => s.port(&id),
                };
                Status {
                    label: label(&id),
                    state,
                    port,
                    enabled: self.enabled(&s, &id),
                    installed: version.is_some(),
                    version: version.unwrap_or_default(),
                    pid,
                    message,
                    id,
                }
            })
            .collect()
    }

    /// How to run a service, from the files already on disk.
    fn launch(&self, id: &str) -> Result<Launch> {
        let s = self.settings();
        let version = self.need_version(&s, id)?;
        let root = &self.root;
        let log = root.logs().join(format!("{}.out.log", id.replace(':', "-")));
        let port = s.port(id);
        let mut launch = Launch {
            processes: Vec::new(),
            cwd: root.0.clone(),
            log,
            kill_with_app: true,
            detached: false,
            pid_file: None,
            stop: None,
            careful: false,
            cleanup: None,
        };
        if let Some(series) = id.strip_prefix("php:") {
            let dir = root.version_dir("php", &version);
            let ini = root.generated().join("php").join(series).join("php.ini");
            let scan = config::custom_files(root, id)[0].parent().map(Path::to_path_buf).unwrap_or_default();
            let workers = s.php.get(series).map(|p| p.workers).unwrap_or(4).clamp(1, 16);
            for i in 0..workers {
                let p = config::php_pool_port(series) + i;
                let mut cmd = Cmd::new(dir.join("php-cgi.exe"), &["-b", &format!("127.0.0.1:{p}"), "-c"]);
                cmd.args.push(ini.to_string_lossy().into_owned());
                cmd.env.push(("PHP_INI_SCAN_DIR".into(), scan.to_string_lossy().into_owned()));
                cmd.env.push(("PHP_FCGI_MAX_REQUESTS".into(), "1000".into()));
                launch.processes.push((p, cmd));
            }
            launch.cwd = dir;
            return Ok(launch);
        }
        let dir = root.version_dir(id, &version);
        match id {
            "nginx" => {
                let prefix = root.run().join("nginx");
                let conf = root.generated().join("nginx").join("nginx.conf");
                let args = ["-p", &slashes(&prefix), "-c", &slashes(&conf)];
                launch.processes.push((port, Cmd::new(dir.join("nginx.exe"), &args)));
                let mut stop = Cmd::new(dir.join("nginx.exe"), &args);
                stop.args.extend(["-s".into(), "quit".into()]);
                launch.stop = Some(stop);
                launch.cwd = prefix;
            }
            "mysql" | "mariadb" => {
                let ini = root.generated().join(format!("{id}.ini"));
                let defaults = format!("--defaults-file={}", slashes(&ini));
                let (server, admin) = if id == "mysql" {
                    ("bin/mysqld.exe", "bin/mysqladmin.exe")
                } else {
                    ("bin/mariadbd.exe", "bin/mariadb-admin.exe")
                };
                launch.processes.push((port, Cmd::new(dir.join(server), &[&defaults, "--console"])));
                let mut stop = Cmd::new(
                    dir.join(admin),
                    &["--no-defaults", "--protocol=tcp", "-h127.0.0.1", "-uroot", &format!("-P{port}"), "shutdown"],
                );
                if let Ok(password) = self.password(id) {
                    if !password.is_empty() {
                        stop.env.push(("MYSQL_PWD".into(), password));
                    }
                }
                launch.stop = Some(stop);
                launch.kill_with_app = false;
                launch.careful = true;
            }
            "postgres" => {
                let data = config::data_dir(root, id, &version);
                let data_arg = slashes(&data);
                let log_file = slashes(&root.logs().join("postgres.log"));
                launch.processes.push((
                    port,
                    Cmd::new(dir.join("bin/pg_ctl.exe"), &["start", "-D", &data_arg, "-l", &log_file, "-w"]),
                ));
                launch.stop =
                    Some(Cmd::new(dir.join("bin/pg_ctl.exe"), &["stop", "-D", &data_arg, "-m", "fast", "-w"]));
                launch.log = root.logs().join("postgres.log");
                launch.pid_file = Some(data.join("postmaster.pid"));
                launch.detached = true;
                launch.kill_with_app = false;
                launch.careful = true;
            }
            "mailpit" => {
                let database = slashes(&root.data().join("mailpit.db"));
                launch.processes.push((
                    port,
                    Cmd::new(
                        dir.join("mailpit.exe"),
                        &[
                            "--listen",
                            &format!("127.0.0.1:{port}"),
                            "--smtp",
                            "127.0.0.1:1025",
                            "--database",
                            &database,
                            // Any name is accepted and becomes a tag, so each project has its own inbox.
                            "--smtp-auth-accept-any",
                            "--smtp-auth-allow-insecure",
                            "--tags-username",
                        ],
                    ),
                ));
            }
            "redis" => {
                // The data folder is the working folder: this build mangles Windows paths in --dir.
                // One folder for every version, so an update does not seem to empty it. Same for RustFS.
                launch.cwd = root.data().join(id);
                let port = port.to_string();
                // Its own log file, relative for the same reason; output sent to a pipe stays buffered.
                launch.log = root.logs().join("redis.log");
                let args = ["--bind", "127.0.0.1", "--port", &port, "--logfile", "../../logs/redis.log"];
                launch.processes.push((s.port(id), Cmd::new(dir.join("redis-server.exe"), &args)));
                // A proper shutdown saves the data first.
                launch.stop = Some(Cmd::new(dir.join("redis-cli.exe"), &["-h", "127.0.0.1", "-p", &port, "shutdown"]));
                launch.kill_with_app = false;
                launch.careful = true;
            }
            "meilisearch" => {
                let data = config::data_dir(root, id, &version);
                let mut cmd = Cmd::new(
                    dir.join("meilisearch.exe"),
                    &[
                        "--http-addr",
                        &format!("127.0.0.1:{port}"),
                        "--env",
                        "development",
                        "--no-analytics",
                        "--db-path",
                        &slashes(&data.join("db")),
                        "--dump-dir",
                        &slashes(&data.join("dumps")),
                        "--snapshot-dir",
                        &slashes(&data.join("snapshots")),
                    ],
                );
                // Without a key any web page in your browser could read the indexes.
                cmd.env.push(("MEILI_MASTER_KEY".into(), self.meilisearch_key()?));
                launch.processes.push((port, cmd));
                launch.cwd = data;
            }
            "rustfs" => {
                let data = root.data().join(id);
                let mut cmd = Cmd::new(dir.join("rustfs.exe"), &[&slashes(&data.join("files"))]);
                cmd.env = vec![
                    ("RUSTFS_ADDRESS".into(), format!("127.0.0.1:{port}")),
                    ("RUSTFS_CONSOLE_ENABLE".into(), "true".into()),
                    ("RUSTFS_CONSOLE_ADDRESS".into(), format!("127.0.0.1:{}", port + 1)),
                    ("RUSTFS_ACCESS_KEY".into(), crate::extras::S3_ACCESS_KEY.into()),
                    ("RUSTFS_SECRET_KEY".into(), self.s3_secret()?),
                ];
                launch.processes.push((port, cmd));
                launch.cwd = data;
            }
            _ => bail!("unknown service {id}"),
        }
        Ok(launch)
    }

    /// Write config files and create the data folder on first run.
    fn prepare(&self, id: &str) -> Result<()> {
        let s = self.settings();
        let version = self.need_version(&s, id)?;
        let root = &self.root;
        config::ensure_custom(root, id)?;
        match id {
            "nginx" => {
                for dir in ["logs", "temp"] {
                    fs::create_dir_all(root.run().join("nginx").join(dir))?;
                }
                self.write_nginx(&s, &root.generated().join("nginx"))?;
                // Keep the timing log from growing for ever, but never under a running Nginx, which is writing it.
                let log = root.logs().join(crate::timing::LOG);
                if self.services.state(id).0 != State::Running && fs::metadata(&log).is_ok_and(|m| m.len() > 8 << 20) {
                    let _ = write_atomic(&log, crate::util::tail_file(&log, 4 << 20));
                }
            }
            "mysql" | "mariadb" => {
                let ini = root.generated().join(format!("{id}.ini"));
                if !(s.server(id).is_some_and(|x| x.takeover) && ini.exists()) {
                    write_atomic(&ini, config::mysql_ini(root, &s, id, &version))?;
                }
                self.init_mysql(id, &version, &ini)?;
            }
            "postgres" => {
                let conf = root.generated().join("postgres.conf");
                write_atomic(&conf, config::postgres_conf(root, &s))?;
                self.init_postgres(&version, &conf)?;
            }
            "mailpit" => {}
            "redis" => fs::create_dir_all(root.data().join(id))?,
            "meilisearch" => fs::create_dir_all(config::data_dir(root, id, &version))?,
            "rustfs" => fs::create_dir_all(root.data().join(id).join("files"))?,
            _ => {
                let series = id.strip_prefix("php:").context("unknown service")?;
                let ini = root.generated().join("php").join(series).join("php.ini");
                write_atomic(&ini, config::php_ini(root, &s, series, &version))?;
                // A broken terminal link must not keep the web server's PHP from starting.
                let _ = self.sync_terminal_php();
            }
        }
        Ok(())
    }

    fn init_mysql(&self, id: &str, version: &str, ini: &Path) -> Result<()> {
        let data = config::data_dir(&self.root, id, version);
        self.guard_version(id, &data, version)?;
        if fs::read_dir(&data).is_ok_and(|mut d| d.next().is_some()) {
            return Ok(());
        }
        fs::create_dir_all(data.parent().context("data folder")?)?;
        let dir = self.root.version_dir(id, version);
        let result = if id == "mysql" {
            run(command(dir.join("bin/mysqld.exe"))
                .arg(format!("--defaults-file={}", slashes(ini)))
                .args(["--initialize-insecure", "--console"]))
        } else {
            run(command(dir.join("bin/mariadb-install-db.exe")).arg(format!("--datadir={}", slashes(&data))))
        };
        if let Err(e) = result {
            // The folder was empty before, so removing the half-made one is safe.
            let _ = fs::remove_dir_all(&data);
            return Err(e.context("could not create the database folder"));
        }
        write_atomic(&data.join("liberty-version"), version)
    }

    fn init_postgres(&self, version: &str, conf: &Path) -> Result<()> {
        let data = config::data_dir(&self.root, "postgres", version);
        self.guard_version("postgres", &data, version)?;
        if !data.join("PG_VERSION").exists() {
            if fs::read_dir(&data).is_ok_and(|mut d| d.next().is_some()) {
                bail!("{} is not empty and not a PostgreSQL data folder", data.display());
            }
            let initdb = self.root.version_dir("postgres", version).join("bin/initdb.exe");
            let mut cmd = command(initdb);
            cmd.arg("-D").arg(&data).args(["-U", "postgres", "-A", "trust", "-E", "UTF8"]);
            if catalog::version_key(version).first() >= Some(&17) {
                cmd.args(["--locale-provider=builtin", "--builtin-locale=C.UTF-8", "--locale=C"]);
            }
            if let Err(e) = run(&mut cmd) {
                let _ = fs::remove_dir_all(&data);
                return Err(e.context("could not create the database folder"));
            }
            write_atomic(&data.join("liberty-version"), version)?;
        }
        // Rewritten each time so a moved folder keeps working.
        let main = data.join("postgresql.conf");
        let mut lines: Vec<String> =
            fs::read_to_string(&main)?.lines().filter(|l| !l.ends_with(PG_MARK)).map(str::to_string).collect();
        lines.push(format!("include = '{}' {PG_MARK}", slashes(conf).replace('\'', "''")));
        write_atomic(&main, lines.join("\n") + "\n")
    }

    /// Refuse a downgrade, and copy the data folder before a newer release first opens it.
    fn guard_version(&self, id: &str, data: &Path, version: &str) -> Result<()> {
        let marker = data.join("liberty-version");
        let Ok(last) = fs::read_to_string(&marker) else {
            return Ok(());
        };
        let last = last.trim();
        if catalog::version_key(version) < catalog::version_key(last) {
            bail!("this data was last used by version {last}; {version} is older and could damage it");
        }
        // A copy of a folder a server is writing to would be useless; the next start from stopped makes it.
        let running = self.services.state(id).0 == State::Running || !port_free(self.settings().port(id));
        if last == version || running {
            return Ok(());
        }
        let name = format!("{id}-data-{last}-{}", stamp());
        let (partial, copy) = (self.root.backups().join(format!("{name}.partial")), self.root.backups().join(&name));
        if let Err(e) = copy_dir(data, &partial).and_then(|_| Ok(fs::rename(&partial, &copy)?)) {
            let _ = fs::remove_dir_all(&partial);
            return Err(e.context(format!("could not back up the data before moving it to {version}")));
        }
        write_atomic(&marker, version)
    }

    pub fn start(&self, id: &str) -> Result<()> {
        if self.services.state(id).0 == State::Running {
            return Ok(());
        }
        let prepared = self.prepare(id).and_then(|_| self.launch(id));
        match prepared {
            Ok(launch) => self.services.start(id, launch),
            Err(e) => {
                self.services.set_failed(id, &format!("{e:#}"));
                Err(e)
            }
        }
    }

    pub fn stop(&self, id: &str, force: bool) -> Result<()> {
        // The password may have changed since the server was started.
        if matches!(id, "mysql" | "mariadb") {
            self.services.set_stop_env(id, "MYSQL_PWD", &self.password(id).unwrap_or_default());
        }
        self.services.stop(id, force)
    }

    pub fn restart(&self, id: &str) -> Result<()> {
        self.stop(id, false)?;
        self.start(id)
    }

    /// Start everything that is enabled and installed; returns what failed.
    pub fn start_all(&self) -> Vec<String> {
        let mut errors = Vec::new();
        let s = self.settings();
        let mut ids = self.service_ids();
        // PHP before Nginx, so the first request finds its workers.
        ids.sort_by_key(|id| id == "nginx");
        for id in ids {
            if self.enabled(&s, &id) && self.version_with(&s, &id).is_some() {
                if let Err(e) = self.start(&id) {
                    errors.push(format!("{}: {e:#}", label(&id)));
                }
            }
        }
        errors
    }

    pub fn stop_all(&self) -> Vec<String> {
        let mut errors = Vec::new();
        // Project processes too, so nothing keeps running against a stopped database.
        for id in self.services.ids().into_iter().filter(|id| id.starts_with("app:") || id.starts_with("share:")) {
            if let Err(e) = self.services.stop(&id, false) {
                errors.push(format!("{id}: {e:#}"));
            }
        }
        self.shared().clear();
        for id in self.service_ids() {
            if let Err(e) = self.stop(&id, false) {
                errors.push(format!("{}: {e:#}", label(&id)));
            }
        }
        errors
    }

    // ---------- safe configuration changes ----------

    fn write_nginx(&self, s: &Settings, out: &Path) -> Result<PathBuf> {
        let version = self.need_version(s, "nginx")?;
        let main = out.join("nginx.conf");
        if s.nginx.takeover && out == self.root.generated().join("nginx") && main.exists() {
            return Ok(main);
        }
        let installed = self.php_versions();
        let sites = sites::list(&self.root, s, &installed);
        let php: Vec<(String, u16)> = installed
            .iter()
            .map(|v| catalog::series("php", v))
            .map(|series| {
                let workers = s.php.get(&series).map(|p| p.workers).unwrap_or(4).clamp(1, 16);
                (series, workers)
            })
            .collect();
        let default_php = sites::default_php(s, &installed);
        let shares = self.shared().clone();
        config::write_nginx(
            &self.root,
            s,
            &NginxInput {
                version: &version,
                sites: &sites,
                php: &php,
                default_php: default_php.as_deref(),
                shares: &shares,
            },
            out,
        )
    }

    /// Ask the server's own program whether the configuration is acceptable.
    fn validate(&self, id: &str, s: &Settings) -> Result<()> {
        let Some(version) = self.version_with(s, id) else {
            return Ok(()); // nothing installed to ask yet
        };
        let root = &self.root;
        let scratch = root.run().join("validate").join(id.replace(':', "-"));
        let _ = fs::remove_dir_all(&scratch);
        fs::create_dir_all(&scratch)?;
        config::ensure_custom(root, id)?;
        let result: Result<()> = (|| {
            if let Some(series) = id.strip_prefix("php:") {
                let ini = scratch.join("php.ini");
                write_atomic(&ini, config::php_ini(root, s, series, &version))?;
                let custom = config::custom_files(root, id)[0].parent().context("custom folder")?.to_path_buf();
                let out = command(root.version_dir("php", &version).join("php.exe"))
                    .arg("-c")
                    .arg(&ini)
                    .args(["-d", "display_startup_errors=1", "-d", "display_errors=1", "-d", "log_errors=0", "-v"])
                    .env("PHP_INI_SCAN_DIR", custom)
                    .output()?;
                let said = text(&out);
                if !out.status.success()
                    || said.contains("Warning:")
                    || said.contains("Fatal error")
                    || said.contains("Parse error")
                {
                    bail!("{}", tail(&said, 12));
                }
                return Ok(());
            }
            match id {
                "nginx" => {
                    let prefix = root.run().join("nginx");
                    for dir in ["logs", "temp"] {
                        fs::create_dir_all(prefix.join(dir))?;
                    }
                    let conf = self.write_nginx(s, &scratch)?;
                    run(command(root.version_dir("nginx", &version).join("nginx.exe"))
                        .args(["-t", "-p", &slashes(&prefix), "-c", &slashes(&conf)])
                        .current_dir(&prefix))?;
                }
                "mysql" | "mariadb" => {
                    let ini = scratch.join("my.ini");
                    write_atomic(&ini, config::mysql_ini(root, s, id, &version))?;
                    let dir = root.version_dir(id, &version);
                    let defaults = format!("--defaults-file={}", slashes(&ini));
                    if id == "mysql" {
                        run(command(dir.join("bin/mysqld.exe")).args([&defaults, "--validate-config", "--console"]))?;
                    } else {
                        run(command(dir.join("bin/mariadbd.exe")).args([
                            &defaults,
                            "--console",
                            "--help",
                            "--verbose",
                        ]))?;
                    }
                }
                "postgres" => {
                    let data = config::data_dir(root, id, &version);
                    if data.join("PG_VERSION").exists() {
                        let conf = scratch.join("postgres.conf");
                        write_atomic(&conf, config::postgres_conf(root, s))?;
                        run(command(root.version_dir(id, &version).join("bin/postgres.exe"))
                            .arg("-D")
                            .arg(&data)
                            .arg("-c")
                            .arg(format!("config_file={}", slashes(&conf)))
                            .args(["-C", "port"]))?;
                    }
                }
                _ => {}
            }
            Ok(())
        })();
        let _ = fs::remove_dir_all(&scratch);
        result.context("the new configuration was rejected, so nothing changed")
    }

    /// Validate, save and apply a settings change; roll back if the service does not come back.
    pub fn apply(&self, id: &str, change: impl FnOnce(&mut Settings)) -> Result<()> {
        let _guard = self.changes.lock().unwrap_or_else(|e| e.into_inner());
        let old = self.settings();
        let mut new = old.clone();
        change(&mut new);
        if let Some(server) = new.server(id) {
            for (k, v) in &server.values {
                config::check_value(id, k, v)?;
            }
        }
        if let Some(php) = id.strip_prefix("php:").and_then(|s| new.php.get(s)) {
            for (k, v) in &php.values {
                config::check_value("php", k, v)?;
            }
        }
        self.validate(id, &new)?;
        self.commit(&new)?;
        let running = self.services.state(id).0 == State::Running;
        if let Err(e) = self.activate(id, running) {
            self.commit(&old)?;
            let _ = self.activate(id, running);
            return Err(e.context("the service did not come back, so the previous settings were restored"));
        }
        Ok(())
    }

    fn commit(&self, s: &Settings) -> Result<()> {
        s.save(&self.root)?;
        *self.lock() = s.clone();
        Ok(())
    }

    /// Rewrite files and, if it was running, restart the service on them.
    fn activate(&self, id: &str, was_running: bool) -> Result<()> {
        if self.version(id).is_none() {
            return Ok(());
        }
        if was_running || self.services.state(id).0 == State::Failed && was_running {
            self.stop(id, false)?;
            self.start(id)
        } else {
            // Databases are only initialised when first started.
            if DATABASES.contains(&id) {
                return Ok(());
            }
            self.prepare(id)
        }
    }

    /// Save the user's own file, restoring the old text if the server rejects it.
    pub fn write_custom(&self, id: &str, content: &str) -> Result<()> {
        let _guard = self.changes.lock().unwrap_or_else(|e| e.into_inner());
        config::ensure_custom(&self.root, id)?;
        let file =
            config::custom_files(&self.root, id).into_iter().next().context("this service has no custom file")?;
        let old = fs::read_to_string(&file)?;
        write_atomic(&file, content)?;
        let running = self.services.state(id).0 == State::Running;
        let result = self.validate(id, &self.settings()).and_then(|_| self.activate(id, running));
        if let Err(e) = result {
            write_atomic(&file, &old)?;
            let _ = self.activate(id, running);
            return Err(e);
        }
        write_atomic(&self.root.backups().join(format!("custom-{}-{}.bak", id.replace(':', "-"), stamp())), old)
    }

    pub fn read_custom(&self, id: &str) -> Result<String> {
        config::ensure_custom(&self.root, id)?;
        let file =
            config::custom_files(&self.root, id).into_iter().next().context("this service has no custom file")?;
        Ok(fs::read_to_string(file)?)
    }

    /// The file Liberty writes, shown read-only.
    pub fn read_generated(&self, id: &str) -> Result<String> {
        let s = self.settings();
        let version = self.need_version(&s, id)?;
        Ok(match id {
            "mysql" | "mariadb" => config::mysql_ini(&self.root, &s, id, &version),
            "postgres" => config::postgres_conf(&self.root, &s),
            "nginx" => {
                let main = self.root.generated().join("nginx/nginx.conf");
                if !main.exists() {
                    self.prepare("nginx")?;
                }
                fs::read_to_string(main)?
            }
            _ => match id.strip_prefix("php:") {
                Some(series) => config::php_ini(&self.root, &s, series, &version),
                None => bail!("no configuration file"),
            },
        })
    }

    // ---------- sites ----------

    pub fn sites(&self) -> Vec<SiteInfo> {
        sites::list(&self.root, &self.settings(), &self.php_versions())
    }

    /// Re-read the site folders and reload Nginx on the result.
    pub fn refresh_sites(&self) -> Result<()> {
        // An installed PHP patch may be the new active one. A link problem must not fail site changes.
        let _ = self.sync_terminal_php();
        if self.version("nginx").is_none() {
            return Ok(());
        }
        let _guard = self.changes.lock().unwrap_or_else(|e| e.into_inner());
        self.validate("nginx", &self.settings())?;
        let running = self.services.state("nginx").0 == State::Running;
        for series in self.php_in_use(&self.settings()) {
            if running {
                self.start(&format!("php:{series}"))?;
            }
        }
        self.activate("nginx", running)
    }

    pub fn save_site(&self, name: &str, site: Site) -> Result<()> {
        if !sites::valid_name(name) {
            bail!("use lower-case letters, digits and dashes for the site name");
        }
        if !site.path.is_empty() && !Path::new(&site.path).is_dir() {
            bail!("the folder does not exist: {}", site.path);
        }
        if !sites::inside_folder(&site.root) {
            bail!("the web root must be inside the site folder");
        }
        if site.port != 0 {
            let s = self.settings();
            if site.port == s.nginx.port || site.port == s.https_port {
                bail!("port {} is Nginx's own; choose the port your server listens on", site.port);
            }
        }
        if !site.command.is_empty() {
            if site.port == 0 {
                bail!("give the port the command listens on");
            }
            // cmd.exe does not understand the quoting a program argument gets.
            if site.command.chars().any(|c| c == '"' || c.is_control()) {
                bail!("the command cannot contain quotes; put them in a script file and run that");
            }
        }
        // A running server was started with the old command or port.
        let old = self.settings().sites.get(name).cloned().unwrap_or_default();
        if (old.command, old.port) != (site.command.clone(), site.port) {
            self.app_stop(name, "dev")?;
        }
        let name = name.to_string();
        let owned = self.root.custom().join("sites").join(format!("{name}.conf"));
        let generated = self.root.generated().join("nginx/sites").join(format!("{name}.conf"));
        if site.takeover && !owned.exists() && generated.exists() {
            write_atomic(&owned, fs::read(&generated)?)?;
        }
        let key = name.clone();
        self.apply("nginx", move |s| {
            s.sites.insert(key, site);
        })?;
        self.refresh_sites()
    }

    /// Forget a site's settings. The folder and its files are left alone.
    pub fn remove_site(&self, name: &str) -> Result<()> {
        self.share_stop(name)?;
        self.app_stop(name, "dev")?;
        let key = name.to_string();
        self.apply("nginx", move |s| {
            s.sites.remove(&key);
        })?;
        self.refresh_sites()
    }

    pub fn host_names(&self) -> Vec<String> {
        self.sites().iter().map(|s| format!("{}.test", s.name)).collect()
    }

    pub fn hosts_pending(&self) -> bool {
        hosts::out_of_date(&hosts::system_path(), &self.host_names())
    }

    /// The sites whose addresses are not in the hosts file, by project name.
    pub fn hosts_missing(&self) -> Vec<String> {
        let listed = hosts::current(&std::fs::read_to_string(hosts::system_path()).unwrap_or_default());
        let missing = self.host_names().into_iter().filter(|name| !listed.contains(name));
        missing.map(|name| name.trim_end_matches(".test").to_string()).collect()
    }

    /// Runs the helper as administrator; Windows asks the user first.
    pub fn sync_hosts(&self, helper: &Path) -> Result<()> {
        if !helper.exists() {
            bail!("hosts-helper.exe is missing next to the app");
        }
        let names = self.host_names();
        for n in &names {
            hosts::check_host(n)?;
        }
        let quote = |s: &str| format!("'{}'", s.replace('\'', "''"));
        let list = if names.is_empty() { "--clear".to_string() } else { names.join(" ") };
        let script = format!(
            "$p = Start-Process -FilePath {} -ArgumentList {} -Verb RunAs -Wait -PassThru -WindowStyle Hidden; exit $p.ExitCode",
            quote(&helper.to_string_lossy()),
            quote(&list)
        );
        run(command("powershell").args(["-NoProfile", "-NonInteractive", "-Command", &script]))
            .context("the hosts file was not changed")?;
        Ok(())
    }

    pub fn trust_ca(&self) -> Result<()> {
        certs::trust(&self.root)
    }

    // ---------- PostgreSQL authentication ----------

    /// Switch between password-less (trust) and password login for local connections.
    pub fn set_postgres_auth(&self, require_password: bool) -> Result<()> {
        let version = self.version("postgres").context("PostgreSQL is not installed")?;
        let data = config::data_dir(&self.root, "postgres", &version);
        let hba = data.join("pg_hba.conf");
        let method = if require_password { "scram-sha-256" } else { "trust" };
        let content: Vec<String> = fs::read_to_string(&hba)?
            .lines()
            .map(|line| {
                let t = line.trim_start();
                if t.starts_with('#') || t.is_empty() {
                    return line.to_string();
                }
                let mut parts: Vec<&str> = line.split_whitespace().collect();
                if matches!(parts.last(), Some(&"trust" | &"scram-sha-256" | &"md5")) {
                    parts.pop();
                    parts.push(method);
                    return parts.join("  ");
                }
                line.to_string()
            })
            .collect();
        write_atomic(&hba, content.join("\n") + "\n")?;
        run(command(self.tool("postgres", "bin/pg_ctl.exe")?).args(["reload", "-D"]).arg(&data))?;
        Ok(())
    }

    pub fn log_files(&self) -> Vec<String> {
        let mut files: Vec<String> = fs::read_dir(self.root.logs())
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            // Dumped values can hold secrets: the Dumps tab only, not the Logs screen or coding agents.
            .filter(|name| name != crate::dumps::LOG)
            .collect();
        files.sort();
        files
    }

    pub fn read_log(&self, name: &str) -> Result<String> {
        if !self.log_files().iter().any(|f| f == name) {
            bail!("no such log");
        }
        Ok(crate::util::tail_file(&self.root.logs().join(name), 200_000))
    }
}

fn copy_dir(from: &Path, to: &Path) -> Result<()> {
    fs::create_dir_all(to)?;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let target = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_dir(&entry.path(), &target)?;
        } else {
            fs::copy(entry.path(), target)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn logs_are_read_only_by_a_name_from_their_folder() {
        let dir = std::env::temp_dir().join(format!("liberty-logs-{}", std::process::id()));
        let stack = Stack::load(dir.clone()).unwrap();
        let site = dir.join("www").join("shop").join("storage").join("logs");
        fs::create_dir_all(&site).unwrap();
        fs::create_dir_all(stack.root.logs()).unwrap();
        fs::write(dir.join("www").join("shop").join("artisan"), "").unwrap();
        fs::write(dir.join("secret.log"), "secret").unwrap();
        fs::write(stack.root.logs().join("nginx-error.log"), "boom").unwrap();
        fs::write(
            site.join("browser.log"),
            "[2026-01-31 10:00:00] local.ERROR: x is not defined
",
        )
        .unwrap();
        assert_eq!(stack.read_log("nginx-error.log").unwrap(), "boom");
        assert_eq!(stack.laravel_log("shop", Some("browser.log")).unwrap().entries[0].message, "x is not defined");
        let absolute = dir.join("secret.log").display().to_string();
        for bad in ["../secret.log", &absolute] {
            assert!(stack.read_log(bad).is_err(), "{bad}");
            assert!(stack.laravel_log("shop", Some(bad)).is_err(), "{bad}");
        }
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_newer_patch_release_gets_a_copy_of_the_data_first() {
        let dir = std::env::temp_dir().join(format!("liberty-upgrade-{}", std::process::id()));
        let stack = Stack::load(dir.clone()).unwrap();
        stack.update(|s| s.mysql.port = 23306).unwrap();
        let data = dir.join("data").join("mysql").join("8.4");
        fs::create_dir_all(data.join("shop")).unwrap();
        fs::write(data.join("shop").join("orders.ibd"), "rows").unwrap();
        fs::write(data.join("liberty-version"), "8.4.2").unwrap();
        fs::create_dir_all(stack.root.backups()).unwrap();
        let copies = || fs::read_dir(stack.root.backups()).unwrap().flatten().map(|e| e.path()).collect::<Vec<_>>();

        stack.guard_version("mysql", &data, "8.4.2").unwrap();
        assert!(copies().is_empty());
        assert!(stack.guard_version("mysql", &data, "8.4.1").is_err());
        // Something is listening on the port, so the folder may be in use.
        let busy = std::net::TcpListener::bind(("127.0.0.1", 23306)).unwrap();
        stack.guard_version("mysql", &data, "8.4.3").unwrap();
        assert!(copies().is_empty());
        drop(busy);
        stack.guard_version("mysql", &data, "8.4.3").unwrap();
        let copies = copies();
        assert_eq!(copies.len(), 1);
        assert_eq!(fs::read_to_string(copies[0].join("shop").join("orders.ibd")).unwrap(), "rows");
        assert_eq!(fs::read_to_string(copies[0].join("liberty-version")).unwrap(), "8.4.2");
        assert_eq!(fs::read_to_string(data.join("liberty-version")).unwrap(), "8.4.3");
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn only_a_webp_picture_becomes_the_background() {
        let dir = std::env::temp_dir().join(format!("liberty-photo-{}", std::process::id()));
        let stack = Stack::load(dir.clone()).unwrap();
        let picture = format!("{PHOTO}{}", STANDARD.encode(b"RIFF\0\0\0\0WEBPVP8 "));
        for bad in [
            "data:image/png;base64,AAAA".to_string(),
            format!("{PHOTO}!!"),
            format!("{PHOTO}{}", STANDARD.encode(b"MZ")),
        ] {
            assert!(stack.set_photo(Some(&bad)).is_err(), "{bad}");
        }
        assert_eq!((stack.settings().background.as_str(), stack.photo()), ("", None));
        stack.set_photo(Some(&picture)).unwrap();
        assert_eq!((stack.settings().background.as_str(), stack.photo()), ("custom", Some(picture)));
        stack.set_photo(None).unwrap();
        assert_eq!((stack.settings().background.as_str(), stack.photo()), ("", None));
        assert!(stack.set_background("x\") }").is_err());
        let _ = std::fs::remove_dir_all(dir);
    }
}
