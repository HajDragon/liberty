//! Laravel projects: what they are, what is wrong with them, and keeping .env in step.

use crate::{
    catalog, certs, config, envfile,
    extras::{bucket_name, uses_meilisearch, uses_redis, uses_s3, S3_ACCESS_KEY},
    hosts,
    native::{effective_env, is_production},
    processes::stale_hot,
    services::State,
    sites::{Lang, SiteInfo},
    util::{command, run, stamp, tail, write_atomic},
    Stack,
};
use anyhow::{bail, Context, Result};
use serde::Serialize;
use serde_json::Value;
use std::{
    ffi::OsString,
    fs,
    path::{Path, PathBuf},
    process::Command,
};

const MAILPIT_SMTP: u16 = 1025;
const NOTABLE: [&str; 7] = ["reverb", "horizon", "scout", "octane", "telescope", "pulse", "boost"];

#[derive(Serialize)]
pub struct Project {
    pub name: String,
    pub lang: Lang,
    pub dir: PathBuf,
    pub version: String,
    pub requires_php: String,
    pub php: String,
    pub database: String,
    pub app_url: String,
    pub packages: Vec<String>,
    pub production: bool,
}

#[derive(Serialize)]
pub struct ProjectDatabase {
    pub project: String,
    /// "sqlite", "mysql", "mariadb", "postgres", or empty with a note saying why not.
    pub engine: String,
    /// What the editor opens: the database name, or the project name for SQLite.
    pub database: String,
    pub label: String,
    pub note: Option<String>,
}

#[derive(Serialize)]
pub struct Check {
    pub id: &'static str,
    pub ok: bool,
    pub title: String,
    pub detail: String,
    /// Button text when Liberty can repair this.
    pub fix: Option<String>,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Change {
    pub key: String,
    pub from: Option<String>,
    /// `None` comments the key out.
    pub to: Option<String>,
    pub secret: bool,
    /// Ticked by default. Off when it would replace what looks like a real remote service.
    pub selected: bool,
}

/// What the app currently provides, for comparing with .env.
pub struct Provides<'a> {
    pub url: String,
    pub host: String,
    pub laravel: u64,
    /// Port and administrator password of the database server in question.
    pub database: Option<(u16, String)>,
    /// Database name to use when the project has none yet.
    pub new_database: String,
    pub mail: bool,
    /// Driver the user asked to switch to; `None` keeps the one in .env.
    pub switch: Option<&'a str>,
    pub reverb: Option<Reverb>,
    /// Port of Liberty's Redis, when it is switched on.
    pub redis: Option<u16>,
    /// Address and key of Meilisearch, for projects with Laravel Scout.
    pub meilisearch: Option<(String, String)>,
    /// Liberty's S3 storage, for projects that use S3.
    pub s3: Option<S3>,
}

pub struct S3 {
    pub endpoint: String,
    pub secret: String,
    pub bucket: String,
}

/// Set for projects with Laravel Reverb installed.
pub struct Reverb {
    /// Where Reverb itself listens.
    pub port: u16,
    /// What the browser connects to, through Nginx.
    pub public: (u16, &'static str),
    /// Used only when .env has none.
    pub id: String,
    pub key: String,
    pub secret: String,
}

pub fn reverb_port(env: &str) -> u16 {
    envfile::get(env, "REVERB_SERVER_PORT").and_then(|p| p.parse().ok()).unwrap_or(8080)
}

pub fn requires(dir: &Path, package: &str) -> bool {
    let composer = json(&dir.join("composer.json"));
    ["require", "require-dev"].iter().any(|k| !composer[k][package].is_null())
}

/// App key and port Nginx should pass WebSocket connections to.
pub fn reverb_route(dir: &Path) -> Option<(String, u16)> {
    let env = fs::read_to_string(dir.join(".env")).ok()?;
    // Rust and Go have no composer.json to say so; their .env does.
    if !requires(dir, "laravel/reverb") && envfile::get(&env, "BROADCAST_CONNECTION").as_deref() != Some("reverb") {
        return None;
    }
    let key = envfile::get(&env, "REVERB_APP_KEY")?;
    // It goes into the Nginx config, so nothing but letters and digits.
    (!key.is_empty() && key.chars().all(|c| c.is_ascii_alphanumeric())).then(|| (key, reverb_port(&env)))
}

fn local(host: &str) -> bool {
    matches!(host, "" | "127.0.0.1" | "localhost")
}

fn local_url(url: &str) -> bool {
    let rest = url.split("://").last().unwrap_or_default();
    local(rest.split([':', '/']).next().unwrap_or_default())
}

/// The driver named in .env; Laravel falls back to SQLite.
pub fn driver(env: &str) -> String {
    envfile::get(env, "DB_CONNECTION").filter(|d| !d.is_empty()).unwrap_or_else(|| "sqlite".into())
}

fn default_port(driver: &str) -> u16 {
    if driver == "pgsql" {
        5432
    } else {
        3306
    }
}

pub fn plan(env: &str, p: &Provides) -> Vec<Change> {
    let get = |k: &str| envfile::get(env, k);
    let value = |k: &str| get(k).unwrap_or_default();
    let mut out = Vec::new();
    let mut want = |key: &str, to: Option<String>, selected: bool| {
        let from = get(key);
        if from != to {
            out.push(Change {
                key: key.into(),
                from,
                to,
                secret: key.ends_with("PASSWORD") || key.contains("SECRET") || key == "MEILISEARCH_KEY",
                selected,
            });
        }
    };

    want("APP_URL", Some(p.url.clone()), true);
    let session = value("SESSION_DOMAIN");
    if !["", "null"].contains(&session.as_str()) && session.trim_start_matches('.') != p.host {
        want("SESSION_DOMAIN", Some(p.host.clone()), true);
    }

    let current = driver(env);
    let target = p.switch.unwrap_or(&current);
    let server = |d: &str| matches!(d, "mysql" | "mariadb" | "pgsql");
    if target == "sqlite" {
        if p.switch.is_some() && current != "sqlite" {
            want("DB_CONNECTION", Some("sqlite".into()), true);
            // Otherwise SQLite would read the old database name as a file path.
            if get("DB_DATABASE").is_some() {
                want("DB_DATABASE", None, true);
            }
        }
    } else if let (true, Some((port, password))) = (server(target), &p.database) {
        // Laravel 10 and older have no "mariadb" connection.
        let connection = if target == "mariadb" && p.laravel < 11 { "mysql" } else { target };
        // A remote server in .env is left alone unless the user asked to switch.
        let ours = p.switch.is_some() || (local(&value("DB_HOST")) && value("DB_URL").is_empty());
        want("DB_CONNECTION", Some(connection.into()), ours);
        want("DB_HOST", Some("127.0.0.1".into()), ours);
        want("DB_PORT", Some(port.to_string()), ours);
        let name = value("DB_DATABASE");
        if !server(&current) || name.is_empty() {
            want("DB_DATABASE", Some(p.new_database.clone()), ours);
        }
        let admin = if target == "pgsql" { "postgres" } else { "root" };
        let user = value("DB_USERNAME");
        // An account the user made themselves is kept, with its password.
        let own_account = current == target && !["", "root", "postgres"].contains(&user.as_str());
        if !own_account {
            want("DB_USERNAME", Some(admin.into()), ours);
            if !(password.is_empty() && value("DB_PASSWORD").is_empty()) {
                want("DB_PASSWORD", Some(password.clone()), ours);
            }
        }
        if get("DB_URL").is_some_and(|u| !u.is_empty()) {
            want("DB_URL", None, ours);
        }
    }

    if let Some(r) = &p.reverb {
        // PHP talks to Reverb directly; only the browser goes through Nginx and TLS.
        let host = value("REVERB_HOST");
        let ours = local(&host) || host.starts_with("${") || host == p.host;
        for (key, new) in [("REVERB_APP_ID", &r.id), ("REVERB_APP_KEY", &r.key), ("REVERB_APP_SECRET", &r.secret)] {
            if value(key).is_empty() {
                want(key, Some(new.clone()), true);
            }
        }
        want("REVERB_HOST", Some("127.0.0.1".into()), ours);
        want("REVERB_PORT", Some(r.port.to_string()), ours);
        want("REVERB_SCHEME", Some("http".into()), ours);
        want("REVERB_SERVER_PORT", Some(r.port.to_string()), ours);
        if get("VITE_REVERB_APP_KEY").is_none() {
            let key = value("REVERB_APP_KEY");
            want("VITE_REVERB_APP_KEY", Some(if key.is_empty() { r.key.clone() } else { key }), true);
        }
        want("VITE_REVERB_HOST", Some(p.host.clone()), ours);
        want("VITE_REVERB_PORT", Some(r.public.0.to_string()), ours);
        want("VITE_REVERB_SCHEME", Some(r.public.1.into()), ours);
    }

    // Moving cache, sessions or the queue is offered, never chosen for you.
    if let Some(port) = p.redis {
        // Kept right even before anything uses it, so ticking a driver is enough.
        let ours = local(&value("REDIS_HOST"));
        want("REDIS_HOST", Some("127.0.0.1".into()), ours);
        want("REDIS_PORT", Some(port.to_string()), ours);
        let cache =
            if get("CACHE_STORE").is_none() && get("CACHE_DRIVER").is_some() { "CACHE_DRIVER" } else { "CACHE_STORE" };
        for key in [cache, "SESSION_DRIVER", "QUEUE_CONNECTION"] {
            want(key, Some("redis".into()), false);
        }
    }

    if let Some((url, key)) = &p.meilisearch {
        // Scout falls back to Algolia, so an Algolia account means the project relies on that.
        let unset = value("SCOUT_DRIVER").is_empty() && value("ALGOLIA_APP_ID").is_empty();
        let ours = (unset || uses_meilisearch(env)) && local_url(&value("MEILISEARCH_HOST"));
        want("SCOUT_DRIVER", Some("meilisearch".into()), ours);
        want("MEILISEARCH_HOST", Some(url.clone()), ours);
        want("MEILISEARCH_KEY", Some(key.clone()), ours);
    }

    if let Some(s3) = &p.s3 {
        // A key without a local address looks like real cloud storage.
        let endpoint = value("AWS_ENDPOINT");
        let ours = if endpoint.is_empty() { value("AWS_ACCESS_KEY_ID").is_empty() } else { local_url(&endpoint) };
        want("AWS_ACCESS_KEY_ID", Some(S3_ACCESS_KEY.into()), ours);
        want("AWS_SECRET_ACCESS_KEY", Some(s3.secret.clone()), ours);
        if value("AWS_DEFAULT_REGION").is_empty() {
            want("AWS_DEFAULT_REGION", Some("us-east-1".into()), ours);
        }
        if value("AWS_BUCKET").is_empty() {
            want("AWS_BUCKET", Some(s3.bucket.clone()), ours);
        }
        want("AWS_ENDPOINT", Some(s3.endpoint.clone()), ours);
        want("AWS_USE_PATH_STYLE_ENDPOINT", Some("true".into()), ours);
        want("FILESYSTEM_DISK", Some("s3".into()), false);
    }

    if p.mail {
        let mailer = value("MAIL_MAILER");
        let ours = local(&value("MAIL_HOST")) && ["", "log", "smtp", "array"].contains(&mailer.as_str());
        want("MAIL_MAILER", Some("smtp".into()), ours);
        want("MAIL_HOST", Some("127.0.0.1".into()), ours);
        want("MAIL_PORT", Some(MAILPIT_SMTP.to_string()), ours);
        want("MAIL_USERNAME", Some(p.host.trim_end_matches(".test").into()), ours);
        if !["", "null"].contains(&value("MAIL_PASSWORD").as_str()) {
            want("MAIL_PASSWORD", Some("null".into()), ours);
        }
    }
    out
}

fn json(path: &Path) -> Value {
    fs::read_to_string(path).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or(Value::Null)
}

/// Lowest PHP a constraint such as "^8.3" or "^8.2|^8.4" allows.
// shortcut: upper bounds are ignored, add them if a project ever caps its PHP version.
fn minimum_php(constraint: &str) -> Option<String> {
    constraint
        .split('|')
        .filter_map(|part| {
            let start = part.find(|c: char| c.is_ascii_digit())?;
            let number: String = part[start..].chars().take_while(|c| c.is_ascii_digit() || *c == '.').collect();
            let mut pieces = number.split('.');
            Some(format!("{}.{}", pieces.next()?, pieces.next().filter(|m| !m.is_empty()).unwrap_or("0")))
        })
        .min_by_key(|v| catalog::version_key(v))
}

fn database_name(site: &str) -> String {
    site.replace('-', "_")
}

fn safe_database(name: &str) -> Result<()> {
    if name.is_empty() || name.len() > 63 || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-') {
        bail!("Liberty only creates databases named with letters, digits, _ and -; {name} is not");
    }
    Ok(())
}

/// Everything a command needs to run PHP the way this app configures it.
pub struct PhpEnv {
    pub exe: PathBuf,
    pub path: OsString,
    pub vars: Vec<(&'static str, PathBuf)>,
}

impl Stack {
    /// A php.ini for command-line use, plus `php` and `composer` first on PATH.
    pub fn php_env(&self, series: &str) -> Result<PhpEnv> {
        let id = format!("php:{series}");
        let version = self.version(&id).context("install PHP first")?;
        let dir = self.root.version_dir("php", &version);
        let shell = self.root.run().join("shell").join(series);
        write_atomic(&shell.join("php.ini"), config::php_ini(&self.root, &self.settings(), series, &version))?;
        config::ensure_custom(&self.root, &id)?;
        let custom = config::custom_files(&self.root, &id)[0].parent().context("custom folder")?.to_path_buf();
        let exe = dir.join("php.exe");
        if let Some(phar) = self.composer() {
            let bat = format!("@\"{}\" \"{}\" %*\r\n", exe.display(), phar.display()).replace('%', "%%");
            write_atomic(&shell.join("composer.bat"), bat.replace("%%*", "%*"))?;
        }
        let mut front = vec![shell.clone(), dir];
        front.extend(std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()));
        Ok(PhpEnv {
            exe,
            path: std::env::join_paths(front)?,
            vars: vec![("PHPRC", shell), ("PHP_INI_SCAN_DIR", custom)],
        })
    }

    fn composer(&self) -> Option<PathBuf> {
        let version = catalog::installed(&self.root, "composer").into_iter().next()?;
        Some(self.root.version_dir("composer", &version).join("composer.phar"))
    }

    /// Download Composer if there is none yet.
    pub(crate) fn install_composer(&self) -> Result<()> {
        if self.composer().is_none() {
            let package = catalog::packages()
                .into_iter()
                .find(|p| p.service == "composer")
                .context("Composer is not in the download list")?;
            catalog::install(&self.root, &package, &|_, _| {})?;
        }
        Ok(())
    }

    /// `php` in a project folder.
    pub(crate) fn php_in(&self, series: &str, dir: &Path) -> Result<Command> {
        let env = self.php_env(series)?;
        let mut cmd = command(env.exe);
        cmd.current_dir(dir).env("PATH", env.path).envs(env.vars);
        Ok(cmd)
    }

    pub(crate) fn composer_in(&self, series: &str, dir: &Path) -> Result<Command> {
        let phar = self.composer().context("install Composer first (Packages screen)")?;
        let mut cmd = self.php_in(series, dir)?;
        cmd.arg(phar).env("COMPOSER_HOME", self.root.data().join("composer"));
        Ok(cmd)
    }

    pub(crate) fn site(&self, name: &str) -> Result<SiteInfo> {
        let site = self.sites().into_iter().find(|s| s.name == name).context("no such site")?;
        if !site.laravel {
            bail!("{name} is not a Laravel project");
        }
        Ok(site)
    }

    pub fn site_url(&self, site: &SiteInfo) -> String {
        let s = self.settings();
        let (scheme, port, usual) = if site.https { ("https", s.https_port, 443) } else { ("http", s.nginx.port, 80) };
        let suffix = if port == usual { String::new() } else { format!(":{port}") };
        format!("{scheme}://{}.test{suffix}", site.name)
    }

    fn laravel_version(dir: &Path) -> String {
        let lock = json(&dir.join("composer.lock"));
        let locked = lock["packages"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|p| p["name"] == "laravel/framework")
            .and_then(|p| p["version"].as_str());
        let wanted = json(&dir.join("composer.json"))["require"]["laravel/framework"].as_str().map(str::to_string);
        locked.map(str::to_string).or(wanted).unwrap_or_default().trim_start_matches(['v', '^', '~']).to_string()
    }

    pub fn project(&self, name: &str) -> Result<Project> {
        let site = self.site(name)?;
        let env = fs::read_to_string(site.dir.join(".env")).unwrap_or_default();
        if site.lang != Lang::Php {
            let installed = crate::registry::installed(site.lang, &site.dir);
            let framework = if site.lang == Lang::Rust { "laravel-rust" } else { "go.laravel.com" };
            let env = effective_env(site.lang, &env);
            return Ok(Project {
                lang: site.lang,
                version: installed.iter().find(|p| p.name == framework).map(|p| p.version.clone()).unwrap_or_default(),
                requires_php: String::new(),
                php: String::new(),
                database: driver(&env),
                app_url: envfile::get(&env, "APP_URL").unwrap_or_default(),
                packages: Vec::new(),
                production: is_production(site.lang, &env),
                name: site.name,
                dir: site.dir,
            });
        }
        let composer = json(&site.dir.join("composer.json"));
        let packages = NOTABLE
            .iter()
            .filter(|p| ["require", "require-dev"].iter().any(|k| !composer[k][format!("laravel/{p}")].is_null()))
            .map(|p| p.to_string())
            .collect();
        Ok(Project {
            lang: site.lang,
            version: Self::laravel_version(&site.dir),
            requires_php: composer["require"]["php"].as_str().unwrap_or_default().into(),
            php: site.php.clone().unwrap_or_default(),
            database: driver(&env),
            app_url: envfile::get(&env, "APP_URL").unwrap_or_default(),
            packages,
            production: envfile::get(&env, "APP_ENV").as_deref() == Some("production"),
            name: site.name,
            dir: site.dir,
        })
    }

    /// Which of Liberty's servers a Laravel connection name means.
    fn engine(&self, driver: &str, env: &str) -> Option<&'static str> {
        let s = self.settings();
        let installed = |id: &str| self.version(id).is_some();
        match driver {
            "pgsql" => Some("postgres"),
            "mariadb" => Some("mariadb"),
            "mysql" => {
                let port = envfile::get(env, "DB_PORT");
                let wants_mariadb = s.mariadb.enabled
                    && port == Some(s.port("mariadb").to_string())
                    && port != Some(s.port("mysql").to_string());
                Some(if wants_mariadb || (!installed("mysql") && installed("mariadb")) { "mariadb" } else { "mysql" })
            }
            _ => None,
        }
    }

    /// The engine, when .env points at a server Liberty runs.
    pub(crate) fn own_database(&self, env: &str) -> Option<&'static str> {
        let driver = driver(env);
        let engine = self.engine(&driver, env)?;
        let host = envfile::get(env, "DB_HOST").unwrap_or_default();
        let port = envfile::get(env, "DB_PORT").and_then(|p| p.parse().ok()).unwrap_or(default_port(&driver));
        let url = envfile::get(env, "DB_URL").unwrap_or_default();
        (local(&host) && url.is_empty() && port == self.settings().port(engine)).then_some(engine)
    }

    pub(crate) fn sqlite_file(dir: &Path, env: &str) -> PathBuf {
        match envfile::get(env, "DB_DATABASE").filter(|d| !d.is_empty()) {
            Some(path) => dir.join(path),
            None => dir.join("database").join("database.sqlite"),
        }
    }

    pub(crate) fn database_exists(&self, engine: &str, database: &str) -> Result<bool> {
        let mut cmd = if engine == "postgres" {
            let mut c = self.client(engine, "psql")?;
            c.args(["-d", "postgres", "-Atc", "SELECT datname FROM pg_database"]);
            c
        } else {
            let mut c = self.client(engine, if engine == "mysql" { "mysql" } else { "mariadb" })?;
            c.args(["-N", "-B", "-e", "SHOW DATABASES"]);
            c
        };
        Ok(run(&mut cmd)?.lines().any(|l| l.trim() == database))
    }

    pub(crate) fn create_database(&self, engine: &str, database: &str) -> Result<()> {
        safe_database(database)?;
        let mut cmd = if engine == "postgres" {
            let mut c = self.client(engine, "psql")?;
            c.args(["-d", "postgres", "-c", &format!("CREATE DATABASE \"{database}\"")]);
            c
        } else {
            let mut c = self.client(engine, if engine == "mysql" { "mysql" } else { "mariadb" })?;
            c.args(["-e", &format!("CREATE DATABASE IF NOT EXISTS `{database}`")]);
            c
        };
        run(&mut cmd)?;
        Ok(())
    }

    pub fn env_plan(&self, name: &str, switch: Option<&str>) -> Result<Vec<Change>> {
        let site = self.site(name)?;
        let env = fs::read_to_string(site.dir.join(".env")).context("this project has no .env file yet")?;
        if let Some(driver) = switch {
            if !["sqlite", "mysql", "mariadb", "pgsql"].contains(&driver) {
                bail!("unknown database {driver}");
            }
        }
        if site.lang != Lang::Php {
            return self.native_env_plan(&site, &env, switch);
        }
        let target = switch.map(str::to_string).unwrap_or_else(|| driver(&env));
        let database = match self.engine(&target, &env) {
            Some(engine) if self.version(engine).is_some() => {
                Some((self.settings().port(engine), self.password(engine)?))
            }
            Some(engine) if switch.is_some() => bail!("{engine} is not installed (Packages screen)"),
            _ => None,
        };
        let reverb = requires(&site.dir, "laravel/reverb").then(|| self.reverb(&site, &env)).transpose()?;
        Ok(plan(
            &env,
            &Provides {
                url: self.site_url(&site),
                host: format!("{}.test", site.name),
                laravel: catalog::version_key(&Self::laravel_version(&site.dir)).first().copied().unwrap_or(0),
                database,
                new_database: database_name(&site.name),
                mail: self.settings().mailpit.enabled && self.version("mailpit").is_some(),
                switch,
                reverb,
                redis: self.has_service("redis").then(|| self.settings().port("redis")),
                meilisearch: (self.has_service("meilisearch") && requires(&site.dir, "laravel/scout"))
                    .then(|| anyhow::Ok((self.local_url("meilisearch"), self.meilisearch_key()?)))
                    .transpose()?,
                s3: (self.has_service("rustfs") && uses_s3(&site.dir, &env))
                    .then(|| {
                        anyhow::Ok(S3 {
                            endpoint: self.local_url("rustfs"),
                            secret: self.s3_secret()?,
                            bucket: bucket_name(&site.name),
                        })
                    })
                    .transpose()?,
            },
        ))
    }

    pub(crate) fn reverb(&self, site: &SiteInfo, env: &str) -> Result<Reverb> {
        // The same values every time for this install, so the preview matches what is written.
        let derive = |label: &str| self.derived(&format!("{}{label}", site.name));
        // Each Reverb project gets its own port unless .env already names one.
        let others: Vec<String> = self
            .sites()
            .into_iter()
            .filter(|s| reverb_route(&s.dir).is_some() || requires(&s.dir, "laravel/reverb"))
            .map(|s| s.name)
            .collect();
        let position = others.iter().position(|n| *n == site.name).unwrap_or(0) as u16;
        let port = envfile::get(env, "REVERB_SERVER_PORT").and_then(|p| p.parse().ok()).unwrap_or(8080 + position);
        let s = self.settings();
        let public = if site.https { (s.https_port, "https") } else { (s.nginx.port, "http") };
        let id = u32::from_str_radix(&derive("id")?[..6], 16).unwrap_or(1000).to_string();
        Ok(Reverb { port, public, id, key: derive("key")?, secret: derive("secret")? })
    }

    /// Write the chosen keys. The previous file is copied to backups/env first.
    pub fn env_apply(&self, name: &str, switch: Option<&str>, keys: &[String]) -> Result<()> {
        let changes = self.env_plan(name, switch)?;
        let site = self.site(name)?;
        let file = site.dir.join(".env");
        let before = fs::read_to_string(&file)?;
        if is_production(site.lang, &before) {
            bail!("APP_ENV is production; Liberty does not change this file");
        }
        let after = changes
            .iter()
            .filter(|c| keys.contains(&c.key))
            .fold(before.clone(), |text, c| envfile::set(&text, &c.key, c.to.as_deref()));
        if after == before {
            return Ok(());
        }
        let folder = self.root.backups().join("env");
        let mut backup = folder.join(format!("{name}-{}.env", stamp()));
        for n in 2.. {
            if !backup.exists() {
                break;
            }
            backup = folder.join(format!("{name}-{}-{n}.env", stamp()));
        }
        write_atomic(&backup, &before)?;
        // Rust and Go need the driver of the new database built in; do that first, so a failure leaves .env as it was.
        if site.lang != Lang::Php && keys.iter().any(|k| k == "DATABASE_URL") {
            let url = envfile::get(&after, "DATABASE_URL").and_then(|u| crate::native::parse_url(&u));
            if let Some(url) = url {
                self.native_use_driver(&site, url.driver)?;
            }
        }
        write_atomic(&file, after)?;
        // The port Nginx passes to and the WebSocket route follow .env.
        if site.lang != Lang::Php || requires(&site.dir, "laravel/reverb") {
            self.refresh_sites()?;
        }
        Ok(())
    }

    /// Point a freshly created project at its own address.
    pub(crate) fn set_app_url(&self, name: &str) -> Result<()> {
        let site = self.site(name)?;
        let file = site.dir.join(".env");
        if let Ok(env) = fs::read_to_string(&file) {
            write_atomic(&file, envfile::set(&env, "APP_URL", Some(&self.site_url(&site))))?;
        }
        Ok(())
    }

    fn missing_extensions(&self, site: &SiteInfo, env: &str) -> Vec<String> {
        let Some(series) = site.php.as_deref() else { return Vec::new() };
        let Some(version) = self.version(&format!("php:{series}")) else { return Vec::new() };
        let mut needed: Vec<String> = ["curl", "fileinfo", "mbstring", "openssl"].map(String::from).to_vec();
        match driver(env).as_str() {
            "sqlite" => needed.extend(["pdo_sqlite".into(), "sqlite3".into()]),
            "pgsql" => needed.push("pdo_pgsql".into()),
            _ => needed.push("pdo_mysql".into()),
        }
        if let Some(require) = json(&site.dir.join("composer.json"))["require"].as_object() {
            needed.extend(require.keys().filter_map(|k| k.strip_prefix("ext-")).map(str::to_lowercase));
        }
        let enabled = self.settings().php.get(series).cloned().unwrap_or_default().extensions;
        let ext = self.root.version_dir("php", &version).join("ext");
        needed.sort();
        needed.dedup();
        // No DLL means it is built into PHP (or does not exist for Windows).
        needed.retain(|n| !enabled.contains(n) && ext.join(format!("php_{n}.dll")).exists());
        needed
    }

    fn better_php(&self, minimum: &str) -> Option<String> {
        self.php_versions()
            .iter()
            .map(|v| catalog::series("php", v))
            .find(|s| catalog::version_key(s) >= catalog::version_key(minimum))
    }

    /// The SQLite file a project's .env names, if it is a real file inside the project.
    pub fn project_sqlite(&self, name: &str) -> Result<PathBuf> {
        let site = self.site(name)?;
        let env = fs::read_to_string(site.dir.join(".env")).context("this project has no .env")?;
        let env = effective_env(site.lang, &env);
        let dir = site.dir;
        if is_production(site.lang, &env) {
            bail!("APP_ENV is production, so Liberty does not open its database");
        }
        if driver(&env) != "sqlite" || envfile::get(&env, "DB_URL").is_some_and(|u| !u.is_empty()) {
            bail!("this project does not use a SQLite file");
        }
        let file = Self::sqlite_file(&dir, &env)
            .canonicalize()
            .context("the SQLite file does not exist yet: run the migrations")?;
        // Compared after resolving, so "../" cannot lead out of the project.
        if !file.starts_with(dir.canonicalize()?) {
            bail!("the SQLite file is outside the project");
        }
        Ok(file)
    }

    /// Which database each Laravel project uses, for the database editor.
    pub fn project_databases(&self) -> Vec<ProjectDatabase> {
        let one = |site: SiteInfo| {
            let env = fs::read_to_string(site.dir.join(".env")).unwrap_or_default();
            let env = effective_env(site.lang, &env);
            let found: Result<(String, String, String)> = (|| {
                if env.is_empty() {
                    bail!("this project has no .env");
                }
                if is_production(site.lang, &env) {
                    bail!("APP_ENV is production, so Liberty does not open its database");
                }
                if driver(&env) == "sqlite" {
                    let file = self.project_sqlite(&site.name)?;
                    let file = file.file_name().unwrap_or_default().to_string_lossy().into_owned();
                    return Ok(("sqlite".into(), site.name.clone(), file));
                }
                let engine = self.own_database(&env).context("it uses a server that is not Liberty's")?;
                let database =
                    envfile::get(&env, "DB_DATABASE").filter(|d| !d.is_empty()).context("DB_DATABASE is empty")?;
                Ok((engine.to_string(), database.clone(), database))
            })();
            match found {
                Ok((engine, database, label)) => {
                    ProjectDatabase { project: site.name, engine, database, label, note: None }
                }
                Err(e) => ProjectDatabase {
                    project: site.name,
                    engine: String::new(),
                    database: String::new(),
                    label: String::new(),
                    note: Some(e.to_string()),
                },
            }
        };
        self.sites().into_iter().filter(|s| s.laravel).map(one).collect()
    }

    pub fn health(&self, name: &str) -> Result<Vec<Check>> {
        let site = self.site(name)?;
        if site.lang != Lang::Php {
            return self.native_health(&site);
        }
        let dir = &site.dir;
        let file = fs::read_to_string(dir.join(".env")).ok();
        let env = file.clone().unwrap_or_else(|| fs::read_to_string(dir.join(".env.example")).unwrap_or_default());
        let vendor = dir.join("vendor/autoload.php").exists();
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

        let composer = json(&dir.join("composer.json"));
        let series = site.php.clone().unwrap_or_default();
        match minimum_php(composer["require"]["php"].as_str().unwrap_or_default()) {
            _ if series.is_empty() => add("php", false, "PHP", "No PHP is installed (Packages screen).".into(), None),
            Some(min) if catalog::version_key(&series) < catalog::version_key(&min) => match self.better_php(&min) {
                Some(better) => add(
                    "php",
                    false,
                    "PHP version",
                    format!("Needs PHP {min} or newer; this site runs {series}."),
                    Some(&format!("Use PHP {better}")),
                ),
                None => add(
                    "php",
                    false,
                    "PHP version",
                    format!("Needs PHP {min} or newer. Install it on the Packages screen."),
                    None,
                ),
            },
            _ => add("php", true, "PHP version", format!("PHP {series}"), None),
        }

        let missing = self.missing_extensions(&site, &env);
        let detail =
            if missing.is_empty() { "All needed ones are on.".into() } else { format!("Off: {}", missing.join(", ")) };
        add("extensions", missing.is_empty(), "PHP extensions", detail, Some("Turn on"));

        if self.composer().is_none() {
            add("composer", false, "Composer", "Not installed yet.".into(), Some("Install"));
        }
        add(
            "install",
            vendor,
            "PHP packages",
            if vendor { "Installed." } else { "vendor/ is missing." }.into(),
            Some("composer install"),
        );
        add(
            "env",
            file.is_some(),
            ".env file",
            if file.is_some() { "Present." } else { "Missing." }.into(),
            dir.join(".env.example").exists().then_some("Create from example"),
        );

        if let Some(env) = &file {
            let production = envfile::get(env, "APP_ENV").as_deref() == Some("production");
            if production {
                add(
                    "production",
                    false,
                    "Production settings",
                    "APP_ENV is production, so Liberty will not change .env or the database.".into(),
                    None,
                );
            }
            let key = envfile::get(env, "APP_KEY").is_some_and(|k| !k.is_empty());
            add(
                "key",
                key,
                "Application key",
                if key { "Set." } else { "APP_KEY is empty." }.into(),
                (vendor && !production).then_some("Generate"),
            );

            if driver(env) == "sqlite" {
                let path = Self::sqlite_file(dir, env);
                let ok = path.exists();
                let detail =
                    if ok { format!("SQLite: {}", path.display()) } else { "The SQLite file does not exist.".into() };
                add("database", ok, "Database", detail, (!production && path.starts_with(dir)).then_some("Create"));
            } else if let Some(engine) = self.own_database(env) {
                let database = envfile::get(env, "DB_DATABASE").unwrap_or_default();
                if self.version(engine).is_none() {
                    add("database", false, "Database", format!("{engine} is not installed (Packages screen)."), None);
                } else if self.services.state(engine).0 != State::Running {
                    add("start_db", false, "Database", format!("{engine} is not running."), Some("Start"));
                } else {
                    match self.database_exists(engine, &database) {
                        Ok(true) => add("database", true, "Database", format!("{database} on {engine}"), None),
                        Ok(false) => add(
                            "database",
                            false,
                            "Database",
                            format!("{database} does not exist on {engine}."),
                            (!production).then_some("Create"),
                        ),
                        Err(e) => add("database", false, "Database", format!("Cannot ask {engine}: {e}"), None),
                    }
                }
            }

            if !production {
                let drift: Vec<String> =
                    self.env_plan(name, None)?.into_iter().filter(|c| c.selected).map(|c| c.key).collect();
                let detail = if drift.is_empty() {
                    "Matches Liberty.".into()
                } else {
                    format!("Different: {}", drift.join(", "))
                };
                add("sync", drift.is_empty(), ".env settings", detail, Some("Review"));
            }

            let running = |id: &str| self.services.state(id).0 == State::Running;
            if uses_redis(env) && local(&envfile::get(env, "REDIS_HOST").unwrap_or_default()) {
                let phpredis =
                    envfile::get(env, "REDIS_CLIENT").is_some_and(|c| c == "predis") || self.has_phpredis(&series);
                let detail = match (running("redis"), phpredis) {
                    (true, true) => "Running.".to_string(),
                    (false, _) => "This project uses Redis, and it is not running.".into(),
                    (true, false) => format!("PHP {series} has no Redis extension switched on."),
                };
                // Nothing to press when there is no extension build for this PHP.
                let fixable =
                    phpredis || self.extensions(&series).is_ok_and(|list| list.iter().any(|e| e.name == "redis"));
                add("redis", running("redis") && phpredis, "Redis", detail, fixable.then_some("Set up"));
            }
            if uses_meilisearch(env) && local_url(&envfile::get(env, "MEILISEARCH_HOST").unwrap_or_default()) {
                let up = running("meilisearch");
                add(
                    "meilisearch",
                    up,
                    "Meilisearch",
                    if up { "Running." } else { "This project searches with it, and it is not running." }.into(),
                    Some("Set up"),
                );
            }
            if uses_s3(dir, env) && envfile::get(env, "AWS_ENDPOINT") == Some(self.local_url("rustfs")) {
                if !running("rustfs") {
                    add("rustfs", false, "File storage", "RustFS is not running.".into(), Some("Set up"));
                } else if vendor {
                    match self.bucket(&site, env, false) {
                        Ok(true) => add("bucket", true, "File storage", "The bucket exists.".into(), None),
                        Ok(false) => add(
                            "bucket",
                            false,
                            "File storage",
                            "The bucket does not exist yet.".into(),
                            (!production).then_some("Create bucket"),
                        ),
                        Err(e) => add("bucket", false, "File storage", tail(&format!("{e:#}"), 3), None),
                    }
                }
            }

            let have = envfile::keys(env);
            let example = fs::read_to_string(dir.join(".env.example")).unwrap_or_default();
            let absent: Vec<String> = envfile::keys(&example).into_iter().filter(|k| !have.contains(k)).collect();
            if !absent.is_empty() {
                add("example", false, "Keys in .env.example", format!("Not in .env: {}", absent.join(", ")), None);
            }
        }

        if dir.join("storage/app/public").is_dir() && !dir.join("public/storage").exists() {
            add("link", false, "Storage link", "public/storage is missing.".into(), vendor.then_some("Link"));
        }
        if dir.join("bootstrap/cache/config.php").exists() {
            add(
                "config_clear",
                false,
                "Cached config",
                "Changes to .env have no effect while the config is cached.".into(),
                vendor.then_some("Clear"),
            );
        }
        if dir.join("package.json").exists() {
            let installed = dir.join("node_modules").is_dir();
            if self.node().is_none() {
                add("node", false, "Node", "Node is not on this PC.".into(), Some("Install"));
            } else if let Some(version) = self.missing_node(dir) {
                let detail =
                    format!("This project asks for Node {version}; the default is used. See the Packages screen.");
                add("node", false, "Node", detail, None);
            }
            let detail = if installed { "Installed." } else { "node_modules/ is missing." };
            add("npm", installed, "JavaScript packages", detail.into(), self.node().is_some().then_some("npm install"));
            if stale_hot(dir) {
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
        if !composer["require"]["laravel/horizon"].is_null() {
            add("horizon", false, "Horizon", "Horizon cannot run on Windows. Use queue:work here.".into(), None);
        }

        let web = ["nginx".to_string(), format!("php:{series}")];
        let up = web.iter().all(|id| self.services.state(id).0 == State::Running);
        add("web", up, "Web server", if up { "Running." } else { "Nginx or PHP is stopped." }.into(), Some("Start"));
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
            let trusted = certs::is_trusted(&self.root);
            add("trust", trusted, "Certificate", if trusted { "Trusted by Windows. If Firefox or Zen still warns, import certs\\liberty-ca.crt in its certificate settings; accepting the warning is not enough." } else { "The browser will warn until you trust it." }.into(), Some("Trust it"));
        }
        Ok(out)
    }

    /// Repairs by name; nothing else can be run through here.
    pub fn fix(&self, name: &str, id: &str) -> Result<()> {
        let site = self.site(name)?;
        if site.lang != Lang::Php {
            return self.native_fix(&site, id);
        }
        let dir = site.dir.clone();
        let env = fs::read_to_string(dir.join(".env")).unwrap_or_default();
        let series = site.php.clone().context("install PHP first")?;
        let not_production = || -> Result<()> {
            if envfile::get(&env, "APP_ENV").as_deref() == Some("production") {
                bail!("APP_ENV is production; Liberty does not do this here");
            }
            Ok(())
        };
        let artisan = |args: &[&str]| -> Result<()> {
            run(self.php_in(&series, &dir)?.arg("artisan").args(args).arg("--no-interaction"))?;
            Ok(())
        };
        match id {
            "php" => {
                let composer = json(&dir.join("composer.json"));
                let min = minimum_php(composer["require"]["php"].as_str().unwrap_or_default())
                    .context("no PHP requirement")?;
                let better = self.better_php(&min).context("no installed PHP is new enough")?;
                let mut options = self.settings().sites.get(name).cloned().unwrap_or_default();
                options.php = better;
                self.save_site(name, options)?;
            }
            "extensions" => {
                for extension in self.missing_extensions(&site, &env) {
                    self.set_extension(&series, &extension, true)?;
                }
            }
            "composer" => self.install_composer()?,
            "install" => {
                run(self.composer_in(&series, &dir)?.args(["install", "--no-interaction"]))?;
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
                artisan(&["key:generate"])?;
            }
            "start_db" => {
                let engine = self.own_database(&env).context("the database is not one of Liberty's")?;
                self.start(engine)?;
            }
            "database" => {
                not_production()?;
                if driver(&env) == "sqlite" {
                    let file = Self::sqlite_file(&dir, &env);
                    if !file.starts_with(&dir) {
                        bail!("the SQLite file is outside the project");
                    }
                    if !file.exists() {
                        write_atomic(&file, [])?;
                    }
                } else {
                    let engine = self.own_database(&env).context("the database is not one of Liberty's")?;
                    self.create_database(engine, &envfile::get(&env, "DB_DATABASE").unwrap_or_default())?;
                }
            }
            "migrate" => {
                let ran = self.db_action(name, "migrate")?;
                if !ran.ok {
                    bail!("{}", tail(&ran.output, 30));
                }
            }
            "node" => {
                let package = catalog::packages()
                    .into_iter()
                    .find(|p| p.service == "node")
                    .context("Node is not in the download list")?;
                catalog::install(&self.root, &package, &|_, _| {})?;
            }
            "npm" => self.npm(&site, &["install", "--no-audit", "--no-fund"])?,
            "assets" => self.npm(&site, &["run", "build"])?,
            "hot" => {
                if stale_hot(&dir) {
                    fs::remove_file(dir.join("public/hot"))?;
                }
            }
            "link" => artisan(&["storage:link"])?,
            "config_clear" => artisan(&["config:clear"])?,
            "redis" | "meilisearch" | "rustfs" => self.service_setup(id)?,
            "bucket" => {
                not_production()?;
                self.bucket(&site, &env, true)?;
            }
            "agents" => self.connect_agents(name, false, &crate::agents::cli_path()?)?,
            "web" => {
                self.start(&format!("php:{series}"))?;
                self.start("nginx")?;
            }
            _ => bail!("unknown repair"),
        }
        Ok(())
    }

    pub fn migration_status(&self, name: &str) -> Result<String> {
        let site = self.site(name)?;
        run(self.artisan_in(&site)?.args(["migrate:status", "--no-interaction"]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn provides(switch: Option<&'static str>) -> Provides<'static> {
        Provides {
            url: "https://shop.test".into(),
            host: "shop.test".into(),
            laravel: 13,
            database: Some((3306, String::new())),
            new_database: "shop".into(),
            mail: true,
            switch,
            reverb: None,
            redis: None,
            meilisearch: None,
            s3: None,
        }
    }

    fn apply(env: &str, changes: &[Change]) -> String {
        changes.iter().filter(|c| c.selected).fold(env.into(), |t, c| envfile::set(&t, &c.key, c.to.as_deref()))
    }

    #[test]
    fn switching_a_fresh_app_from_sqlite_to_mysql_and_back() {
        let fresh = "APP_KEY=base64:x\nAPP_URL=http://localhost\nDB_CONNECTION=sqlite\n# DB_HOST=127.0.0.1\n# DB_DATABASE=laravel\nMAIL_MAILER=log\n";
        let mysql = apply(fresh, &plan(fresh, &provides(Some("mysql"))));
        for (key, value) in [
            ("DB_CONNECTION", "mysql"),
            ("DB_HOST", "127.0.0.1"),
            ("DB_DATABASE", "shop"),
            ("DB_USERNAME", "root"),
            ("MAIL_PORT", "1025"),
            ("MAIL_USERNAME", "shop"),
            ("APP_KEY", "base64:x"),
        ] {
            assert_eq!(envfile::get(&mysql, key).unwrap(), value, "{key}");
        }
        assert!(plan(&mysql, &provides(None)).is_empty(), "{:?}", plan(&mysql, &provides(None)));
        let back = apply(&mysql, &plan(&mysql, &provides(Some("sqlite"))));
        assert_eq!(driver(&back), "sqlite");
        assert_eq!(envfile::get(&back, "DB_DATABASE"), None);
    }

    #[test]
    fn leaves_remote_services_and_own_accounts_alone() {
        let remote = "APP_URL=https://shop.test\nDB_CONNECTION=mysql\nDB_HOST=db.example.com\nDB_DATABASE=live\nDB_USERNAME=app\nDB_PASSWORD=secret\nMAIL_MAILER=smtp\nMAIL_HOST=smtp.example.com\nMAIL_PASSWORD=real\n";
        let changes = plan(remote, &provides(None));
        assert!(changes.iter().all(|c| !c.selected), "{changes:?}");
        assert!(!changes.iter().any(|c| c.key == "DB_PASSWORD" || c.key == "DB_USERNAME"));
        let own = "DB_CONNECTION=mysql\nDB_HOST=127.0.0.1\nDB_PORT=3307\nDB_DATABASE=x\nDB_USERNAME=app\nDB_PASSWORD=secret\n";
        let changes = plan(own, &Provides { mail: false, ..provides(None) });
        assert_eq!(changes.iter().map(|c| c.key.as_str()).collect::<Vec<_>>(), ["APP_URL", "DB_PORT"]);
    }

    #[test]
    fn extra_services_are_wired_without_moving_drivers_or_cloud_keys() {
        let all = |switch| Provides {
            mail: false,
            redis: Some(6380),
            meilisearch: Some(("http://127.0.0.1:7700".into(), "k".into())),
            s3: Some(S3 { endpoint: "http://127.0.0.1:9000".into(), secret: "s".into(), bucket: "shop".into() }),
            ..provides(switch)
        };
        let stock = "APP_URL=https://shop.test\nCACHE_STORE=database\nREDIS_HOST=127.0.0.1\nREDIS_PORT=6379\nAWS_ACCESS_KEY_ID=\n";
        let after = apply(stock, &plan(stock, &all(None)));
        assert_eq!(envfile::get(&after, "CACHE_STORE").unwrap(), "database", "drivers are the user's choice");
        assert_eq!(envfile::get(&after, "REDIS_PORT").unwrap(), "6380", "ready before a driver is moved");
        assert_eq!(envfile::get(&after, "AWS_BUCKET").unwrap(), "shop");
        assert_eq!(envfile::get(&after, "SCOUT_DRIVER").unwrap(), "meilisearch");
        let used =
            apply("CACHE_STORE=redis\nREDIS_PORT=6379\n", &plan("CACHE_STORE=redis\nREDIS_PORT=6379\n", &all(None)));
        assert_eq!(envfile::get(&used, "REDIS_PORT").unwrap(), "6380");

        let cloud = "AWS_ACCESS_KEY_ID=AKIA\nAWS_SECRET_ACCESS_KEY=real\nSCOUT_DRIVER=algolia\nREDIS_HOST=cache.example.com\nCACHE_STORE=redis\n";
        let changes = plan(cloud, &all(None));
        assert!(changes.iter().filter(|c| c.key != "APP_URL").all(|c| !c.selected), "{changes:?}");
        assert!(changes.iter().filter(|c| c.key.contains("SECRET") || c.key == "MEILISEARCH_KEY").all(|c| c.secret));
        let algolia = plan(
            "ALGOLIA_APP_ID=abc
",
            &all(None),
        );
        assert!(algolia
            .iter()
            .filter(|c| c.key.starts_with("SCOUT") || c.key.starts_with("MEILI"))
            .all(|c| !c.selected));
    }

    #[test]
    fn reads_php_requirements() {
        assert_eq!(minimum_php("^8.3").unwrap(), "8.3");
        assert_eq!(minimum_php("^8.4 || ^8.2").unwrap(), "8.2");
        assert_eq!(minimum_php(">=8 <9").unwrap(), "8.0");
        assert_eq!(minimum_php(""), None);
    }
}
