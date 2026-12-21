//! Laravel Rust and Laravel Go: programs that serve themselves, behind Nginx.
//!
//! Most of Liberty reads a project through .env keys such as DB_HOST. These projects keep one
//! DATABASE_URL instead, so `effective_env` spells it out in those keys for reading.

use crate::{
    catalog, envfile,
    extras::{bucket_name, uses_redis, uses_s3},
    hosts,
    laravel::{plan, Change, Check, Provides, S3},
    services::State,
    sites::{Lang, SiteInfo},
    util::{command, port_free, run, write_atomic},
    Stack,
};
use anyhow::{bail, Context, Result};
use serde_json::{json, Value};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

/// Lang as the Laravel CLI and the interface spell it.
pub fn flag(lang: Lang) -> &'static str {
    match lang {
        Lang::Php => "php",
        Lang::Rust => "rust",
        Lang::Go => "go",
    }
}

// ---------- .env ----------

pub struct DatabaseUrl {
    /// "pgsql", "mysql", "mariadb" or "sqlite".
    pub driver: &'static str,
    pub user: String,
    pub password: String,
    pub host: String,
    pub port: u16,
    /// Database name, or the file of SQLite.
    pub database: String,
}

fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = |b: u8| (b as char).to_digit(16);
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(high), Some(low)) = (hex(bytes[i + 1]), hex(bytes[i + 2])) {
                out.push((high * 16 + low) as u8);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn percent_encode(text: &str) -> String {
    text.bytes()
        .map(|b| match b {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'_' | b'.' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

pub fn parse_url(url: &str) -> Option<DatabaseUrl> {
    let (scheme, rest) = url.split_once(':')?;
    let rest = rest.strip_prefix("//").unwrap_or(rest);
    let (rest, _query) = rest.split_once('?').unwrap_or((rest, ""));
    let (driver, default_port) = match scheme {
        "postgres" | "postgresql" => ("pgsql", 5432),
        "mysql" => ("mysql", 3306),
        "mariadb" => ("mariadb", 3306),
        "sqlite" => {
            let empty = String::new;
            return Some(DatabaseUrl {
                driver: "sqlite",
                user: empty(),
                password: empty(),
                host: empty(),
                port: 0,
                database: rest.to_string(),
            });
        }
        _ => return None,
    };
    let (authority, database) = rest.split_once('/').unwrap_or((rest, ""));
    let (account, address) = authority.rsplit_once('@').unwrap_or(("", authority));
    let (user, password) = account.split_once(':').unwrap_or((account, ""));
    let (host, port) = match address.rsplit_once(':') {
        Some((host, port)) => (host, port.parse().ok()?),
        None => (address, default_port),
    };
    Some(DatabaseUrl {
        driver,
        user: percent_decode(user),
        password: percent_decode(password),
        host: host.to_string(),
        port,
        database: database.to_string(),
    })
}

/// The .env as the database tools read it: DATABASE_URL spelled out in DB_* keys.
pub fn effective_env(lang: Lang, env: &str) -> String {
    if lang == Lang::Php {
        return env.to_string();
    }
    let Some(url) = envfile::get(env, "DATABASE_URL").and_then(|u| parse_url(&u)) else {
        return env.to_string();
    };
    let mut out = env.to_string();
    let port = url.port.to_string();
    for (key, value) in [
        ("DB_CONNECTION", url.driver),
        ("DB_HOST", url.host.as_str()),
        ("DB_PORT", port.as_str()),
        ("DB_DATABASE", url.database.as_str()),
        ("DB_USERNAME", url.user.as_str()),
        ("DB_PASSWORD", url.password.as_str()),
    ] {
        out = envfile::set(&out, key, Some(value));
    }
    envfile::set(&out, "DB_URL", None)
}

/// Where the application itself listens.
pub fn app_port(env: &str) -> u16 {
    envfile::get(env, "SERVER_PORT").and_then(|p| p.parse().ok()).filter(|p| *p > 0).unwrap_or(8000)
}

/// Rust and Go treat an unset APP_ENV as production; PHP projects say so.
pub fn is_production(lang: Lang, env: &str) -> bool {
    match envfile::get(env, "APP_ENV") {
        Some(e) => e == "production",
        None => lang != Lang::Php,
    }
}

fn read_env(dir: &Path) -> String {
    fs::read_to_string(dir.join(".env")).unwrap_or_default()
}

// ---------- switching the database driver, which is a change in the code ----------

/// Cargo.toml with the feature of this database switched on.
pub fn with_cargo_feature(manifest: &str, driver: &str) -> Option<String> {
    let feature = match driver {
        "pgsql" => "database-postgres",
        "sqlite" => "database-sqlite",
        _ => "database-mysql",
    };
    let at = manifest.find("\nlaravel-rust = {")? + 1;
    let end = manifest[at..].find('\n').map_or(manifest.len(), |i| at + i);
    let line = &manifest[at..end];
    if line.contains(&format!("\"{feature}\"")) {
        return Some(manifest.to_string());
    }
    let list = at + line.find("features = [")? + "features = [".len();
    Some(format!("{}\"{feature}\", {}", &manifest[..list], &manifest[list..]))
}

/// bootstrap/app.go with the driver of this database imported and listed.
/// `None` when the file no longer looks as generated.
pub fn with_go_driver(source: &str, driver: &str) -> Option<String> {
    let package = match driver {
        "pgsql" => "postgres",
        "sqlite" => "sqlite",
        _ => "mysql",
    };
    let import = format!("\"go.laravel.com/db/{package}\"");
    let entry = format!("{package}.Driver");
    if source.contains(&import) && source.contains(&entry) {
        return Some(source.to_string());
    }
    let list = source.find("[]db.Driver{")? + "[]db.Driver{".len();
    let mut out = format!("{}{entry}, {}", &source[..list], &source[list..]);
    if !out.contains(&import) {
        let other = out.find("\"go.laravel.com/db/")?;
        let line = out[..other].rfind('\n')? + 1;
        out.insert_str(line, &format!("\t{import}\n"));
    }
    Some(out)
}

// ---------- commands a project lists ----------

/// The `list` output: two spaces, the name, then the description.
pub fn parse_commands(text: &str) -> Vec<Value> {
    text.lines()
        .skip_while(|l| l.trim_end() != "Commands:")
        .filter_map(|line| {
            let rest = line.strip_prefix("  ").filter(|r| !r.starts_with(' '))?;
            let (name, description) = rest.split_once("  ").unwrap_or((rest, ""));
            (!name.contains(' ')).then(|| {
                json!({ "name": name, "description": description.trim(), "usage": [name],
                        "definition": { "arguments": {}, "options": {} } })
            })
        })
        .collect()
}

impl Stack {
    // ---------- toolchains ----------

    pub(crate) fn installed_exe(&self, service: &str) -> Option<PathBuf> {
        let version = catalog::installed(&self.root, service).into_iter().next()?;
        Some(self.root.version_dir(service, &version).join(catalog::main_exe(service)))
    }

    fn on_path(exe: &str) -> Option<PathBuf> {
        std::env::split_paths(&std::env::var_os("PATH")?).map(|d| d.join(exe)).find(|p| p.is_file())
    }

    /// Liberty's Go if installed, otherwise the one on this PC.
    pub fn go_exe(&self) -> Option<PathBuf> {
        self.installed_exe("go").or_else(|| Self::on_path("go.exe"))
    }

    /// Rust comes from rustup; Liberty does not install it.
    pub fn cargo_exe(&self) -> Option<PathBuf> {
        Self::on_path("cargo.exe").or_else(|| {
            let home = std::env::var_os("USERPROFILE")?;
            Some(PathBuf::from(home).join(".cargo/bin/cargo.exe")).filter(|p| p.is_file())
        })
    }

    fn toolchain(&self, lang: Lang) -> Result<PathBuf> {
        match lang {
            Lang::Rust => self.cargo_exe().context("Rust is not installed: get it from https://rustup.rs"),
            Lang::Go => self.go_exe().context("Go is not installed (Packages screen)"),
            Lang::Php => bail!("not a Rust or Go project"),
        }
    }

    /// PATH and settings for building and running these projects.
    pub(crate) fn native_env(&self, dir: &Path) -> Result<Vec<(String, String)>> {
        let mut path: Vec<PathBuf> = [self.go_exe(), self.cargo_exe(), self.node_for(dir)]
            .into_iter()
            .flatten()
            .filter_map(|exe| exe.parent().map(Path::to_path_buf))
            .collect();
        path.extend(std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()));
        let mut env = vec![
            ("PATH".to_string(), std::env::join_paths(path)?.to_string_lossy().into_owned()),
            ("NO_COLOR".to_string(), "1".to_string()),
            ("FORCE_COLOR".to_string(), "0".to_string()),
            ("CARGO_TERM_COLOR".to_string(), "never".to_string()),
        ];
        // Liberty's Go keeps what it downloads and builds inside Liberty's folder.
        if self.installed_exe("go").is_some() {
            for (key, folder) in [("GOPATH", "go"), ("GOCACHE", "go-build")] {
                env.push((key.to_string(), self.root.data().join(folder).to_string_lossy().into_owned()));
            }
        }
        Ok(env)
    }

    /// `cargo <args>` or `go <args>` in a project.
    pub(crate) fn tool_in(&self, lang: Lang, dir: &Path) -> Result<Command> {
        let mut cmd = command(self.toolchain(lang)?);
        cmd.current_dir(dir).envs(self.native_env(dir)?);
        Ok(cmd)
    }

    /// The project's own command line, what `php artisan` is for PHP.
    pub(crate) fn app_command(&self, site: &SiteInfo) -> Result<Command> {
        let mut cmd = self.tool_in(site.lang, &site.dir)?;
        match site.lang {
            Lang::Rust => cmd.args(["run", "--quiet", "--"]),
            _ => cmd.args(["run", "."]),
        };
        Ok(cmd)
    }

    pub(crate) fn native_commands(&self, site: &SiteInfo) -> Result<Vec<Value>> {
        let commands = parse_commands(&run(self.app_command(site)?.arg("list"))?);
        if commands.is_empty() {
            bail!("the project did not answer with a list of commands");
        }
        Ok(commands)
    }

    // ---------- new project ----------

    pub(crate) fn create_native(&self, name: &str, lang: Lang) -> Result<()> {
        if lang == Lang::Go && self.go_exe().is_none() {
            self.install_listed("go")?;
        }
        self.toolchain(lang)?;
        if self.node().is_none() {
            self.install_listed("node")?;
        }
        // Liberty's own copy by its full path: the `laravel` on PATH is usually the PHP installer.
        self.install_listed("laravel")?;
        let cli = self.installed_exe("laravel").context("the Laravel CLI is not installed")?;
        let www = self.root.www();
        let mut cmd = command(cli);
        cmd.args(["new", name, &format!("--{}", flag(lang))]).current_dir(&www).envs(self.native_env(&www)?);
        if let Err(e) = run(&mut cmd) {
            // The CLI created this folder in this call, so removing it is safe.
            let _ = fs::remove_dir_all(www.join(name));
            return Err(e);
        }
        self.refresh_sites()?;
        let site = self.site(name)?;
        let file = site.dir.join(".env");
        let env = fs::read_to_string(&file).context("the new project has no .env")?;
        let env = envfile::set(&env, "APP_URL", Some(&self.site_url(&site)));
        let env = envfile::set(&env, "SERVER_HOST", Some("127.0.0.1"));
        let env = envfile::set(&env, "SERVER_PORT", Some(&self.free_app_port(name).to_string()));
        write_atomic(&file, env)?;
        self.refresh_sites()
    }

    pub(crate) fn install_listed(&self, service: &str) -> Result<()> {
        if catalog::installed(&self.root, service).is_empty() {
            let package = catalog::packages()
                .into_iter()
                .find(|p| p.service == service)
                .with_context(|| format!("{service} is not in the download list"))?;
            catalog::install(&self.root, &package, &|_, _| {})?;
        }
        Ok(())
    }

    /// Ports other Rust and Go projects have written down.
    fn taken_ports(&self, but: &str) -> Vec<u16> {
        self.sites()
            .into_iter()
            .filter(|s| s.lang != Lang::Php && s.name != but)
            .filter_map(|s| envfile::get(&read_env(&s.dir), "SERVER_PORT")?.parse().ok())
            .collect()
    }

    fn free_app_port(&self, name: &str) -> u16 {
        let taken = self.taken_ports(name);
        (8100..9000).find(|p| !taken.contains(p) && port_free(*p)).unwrap_or(8100)
    }

    // ---------- .env ----------

    pub(crate) fn native_env_plan(&self, site: &SiteInfo, env: &str, switch: Option<&str>) -> Result<Vec<Change>> {
        let get = |k: &str| envfile::get(env, k);
        let has = |k: &str| get(k).is_some();
        let s3 = (self.has_service("rustfs") && uses_s3(&site.dir, env))
            .then(|| {
                anyhow::Ok(S3 {
                    endpoint: self.local_url("rustfs"),
                    secret: self.s3_secret()?,
                    bucket: bucket_name(&site.name),
                })
            })
            .transpose()?;
        let reverb =
            (get("BROADCAST_CONNECTION").as_deref() == Some("reverb")).then(|| self.reverb(site, env)).transpose()?;
        // The keys shared with PHP: address, Reverb and S3. No database, and no SMTP:
        // neither framework can send mail that way yet.
        let mut out = plan(
            env,
            &Provides {
                url: self.site_url(site),
                host: format!("{}.test", site.name),
                laravel: 0,
                database: None,
                new_database: String::new(),
                mail: false,
                switch: None,
                reverb,
                redis: None,
                meilisearch: None,
                s3,
            },
        );
        let mut want = |key: &str, to: String, selected: bool, secret: bool| {
            let from = envfile::get(env, key);
            if from.as_deref() != Some(&to) {
                out.push(Change { key: key.into(), from, to: Some(to), secret, selected });
            }
        };
        let local = |host: &str| matches!(host, "" | "127.0.0.1" | "localhost");

        let port = get("SERVER_PORT").and_then(|p| p.parse::<u16>().ok()).filter(|p| *p > 0);
        let port = match port {
            Some(port) if !self.taken_ports(&site.name).contains(&port) => port,
            _ => self.free_app_port(&site.name),
        };
        want("SERVER_HOST", "127.0.0.1".into(), true, false);
        want("SERVER_PORT", port.to_string(), true, false);
        if has("REVERB_SERVER_PORT") || get("BROADCAST_CONNECTION").as_deref() == Some("reverb") {
            want("REVERB_SERVER_HOST", "127.0.0.1".into(), true, false);
        }

        let current = get("DATABASE_URL").and_then(|u| parse_url(&u));
        let target = switch.or(current.as_ref().map(|u| u.driver));
        match target {
            Some("sqlite") => {
                if switch.is_some() && current.as_ref().is_none_or(|u| u.driver != "sqlite") {
                    let mode = if site.lang == Lang::Rust { "?mode=rwc" } else { "" };
                    want("DATABASE_URL", format!("sqlite://database/database.sqlite{mode}"), true, false);
                }
            }
            Some(driver) => {
                let engine = match driver {
                    "pgsql" => "postgres",
                    "mariadb" => "mariadb",
                    _ if self.version("mysql").is_none() && self.version("mariadb").is_some() => "mariadb",
                    _ => "mysql",
                };
                if self.version(engine).is_some() {
                    let server = current.as_ref().filter(|u| u.driver != "sqlite");
                    let ours = switch.is_some() || server.is_some_and(|u| local(&u.host));
                    let database = server
                        .map(|u| u.database.clone())
                        .filter(|d| !d.is_empty() && d != "laravel")
                        .unwrap_or_else(|| site.name.replace('-', "_"));
                    let admin = if driver == "pgsql" { "postgres" } else { "root" };
                    // An account the user made themselves is kept, with its password.
                    let own =
                        server.filter(|u| u.driver == driver && !["", "root", "postgres"].contains(&u.user.as_str()));
                    let (user, password) = match own {
                        Some(u) => (u.user.clone(), u.password.clone()),
                        None => (admin.to_string(), self.password(engine)?),
                    };
                    let password = match password.as_str() {
                        "" => String::new(),
                        p => format!(":{}", percent_encode(p)),
                    };
                    let url = format!(
                        "{}://{}{password}@127.0.0.1:{}/{database}",
                        if driver == "pgsql" { "postgres" } else { driver },
                        percent_encode(&user),
                        self.settings().port(engine)
                    );
                    want("DATABASE_URL", url, ours, !password.is_empty());
                } else if switch.is_some() {
                    bail!("{engine} is not installed (Packages screen)");
                }
            }
            None => {}
        }
        if site.lang == Lang::Rust {
            if let Some(driver) = switch {
                let name = if driver == "pgsql" { "postgres" } else { driver };
                want("DB_CONNECTION", name.into(), true, false);
            }
        }

        if self.has_service("redis") {
            let url = get("REDIS_URL").unwrap_or_default();
            let ours = url.is_empty() || url.contains("127.0.0.1") || url.contains("localhost");
            want("REDIS_URL", format!("redis://127.0.0.1:{}", self.settings().port("redis")), ours, false);
            if !uses_redis(env) {
                for key in ["CACHE_STORE", "SESSION_DRIVER", "QUEUE_CONNECTION"] {
                    want(key, "redis".into(), false, false);
                }
            }
        }
        if self.has_service("meilisearch") && has("MEILISEARCH_HOST") {
            want("MEILISEARCH_HOST", self.local_url("meilisearch"), true, false);
            want("MEILISEARCH_KEY", self.meilisearch_key()?, true, true);
        }
        Ok(out)
    }

    /// Make the code able to talk to the database .env now names.
    pub(crate) fn native_use_driver(&self, site: &SiteInfo, driver: &str) -> Result<()> {
        match site.lang {
            Lang::Rust => {
                let file = site.dir.join("Cargo.toml");
                let before = fs::read_to_string(&file)?;
                let after = with_cargo_feature(&before, driver).context(
                    "switch the database feature of laravel-rust on in Cargo.toml yourself; Liberty could not find it",
                )?;
                if after != before {
                    write_atomic(&file, after)?;
                }
            }
            _ => {
                let file = site.dir.join("bootstrap/app.go");
                let before = fs::read_to_string(&file)?;
                let after = with_go_driver(&before, driver).with_context(|| {
                    format!("add the {driver} driver to db.Driver in bootstrap/app.go yourself, then run go mod tidy")
                })?;
                if after != before {
                    write_atomic(&file, after)?;
                    run(self.tool_in(site.lang, &site.dir)?.args(["mod", "tidy"]))?;
                }
            }
        }
        Ok(())
    }

    // ---------- health ----------

    pub(crate) fn native_health(&self, site: &SiteInfo) -> Result<Vec<Check>> {
        let dir = &site.dir;
        let file = fs::read_to_string(dir.join(".env")).ok();
        let env = file.clone().unwrap_or_default();
        let mut out: Vec<Check> = Vec::new();
        let mut add = |id, ok: bool, title: &str, detail: String, fix: Option<&str>| {
            out.push(Check {
                id,
                ok,
                title: title.into(),
                detail,
                fix: (!ok).then(|| fix.map(str::to_string)).flatten(),
            });
        };
        let language = if site.lang == Lang::Rust { "Rust" } else { "Go" };
        let tool = self.toolchain(site.lang);
        let detail = match &tool {
            Ok(exe) => exe.display().to_string(),
            Err(e) => e.to_string(),
        };
        let installable = site.lang == Lang::Go;
        add("toolchain", tool.is_ok(), language, detail, installable.then_some("Install"));

        let (lock, fetch) =
            if site.lang == Lang::Rust { ("Cargo.lock", "cargo fetch") } else { ("go.sum", "go mod download") };
        let fetched = dir.join(lock).is_file();
        add(
            "install",
            fetched,
            &format!("{language} packages"),
            if fetched { format!("{lock} is there.") } else { format!("{lock} is missing.") },
            tool.is_ok().then_some(fetch),
        );
        add(
            "env",
            file.is_some(),
            ".env file",
            if file.is_some() { "Present." } else { "Missing." }.into(),
            dir.join(".env.example").exists().then_some("Create from example"),
        );

        if file.is_some() {
            let production = is_production(site.lang, &env);
            if production {
                add(
                    "production",
                    false,
                    "Production settings",
                    "APP_ENV is production or not set, so Liberty will not change .env or the database.".into(),
                    None,
                );
            }
            let key = envfile::get(&env, "APP_KEY").is_some_and(|k| !k.is_empty());
            add(
                "key",
                key,
                "Application key",
                if key { "Set." } else { "APP_KEY is empty." }.into(),
                (fetched && !production).then_some("Generate"),
            );

            let database = effective_env(site.lang, &env);
            let driver = crate::laravel::driver(&database);
            if envfile::get(&env, "DATABASE_URL").is_none_or(|u| u.is_empty()) {
                add("database", true, "Database", "DATABASE_URL is not set.".into(), None);
            } else if driver == "sqlite" {
                let path = Self::sqlite_file(dir, &database);
                let ok = path.exists();
                let detail =
                    if ok { format!("SQLite: {}", path.display()) } else { "The SQLite file does not exist.".into() };
                add("database", ok, "Database", detail, (!production && path.starts_with(dir)).then_some("Create"));
            } else if let Some(engine) = self.own_database(&database) {
                let name = envfile::get(&database, "DB_DATABASE").unwrap_or_default();
                if self.version(engine).is_none() {
                    add("database", false, "Database", format!("{engine} is not installed (Packages screen)."), None);
                } else if self.services.state(engine).0 != State::Running {
                    add("start_db", false, "Database", format!("{engine} is not running."), Some("Start"));
                } else {
                    match self.database_exists(engine, &name) {
                        Ok(true) => add("database", true, "Database", format!("{name} on {engine}"), None),
                        Ok(false) => add(
                            "database",
                            false,
                            "Database",
                            format!("{name} does not exist on {engine}."),
                            (!production).then_some("Create"),
                        ),
                        Err(e) => add("database", false, "Database", format!("Cannot ask {engine}: {e}"), None),
                    }
                }
            } else {
                add("database", true, "Database", "Not one of Liberty's servers.".into(), None);
            }

            if !production {
                let drift: Vec<String> =
                    self.native_env_plan(site, &env, None)?.into_iter().filter(|c| c.selected).map(|c| c.key).collect();
                let detail = if drift.is_empty() {
                    "Matches Liberty.".into()
                } else {
                    format!("Different: {}", drift.join(", "))
                };
                add("sync", drift.is_empty(), ".env settings", detail, Some("Review"));
            }
            if uses_redis(&env) {
                let up = self.services.state("redis").0 == State::Running;
                add(
                    "redis",
                    up,
                    "Redis",
                    if up { "Running." } else { "This project uses Redis, and it is not running." }.into(),
                    Some("Set up"),
                );
            }
        }

        if dir.join("package.json").exists() {
            if self.node().is_none() {
                add("node", false, "Node", "Node is not on this PC.".into(), Some("Install"));
            } else if let Some(version) = self.missing_node(dir) {
                let detail =
                    format!("This project asks for Node {version}; the default is used. See the Packages screen.");
                add("node", false, "Node", detail, None);
            }
            let installed = dir.join("node_modules").is_dir();
            let detail = if installed { "Installed." } else { "node_modules/ is missing." };
            add("npm", installed, "JavaScript packages", detail.into(), self.node().is_some().then_some("npm install"));
            if crate::processes::stale_hot(dir) {
                add(
                    "hot",
                    false,
                    "Leftover dev server file",
                    "public/hot points at a Vite server that is not running.".into(),
                    Some("Remove"),
                );
            } else if installed && !dir.join("public/build/manifest.json").exists() && !dir.join("public/hot").exists()
            {
                add("assets", false, "Front-end assets", "Not built, and Vite is not running.".into(), Some("Build"));
            }
        }
        if let Some(ok) = crate::agents::still_connected(dir) {
            let detail = if ok { "Connected." } else { ".mcp.json no longer starts them through this Liberty." };
            add("agents", ok, "Coding agents", detail.into(), Some("Reconnect"));
        }

        let port = app_port(&env);
        let serving = !port_free(port);
        add(
            "server",
            serving,
            "Application server",
            if serving {
                format!("Listening on port {port}.")
            } else {
                format!("Nothing listens on port {port}. The first start compiles the project and takes a while.")
            },
            (tool.is_ok() && file.is_some()).then_some("Start"),
        );
        let web = self.services.state("nginx").0 == State::Running;
        add("web", web, "Web server", if web { "Running." } else { "Nginx is stopped." }.into(), Some("Start"));
        let host = format!("{}.test", site.name);
        let listed = hosts::current(&fs::read_to_string(hosts::system_path()).unwrap_or_default()).contains(&host);
        add(
            "hosts",
            listed,
            "Address",
            if !listed { format!("{host} is not in the hosts file.") } else { host },
            Some("Update hosts file"),
        );
        if site.https {
            let trusted = crate::certs::is_trusted(&self.root);
            let detail = if trusted { "Trusted by Windows." } else { "The browser will warn until you trust it." };
            add("trust", trusted, "Certificate", detail.into(), Some("Trust it"));
        }
        Ok(out)
    }

    pub(crate) fn native_fix(&self, site: &SiteInfo, id: &str) -> Result<()> {
        let dir = &site.dir;
        let env = read_env(dir);
        let database = effective_env(site.lang, &env);
        let not_production = || -> Result<()> {
            if is_production(site.lang, &env) {
                bail!("APP_ENV is production; Liberty does not do this here");
            }
            Ok(())
        };
        match id {
            "toolchain" if site.lang == Lang::Go => self.install_listed("go")?,
            "install" => {
                let args: &[&str] = if site.lang == Lang::Rust { &["fetch"] } else { &["mod", "download"] };
                run(self.tool_in(site.lang, dir)?.args(args))?;
            }
            "env" => {
                // Never over an existing file.
                if !dir.join(".env").exists() {
                    write_atomic(&dir.join(".env"), fs::read(dir.join(".env.example"))?)?;
                }
            }
            "key" => {
                not_production()?;
                // Replacing a key makes existing encrypted data unreadable.
                if envfile::get(&env, "APP_KEY").is_some_and(|k| !k.is_empty()) {
                    bail!("this project already has a key");
                }
                run(self.app_command(site)?.args(["key:generate", "--no-interaction"]))?;
            }
            "start_db" => {
                let engine = self.own_database(&database).context("the database is not one of Liberty's")?;
                self.start(engine)?;
            }
            "database" => {
                not_production()?;
                if crate::laravel::driver(&database) == "sqlite" {
                    let file = Self::sqlite_file(dir, &database);
                    if !file.starts_with(dir) || file.components().any(|c| c == std::path::Component::ParentDir) {
                        bail!("the SQLite file is outside the project");
                    }
                    if !file.exists() {
                        write_atomic(&file, [])?;
                    }
                } else {
                    let engine = self.own_database(&database).context("the database is not one of Liberty's")?;
                    self.create_database(engine, &envfile::get(&database, "DB_DATABASE").unwrap_or_default())?;
                }
            }
            "migrate" => {
                let ran = self.db_action(&site.name, "migrate")?;
                if !ran.ok {
                    bail!("{}", crate::util::tail(&ran.output, 30));
                }
            }
            "node" => self.install_listed("node")?,
            "npm" => self.npm(site, &["install", "--no-audit", "--no-fund"])?,
            "assets" => self.npm(site, &["run", "build"])?,
            "hot" => {
                if crate::processes::stale_hot(dir) {
                    fs::remove_file(dir.join("public/hot"))?;
                }
            }
            "redis" => self.service_setup(id)?,
            "agents" => self.connect_agents(&site.name, false, &crate::agents::cli_path()?)?,
            "server" => self.app_start(&site.name, "server")?,
            "web" => self.start("nginx")?,
            _ => bail!("unknown repair"),
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_database_url_reads_like_the_db_keys() {
        let env = effective_env(Lang::Go, "DATABASE_URL=mysql://root:p%40ss@127.0.0.1:3307/shop?x=1\n");
        for (key, value) in [("DB_CONNECTION", "mysql"), ("DB_PORT", "3307"), ("DB_DATABASE", "shop")] {
            assert_eq!(envfile::get(&env, key).as_deref(), Some(value), "{key}");
        }
        assert_eq!(envfile::get(&env, "DB_PASSWORD").as_deref(), Some("p@ss"));
        let url = parse_url("sqlite://database/database.sqlite?mode=rwc").unwrap();
        assert_eq!((url.driver, url.database.as_str()), ("sqlite", "database/database.sqlite"));
        let url = parse_url("postgres://postgres@127.0.0.1/laravel").unwrap();
        assert_eq!((url.driver, url.port, url.user.as_str()), ("pgsql", 5432, "postgres"));
        assert!(parse_url("nonsense").is_none());
        assert_eq!(effective_env(Lang::Php, "DATABASE_URL=mysql://x\n"), "DATABASE_URL=mysql://x\n");
        assert_eq!(percent_decode(&percent_encode("a@b:c/d é")), "a@b:c/d é");
    }

    #[test]
    fn switching_the_database_changes_the_code_once() {
        let cargo = "[dependencies]\nlaravel-rust = { version = \"0.4\", features = [\"database-postgres\"] }\n";
        let after = with_cargo_feature(cargo, "mysql").unwrap();
        assert!(after.contains("[\"database-mysql\", \"database-postgres\"]"), "{after}");
        assert_eq!(with_cargo_feature(&after, "mariadb").unwrap(), after);
        assert!(with_cargo_feature("[dependencies]\nlaravel-rust = \"0.4\"\n", "mysql").is_none());

        let go = "import (\n\t\"go.laravel.com/db\"\n\t\"go.laravel.com/db/postgres\"\n)\n\nvar x = []db.Driver{postgres.Driver}\n";
        let after = with_go_driver(go, "sqlite").unwrap();
        assert!(after.contains("\t\"go.laravel.com/db/sqlite\"\n\t\"go.laravel.com/db/postgres\""), "{after}");
        assert!(after.contains("[]db.Driver{sqlite.Driver, postgres.Driver}"), "{after}");
        assert_eq!(with_go_driver(&after, "sqlite").unwrap(), after);
        assert!(with_go_driver("package bootstrap\n", "mysql").is_none());
    }

    #[test]
    fn reads_a_command_list() {
        let text = "Laravel for Go\n\nUsage: app <COMMAND>\n\nOptions:\n  -q, --quiet  Errors only\n\nCommands:\n  migrate               Run the pending migrations\n\n cache\n  cache:clear           Clear the cache\n";
        let found = parse_commands(text);
        assert_eq!(found.len(), 2);
        assert_eq!(
            (found[0]["name"].as_str(), found[1]["description"].as_str()),
            (Some("migrate"), Some("Clear the cache"))
        );
    }
}
