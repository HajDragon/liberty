//! Every request from the window arrives here with typed arguments.

use liberty_core::{
    anyhow, bail, catalog, certs, config, projects, settings::Site, update, util, Context, Result, Stack,
};
use liberty_db::{statements, Action, Canceller, Change, Conn, Dialect, Filter, Page, Target};
use serde::de::DeserializeOwned;
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    path::PathBuf,
    sync::{Arc, Mutex},
};

pub struct App {
    pub stack: Stack,
    pub helper: PathBuf,
    /// Statements that can still be cancelled, by the id the window chose.
    pub running: Mutex<HashMap<String, Arc<Canceller>>>,
    /// Artisan runs the window asked to stop.
    pub stopping: Mutex<HashSet<String>>,
}

fn arg<T: DeserializeOwned>(args: &Value, name: &str) -> Result<T> {
    serde_json::from_value(args.get(name).cloned().unwrap_or(Value::Null))
        .map_err(|e| anyhow!("bad argument {name}: {e}"))
}

impl App {
    /// The command-line program sits next to this one.
    fn cli(&self) -> PathBuf {
        self.helper.with_file_name("liberty-cli.exe")
    }

    fn target(&self, engine: &str, database: &str) -> Result<Target> {
        // For SQLite the UI names a project; the file comes from that project's .env, never from the UI.
        if engine == "sqlite" {
            let file = self.stack.project_sqlite(database)?;
            let database = file.to_string_lossy().into_owned();
            return Ok(Target {
                engine: engine.into(),
                port: 0,
                user: String::new(),
                password: String::new(),
                database,
            });
        }
        if !["mysql", "mariadb", "postgres"].contains(&engine) {
            bail!("unknown database engine");
        }
        Ok(Target {
            engine: engine.to_string(),
            port: self.stack.settings().port(engine),
            user: if engine == "postgres" { "postgres" } else { "root" }.into(),
            password: self.stack.password(engine)?,
            database: database.to_string(),
        })
    }

    fn connect(&self, args: &Value) -> Result<Conn> {
        let engine: String = arg(args, "engine")?;
        let database: String = arg::<Option<String>>(args, "database")?.unwrap_or_default();
        Conn::open(&self.target(&engine, &database)?)
    }

    fn overview(&self) -> Result<Value> {
        let s = self.stack.settings();
        Ok(json!({
            "version": env!("CARGO_PKG_VERSION"),
            "root": self.stack.root.0,
            "appearance": s.appearance,
            "background": s.background,
            "autostart": s.autostart,
            "notifications": s.notifications,
            "php_in_path": s.php_in_path,
            "http_port": s.nginx.port,
            "https_port": s.https_port,
            "services": self.stack.status(),
            "sites": self.stack.sites(),
            "hosts_pending": self.stack.hosts_pending(),
            "hosts_missing": self.stack.hosts_missing(),
            "vc_runtime": util::vc_runtime(),
        }))
    }

    pub fn call(&self, method: &str, a: &Value, progress: &dyn Fn(Value)) -> Result<Value> {
        let stack = &self.stack;
        let id = || arg::<String>(a, "id");
        let series = || arg::<String>(a, "series");
        let name = || arg::<String>(a, "name");
        let schema = || arg::<Option<String>>(a, "schema").map(Option::unwrap_or_default);
        Ok(match method {
            "overview" => self.overview()?,

            // ---------- updates (not in the list command line access may use) ----------
            "update_check" => {
                let latest = update::latest()?.version;
                let newer = update::newer(&latest, env!("CARGO_PKG_VERSION"));
                json!({ "latest": latest, "newer": newer })
            }
            // main.rs restarts the app once this succeeds.
            "update_install" => {
                let release = update::latest()?;
                if !update::newer(&release.version, env!("CARGO_PKG_VERSION")) {
                    bail!("Liberty is already up to date");
                }
                let app = self.helper.parent().context("Liberty's folder")?;
                update::install(&stack.root, &release, app, &|done, total| {
                    progress(json!({ "service": "liberty", "version": release.version, "done": done, "total": total }));
                })?;
                Value::Null
            }

            // ---------- services ----------
            "start" => json!(stack.start(&id()?)?),
            "stop" => json!(stack.stop(&id()?, arg::<Option<bool>>(a, "force")?.unwrap_or(false))?),
            "restart" => json!(stack.restart(&id()?)?),
            "start_all" => json!(stack.start_all()),
            "stop_all" => json!(stack.stop_all()),
            "enable" => {
                let (id, on): (String, bool) = (id()?, arg(a, "enabled")?);
                json!(stack.update(|s| {
                    if let Some(server) = s.server_mut(&id) {
                        server.enabled = on;
                    }
                })?)
            }

            // ---------- app preferences ----------
            "set_appearance" => {
                let appearance: String = arg(a, "appearance")?;
                json!(stack.update(|s| s.appearance = appearance)?)
            }
            "set_background" => json!(stack.set_background(&arg::<String>(a, "id")?)?),
            "set_photo" => json!(stack.set_photo(arg::<Option<String>>(a, "data")?.as_deref())?),
            "photo" => {
                json!(stack.photo())
            }
            "set_autostart" => {
                let on: bool = arg(a, "enabled")?;
                json!(stack.update(|s| s.autostart = on)?)
            }
            "set_notifications" => {
                let on: bool = arg(a, "enabled")?;
                json!(stack.update(|s| s.notifications = on)?)
            }
            "shares" => json!(stack.shares()),
            "share_start" => json!(stack.share_start(&name()?)?),
            "share_stop" => json!(stack.share_stop(&name()?)?),
            "timing" => json!(stack.timing(&name()?, arg(a, "minutes")?)?),
            "dumps" => json!(stack.dumps(&name()?)?),
            "set_dumps" => json!(stack.set_dumps(arg(a, "enabled")?)?),
            "dumps_clear" => json!(stack.dumps_clear()?),
            "set_timing" => {
                let on: bool = arg(a, "enabled")?;
                json!(stack.apply("nginx", |s| s.timing = on)?)
            }
            "set_https_port" => {
                let port: u16 = arg(a, "port")?;
                json!(stack.apply("nginx", |s| s.https_port = port)?)
            }

            // ---------- packages ----------
            "packages" => {
                let mut rows: Vec<Value> = catalog::packages()
                    .into_iter()
                    .filter(|p| p.service != "wordpress")
                    .map(|p| {
                        let installed = catalog::installed(&stack.root, &p.service).contains(&p.version);
                        json!({ "service": p.service, "version": p.version, "size_mb": p.size_mb, "note": p.note,
                                "installed": installed, "listed": true })
                    })
                    .collect();
                // Versions the user dropped into bin/ by hand.
                for service in [
                    "nginx",
                    "php",
                    "mysql",
                    "mariadb",
                    "postgres",
                    "mailpit",
                    "redis",
                    "meilisearch",
                    "rustfs",
                    "composer",
                    "cloudflared",
                    "node",
                    "go",
                    "laravel",
                ] {
                    for version in catalog::installed(&stack.root, service) {
                        if !rows.iter().any(|r| r["service"] == service && r["version"] == version.as_str()) {
                            rows.push(json!({ "service": service, "version": version, "size_mb": 0,
                                              "note": "Added by hand, not verified.", "installed": true, "listed": false }));
                        }
                    }
                }
                let pinned: BTreeMap<String, String> =
                    stack.service_ids().into_iter().filter_map(|id| stack.version(&id).map(|v| (id, v))).collect();
                json!({ "packages": rows, "active": pinned })
            }
            "install" => {
                let (service, version): (String, String) = (arg(a, "service")?, arg(a, "version")?);
                let package = catalog::packages()
                    .into_iter()
                    .find(|p| p.service == service && p.version == version)
                    .context("that version is not in the download list")?;
                catalog::install(&stack.root, &package, &|done, total| {
                    progress(json!({ "service": service, "version": version, "done": done, "total": total }));
                })?;
                // First install of a service switches it on and writes its config.
                stack.refresh_sites()?;
                Value::Null
            }
            "uninstall" => {
                let (service, version): (String, String) = (arg(a, "service")?, arg(a, "version")?);
                if service == "php" {
                    stack.php_remove(&version)?;
                } else {
                    let active = stack.version(&service).as_deref() == Some(version.as_str());
                    if active && stack.services.state(&service).0 == liberty_core::services::State::Running {
                        bail!("stop the service before removing the version in use");
                    }
                    catalog::uninstall(&stack.root, &service, &version)?;
                }
                Value::Null
            }
            "use_version" => {
                let (service, version): (String, String) = (arg(a, "service")?, arg(a, "version")?);
                if service == "php" {
                    let series = catalog::series("php", &version);
                    let id = format!("php:{series}");
                    json!(stack.apply(&id, |s| s.php.entry(series).or_default().version = version)?)
                } else {
                    let running = stack.services.state(&service).0 == liberty_core::services::State::Running;
                    if running {
                        stack.stop(&service, false)?;
                    }
                    let key = service.clone();
                    stack.update(|s| {
                        if let Some(server) = s.server_mut(&key) {
                            server.version = version;
                        }
                    })?;
                    if running {
                        stack.start(&service)?;
                    }
                    Value::Null
                }
            }

            // ---------- configuration ----------
            "schema" => config::schema(),
            "config" => {
                let id = id()?;
                let s = stack.settings();
                if let Some(series) = id.strip_prefix("php:") {
                    let php = s.php.get(series).cloned().unwrap_or_default();
                    json!({ "values": php.values, "workers": php.workers })
                } else {
                    let server = s.server(&id).context("unknown service")?;
                    json!({ "values": server.values, "port": server.port, "takeover": server.takeover,
                            "https_port": s.https_port, "has_password": !server.password.is_empty() })
                }
            }
            "save_config" => {
                let id = id()?;
                let values: BTreeMap<String, String> = arg(a, "values")?;
                let port: Option<u16> = arg(a, "port")?;
                let takeover: Option<bool> = arg(a, "takeover")?;
                if port == Some(0) {
                    bail!("the port must be between 1 and 65535");
                }
                let target = id.clone();
                stack.apply(&id, move |s| {
                    if let Some(series) = target.strip_prefix("php:") {
                        s.php.entry(series.to_string()).or_default().values = values;
                    } else if let Some(server) = s.server_mut(&target) {
                        server.values = values;
                        server.port = port.unwrap_or(server.port);
                        server.takeover = takeover.unwrap_or(server.takeover);
                    }
                })?;
                Value::Null
            }
            "read_custom" => json!(stack.read_custom(&id()?)?),
            "write_custom" => json!(stack.write_custom(&id()?, &arg::<String>(a, "content")?)?),
            "read_generated" => json!(stack.read_generated(&id()?)?),

            // ---------- PHP ----------
            "php_list" => json!(stack.php_list()),
            "php_set_default" => json!(stack.php_set_default(&series()?)?),
            "php_set_workers" => json!(stack.php_set_workers(&series()?, arg(a, "workers")?)?),
            "extensions" => json!(stack.extensions(&series()?)?),
            "set_extension" => json!(stack.set_extension(&series()?, &name()?, arg(a, "enabled")?)?),
            "get_extension" => json!(match name()?.as_str() {
                "xdebug" => stack.get_xdebug(&series()?)?,
                "redis" => stack.get_phpredis(&series()?)?,
                _ => bail!("no download for that extension"),
            }),
            "add_extension" => json!(stack.add_extension(&series()?, &arg::<PathBuf>(a, "path")?)?),
            "extension_info" => json!(stack.extension_info(&series()?, &name()?)?),
            "php_directives" => json!(stack.php_directives(&series()?)?),
            "php_in_terminal" => json!(stack.php_in_terminal(arg(a, "enabled")?)?),

            // ---------- sites ----------
            "sites" => {
                let s = stack.settings();
                json!(stack
                    .sites()
                    .into_iter()
                    .map(|info| {
                        let cfg = s.sites.get(&info.name).cloned().unwrap_or_default();
                        json!({ "info": info, "config": cfg })
                    })
                    .collect::<Vec<_>>())
            }
            "save_site" => json!(stack.save_site(&name()?, arg::<Site>(a, "site")?)?),
            "remove_site" => json!(stack.remove_site(&name()?)?),
            "refresh_sites" => json!(stack.refresh_sites()?),
            "create_project" => {
                let starter = arg::<Option<projects::Starter>>(a, "starter")?.unwrap_or_default();
                json!(stack.create_project_with(&name()?, &arg::<String>(a, "kind")?, &starter)?)
            }
            "project_kinds" => json!(projects::KINDS),
            "project" => json!(stack.project(&name()?)?),
            "health" => json!(stack.health(&name()?)?),
            "fix" => json!(stack.fix(&name()?, &id()?)?),
            "env_plan" => {
                let mut changes = stack.env_plan(&name()?, arg::<Option<String>>(a, "database")?.as_deref())?;
                // Passwords never travel to the window; env_apply works them out again.
                for change in changes.iter_mut().filter(|c| c.secret) {
                    for value in [&mut change.from, &mut change.to].into_iter().flatten() {
                        if !value.is_empty() && value.as_str() != "null" {
                            *value = "••••••".into();
                        }
                    }
                }
                json!(changes)
            }
            "env_apply" => {
                let database = arg::<Option<String>>(a, "database")?;
                json!(stack.env_apply(&name()?, database.as_deref(), &arg::<Vec<String>>(a, "keys")?)?)
            }
            "migration_status" => json!(stack.migration_status(&name()?)?),
            "laravel_log" => json!(stack.laravel_log(&name()?, arg::<Option<String>>(a, "file")?.as_deref())?),
            "laravel_log_clear" => json!(stack.laravel_log_clear(&name()?, &arg::<String>(a, "file")?)?),
            "db_action" => json!(stack.db_action(&name()?, &id()?)?),
            "snapshots" => json!(stack.snapshots(&name()?)?),
            "snapshot" => json!(stack.snapshot(&name()?, &arg::<String>(a, "label")?)?),
            "snapshot_restore" => json!(stack.snapshot_restore(&name()?, &id()?)?),
            "snapshot_delete" => json!(stack.snapshot_delete(&name()?, &id()?)?),
            "artisan_commands" => json!(stack.artisan_commands(&name()?)?),
            "artisan_run" => {
                let run: String = arg(a, "run")?;
                let stopping = || self.stopping.lock().unwrap_or_else(|e| e.into_inner());
                let result = stack.artisan_run(&name()?, &arg::<String>(a, "line")?, &|| stopping().contains(&run));
                stopping().remove(&run);
                json!(result?)
            }
            "artisan_stop" => {
                self.stopping.lock().unwrap_or_else(|e| e.into_inner()).insert(arg(a, "run")?);
                Value::Null
            }
            // ---------- a project's packages and tasks ----------
            "project_packages" => json!(stack.packages_of(&name()?)?),
            "package_search" => json!(stack.package_search(&name()?, &arg::<String>(a, "query")?)?),
            "package_command" | "package_run" => {
                let (action, package): (String, String) = (arg(a, "action")?, arg(a, "package")?);
                let version = arg::<Option<String>>(a, "version")?.unwrap_or_default();
                let dev = arg::<Option<bool>>(a, "dev")?.unwrap_or(false);
                if method == "package_command" {
                    return Ok(json!(stack.package_command(&name()?, &action, &package, &version, dev)?));
                }
                let run: String = arg(a, "run")?;
                let stopping = || self.stopping.lock().unwrap_or_else(|e| e.into_inner());
                let result =
                    stack.package_change(&name()?, (&action, &package, &version, dev), &|| stopping().contains(&run));
                stopping().remove(&run);
                json!(result?)
            }
            "tasks" => json!(stack.tasks(&name()?)?),
            "task_run" => {
                let run: String = arg(a, "run")?;
                let stopping = || self.stopping.lock().unwrap_or_else(|e| e.into_inner());
                let result = stack.task_run(&name()?, &id()?, &|| stopping().contains(&run));
                stopping().remove(&run);
                json!(result?)
            }
            "queue" => json!(stack.queue(&name()?)?),
            "queue_action" => {
                json!(stack.queue_action(&name()?, &id()?, &arg::<Option<String>>(a, "job")?.unwrap_or_default())?)
            }
            "mail_status" => json!(stack.mail_status(&name()?)?),
            "agents" => json!(stack.agents(&name()?, &self.cli())?),
            "connect_agents" => json!(stack.connect_agents(&name()?, arg(a, "boost")?, &self.cli())?),
            "service_setup" => json!(stack.service_setup(&id()?)?),
            "project_services" => json!(stack.project_services(&name()?)?),
            "service_require" => json!(stack.service_require(&name()?, &id()?)?),
            "mail_list" => json!(stack.mail_list(arg::<Option<String>>(a, "name")?.as_deref())?),
            "mail_message" => json!(stack.mail_message(&id()?)?),
            "mail_delete" => json!(stack.mail_delete(&arg::<Vec<String>>(a, "ids")?)?),
            "app_processes" => json!(stack.app_processes(&name()?)?),
            "app_start" => json!(stack.app_start(&name()?, &id()?)?),
            "app_stop" => json!(stack.app_stop(&name()?, &id()?)?),
            "app_log" => json!(stack.app_log(&name()?, &id()?)?),
            "sync_hosts" => json!(stack.sync_hosts(&self.helper)?),
            "ca_status" => {
                json!({ "trusted": certs::is_trusted(&stack.root), "path": certs::ca_cert_path(&stack.root) })
            }
            "trust_ca" => json!(stack.trust_ca()?),
            "untrust_ca" => json!(certs::untrust(&stack.root)?),
            "open" => {
                let what: String = arg(a, "what")?;
                let site = arg::<Option<String>>(a, "name")?;
                let dir = match &site {
                    Some(n) => Some(stack.sites().into_iter().find(|s| &s.name == n).context("no such site")?),
                    None => None,
                };
                match what.as_str() {
                    "site" => {
                        let s = dir.context("choose a site")?;
                        let settings = stack.settings();
                        let (scheme, port, usual) = if s.https {
                            ("https", settings.https_port, 443)
                        } else {
                            ("http", settings.nginx.port, 80)
                        };
                        let suffix = if port == usual { String::new() } else { format!(":{port}") };
                        util::command("explorer").arg(format!("{scheme}://{}.test{suffix}", s.name)).spawn()?;
                    }
                    "vcredist" => {
                        util::command("explorer")
                            .arg("https://learn.microsoft.com/en-us/cpp/windows/latest-supported-vc-redist")
                            .spawn()?;
                    }
                    "mailpit" => {
                        util::command("explorer")
                            .arg(format!("http://127.0.0.1:{}", stack.settings().mailpit.port))
                            .spawn()?;
                    }
                    "rustfs" => {
                        util::command("explorer")
                            .arg(format!("http://127.0.0.1:{}", stack.settings().rustfs.port + 1))
                            .spawn()?;
                    }
                    "folder" => {
                        let path = dir.map(|s| s.dir).unwrap_or_else(|| stack.root.0.clone());
                        util::command("explorer").arg(path).spawn()?;
                    }
                    "terminal" => {
                        // The site's own PHP, with its settings, Composer and the database tools.
                        let series = match &dir {
                            Some(site) => site.php.clone(),
                            None => stack.php_list().into_iter().find(|p| p.default).map(|p| p.series),
                        };
                        let path = dir.map(|s| s.dir).unwrap_or_else(|| stack.root.www());
                        // Liberty's own folder, for liberty-cli.
                        let mut front: Vec<PathBuf> = self.helper.parent().map(PathBuf::from).into_iter().collect();
                        for db in ["mysql", "mariadb", "postgres"] {
                            if let Ok(bin) = stack.tool(db, "bin") {
                                front.push(bin);
                            }
                        }
                        for exe in [stack.node_for(&path), stack.go_exe(), stack.cargo_exe()].into_iter().flatten() {
                            front.extend(exe.parent().map(PathBuf::from));
                        }
                        let php = series.map(|series| stack.php_env(&series)).transpose()?;
                        let (rest, vars) = match php {
                            Some(php) => (php.path, php.vars),
                            None => (std::env::var_os("PATH").unwrap_or_default(), Vec::new()),
                        };
                        front.extend(std::env::split_paths(&rest));
                        std::process::Command::new("powershell")
                            .args(["-NoExit", "-NoLogo"])
                            .current_dir(path)
                            .env("PATH", std::env::join_paths(front)?)
                            .envs(vars)
                            .creation_flags_new_console()
                            .spawn()?;
                    }
                    _ => bail!("cannot open that"),
                }
                Value::Null
            }

            // ---------- logs ----------
            "log_files" => json!(stack.log_files()),
            "read_log" => json!(stack.read_log(&name()?)?),

            // ---------- database editor ----------
            "jetbrains_datasource" => json!(stack.jetbrains_datasource(&name()?)?),
            "project_databases" => json!(stack.project_databases()),
            "databases" => json!(self.connect(a)?.databases()?),
            "tables" => {
                let database: String = arg(a, "database")?;
                json!(self.connect(a)?.tables(&database)?)
            }
            "table" => json!(self.connect(a)?.table(&schema()?, &name()?)?),
            "definition" => json!(self.connect(a)?.definition(&schema()?, &name()?)?),
            "rows" => json!(self.connect(a)?.rows(&schema()?, &name()?, &arg::<Page>(a, "page")?)?),
            "count" => json!(self.connect(a)?.count(&schema()?, &name()?, &arg::<Vec<Filter>>(a, "filters")?)?),
            "preview" => json!(self.connect(a)?.preview(&schema()?, &name()?, &arg::<Vec<Change>>(a, "changes")?)?),
            "apply" => json!(self.connect(a)?.apply(&schema()?, &name()?, &arg::<Vec<Change>>(a, "changes")?)?),
            "query" => {
                let sql: String = arg(a, "sql")?;
                let run: String = arg(a, "run")?;
                let mut conn = self.connect(a)?;
                let lock = || self.running.lock().unwrap_or_else(|e| e.into_inner());
                lock().insert(run.clone(), Arc::new(conn.canceller()));
                let result = conn.query(&sql, 10_000);
                lock().remove(&run);
                json!(result?)
            }
            "cancel" => {
                let run: String = arg(a, "run")?;
                let canceller = self.running.lock().unwrap_or_else(|e| e.into_inner()).get(&run).cloned();
                if let Some(c) = canceller {
                    c.cancel()?;
                }
                Value::Null
            }
            "structure_preview" => {
                let engine: String = arg(a, "engine")?;
                json!(statements(Dialect::of(&engine), &arg::<Action>(a, "change")?)?)
            }
            "structure_run" => {
                let engine: String = arg(a, "engine")?;
                let sql = statements(Dialect::of(&engine), &arg::<Action>(a, "change")?)?;
                let mut conn = self.connect(a)?;
                for statement in &sql {
                    conn.query(statement, 1)?;
                }
                json!(sql)
            }
            "variables" => json!(self.connect(a)?.variables()?),
            "processes" => json!(self.connect(a)?.processes()?),
            "users" => json!(self.connect(a)?.users()?),
            "grants" => {
                let user: String = arg(a, "user")?;
                let host: String = arg::<Option<String>>(a, "host")?.unwrap_or_default();
                json!(self.connect(a)?.grants(&user, &host)?)
            }
            "export_csv" => {
                let sql: String = arg(a, "sql")?;
                json!(self.connect(a)?.export_csv(&sql, &arg::<PathBuf>(a, "path")?)?)
            }
            "import_csv" => json!(self.connect(a)?.import_csv(&schema()?, &name()?, &arg::<PathBuf>(a, "path")?)?),
            "dump" => {
                let (engine, database): (String, String) = (arg(a, "engine")?, arg(a, "database")?);
                json!(stack.dump(&engine, &database, &arg::<PathBuf>(a, "path")?)?)
            }
            "restore" => {
                let (engine, database): (String, String) = (arg(a, "engine")?, arg(a, "database")?);
                json!(stack.restore(&engine, &database, &arg::<PathBuf>(a, "path")?)?)
            }
            "backup" => {
                let (engine, database): (String, String) = (arg(a, "engine")?, arg(a, "database")?);
                json!(stack.backup(&engine, &database)?)
            }
            "backups" => json!(stack.backups()),
            "delete_backup" => json!(stack.delete_backup(&name()?)?),
            "copy_database" => {
                let (engine, database, to): (String, String, String) =
                    (arg(a, "engine")?, arg(a, "database")?, arg(a, "to")?);
                if engine == "postgres" || to == "postgres" || engine == to {
                    bail!("databases can be copied between MySQL and MariaDB only");
                }
                let mut target = Conn::open(&self.target(&to, "")?)?;
                if target.databases()?.iter().any(|d| d.eq_ignore_ascii_case(&database)) {
                    bail!("{to} already has a database called {database}; nothing was changed");
                }
                let file = stack.backup(&engine, &database)?;
                for sql in statements(Dialect::MySql, &Action::CreateDatabase { name: database.clone() })? {
                    target.query(&sql, 1)?;
                }
                json!(stack.restore_across(&to, &database, &file)?)
            }
            "set_admin_password" => {
                self.set_admin_password(&arg::<String>(a, "engine")?, &arg::<String>(a, "password")?)?
            }
            "remember_password" => {
                // The server already has this password (for example after moving PCs).
                let (engine, password): (String, String) = (arg(a, "engine")?, arg(a, "password")?);
                let mut target = self.target_without_password(&engine);
                target.password = password.clone();
                Conn::open(&target)?;
                self.store_password(&engine, &password)?
            }
            _ => bail!("unknown request {method}"),
        })
    }

    fn target_without_password(&self, engine: &str) -> Target {
        Target {
            engine: engine.to_string(),
            port: self.stack.settings().port(engine),
            user: if engine == "postgres" { "postgres" } else { "root" }.into(),
            password: String::new(),
            database: String::new(),
        }
    }

    fn store_password(&self, engine: &str, password: &str) -> Result<Value> {
        let stored = util::protect(password)?;
        let engine = engine.to_string();
        self.stack.update(|s| {
            if let Some(server) = s.server_mut(&engine) {
                server.password = stored;
            }
        })?;
        Ok(Value::Null)
    }

    /// Change the root/postgres password and remember it, so Liberty keeps control.
    fn set_admin_password(&self, engine: &str, password: &str) -> Result<Value> {
        let mut conn = Conn::open(&self.target(engine, "")?)?;
        let (user, hosts): (&str, Vec<String>) = if engine == "postgres" {
            ("postgres", vec![String::new()])
        } else {
            let rows = conn.users()?.rows;
            let hosts = rows.iter().filter(|r| r[0].as_deref() == Some("root")).filter_map(|r| r[1].clone()).collect();
            ("root", hosts)
        };
        for host in hosts {
            let action = Action::SetPassword { user: user.into(), host, password: password.into() };
            for sql in statements(Dialect::of(engine), &action)? {
                conn.query(&sql, 1)?;
            }
        }
        self.store_password(engine, password)?;
        if engine == "postgres" {
            // Without this PostgreSQL would never ask for the password.
            self.stack.set_postgres_auth(!password.is_empty())?;
        }
        Ok(Value::Null)
    }
}

trait NewConsole {
    fn creation_flags_new_console(&mut self) -> &mut Self;
}

impl NewConsole for std::process::Command {
    fn creation_flags_new_console(&mut self) -> &mut Self {
        use std::os::windows::process::CommandExt;
        self.creation_flags(0x0000_0010)
    }
}
