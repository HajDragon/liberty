//! Day-to-day tools for a Laravel project: its log, database, Artisan and queue.

use crate::{
    envfile,
    laravel::driver,
    native::effective_env,
    processes::without_ansi,
    services::State,
    sites::Lang,
    sites::SiteInfo,
    util::{kill_pid, run, stamp, tail_file, write_atomic},
    Stack,
};
use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    fs,
    path::{Component, Path, PathBuf},
    process::Command,
    sync::atomic::{AtomicU32, Ordering},
    time::{Duration, Instant},
};

const LOG_WINDOW: u64 = 2_000_000;
const OUTPUT: &str = "output: ";
const KEEP_AUTOMATIC: usize = 5;

// ---------- Laravel's own log ----------

#[derive(Serialize, Debug, PartialEq)]
pub struct Entry {
    pub time: String,
    pub level: String,
    pub message: String,
    /// Exception class and `file:line`, when the entry carries one.
    pub class: String,
    pub at: String,
    pub detail: String,
}

#[derive(Serialize)]
pub struct Log {
    pub files: Vec<String>,
    pub file: String,
    /// Oldest first.
    pub entries: Vec<Entry>,
    /// Only the end of a big file was read.
    pub partial: bool,
}

/// The first line of an entry in Rust (`2026-01-31T10:00:00.5Z ERROR message`) or Go
/// (`time=2026-01-31T10:00:00Z level=ERROR msg="message" key=value`).
fn native_header(line: &str) -> Option<(&str, &str, &str)> {
    let dated = |t: &str| t.len() >= 19 && t.as_bytes()[..4].iter().all(u8::is_ascii_digit) && t.as_bytes()[10] == b'T';
    let level = |l: &str| ["TRACE", "DEBUG", "INFO", "WARN", "WARNING", "ERROR"].contains(&l);
    if let Some(rest) = line.strip_prefix("time=") {
        let (time, rest) = rest.split_once(" level=")?;
        let (name, rest) = rest.split_once(' ')?;
        return (dated(time) && level(name)).then(|| (time, name, rest.strip_prefix("msg=").unwrap_or(rest)));
    }
    let (time, rest) = line.split_once(' ')?;
    let (name, message) = rest.trim_start().split_once(' ')?;
    (dated(time) && level(name)).then(|| (time, name, message.trim()))
}

/// `[2026-01-31 10:00:00] local.ERROR: message`
fn header(line: &str) -> Option<(&str, &str, &str)> {
    if !line.starts_with('[') {
        return native_header(line).filter(|_| line.is_char_boundary(4));
    }
    let rest = line.strip_prefix('[')?;
    let (time, rest) = rest.split_once("] ")?;
    let date = time.as_bytes();
    if date.len() < 19 || !date[..4].iter().all(u8::is_ascii_digit) || date[4] != b'-' {
        return None;
    }
    let (channel, message) = rest.split_once(':')?;
    let (_, level) = channel.rsplit_once('.')?;
    (!level.is_empty() && level.bytes().all(|b| b.is_ascii_uppercase())).then(|| (time, level, message.trim()))
}

pub fn parse_log(text: &str) -> Vec<Entry> {
    let mut out: Vec<Entry> = Vec::new();
    for line in text.lines() {
        if let Some((time, level, message)) = header(line) {
            let mut entry = Entry {
                time: time.into(),
                level: match level.to_ascii_lowercase() {
                    l if l == "warn" => "warning".into(),
                    l => l,
                },
                message: message.into(),
                class: String::new(),
                at: String::new(),
                detail: String::new(),
            };
            if let Some((before, exception)) = message.split_once("\"exception\":\"[object] (") {
                entry.class = exception.split("(code:").next().unwrap_or_default().replace("\\\\", "\\");
                if let Some((_, at)) = exception.rsplit_once(" at ") {
                    entry.at = at.trim_end_matches([')', '"', '}']).replace("\\\\", "\\");
                }
                // The context before the exception (such as {"userId":1,) is left in the detail.
                let short = before.rsplit_once(" {").map_or(before, |(message, _)| message).trim();
                entry.detail = message.into();
                entry.message = short.into();
            }
            out.push(entry);
        } else if let Some(entry) = out.last_mut() {
            if entry.detail.len() < 20_000 {
                if !entry.detail.is_empty() {
                    entry.detail.push('\n');
                }
                entry.detail.push_str(line);
            }
        }
    }
    out
}

// ---------- migrations and snapshots ----------

#[derive(Serialize, Deserialize, Clone)]
pub struct Snapshot {
    pub id: String,
    pub time: u64,
    /// "sqlite", "mysql", "mariadb" or "postgres".
    pub engine: String,
    pub database: String,
    pub branch: String,
    pub label: String,
    pub automatic: bool,
    #[serde(default)]
    pub bytes: u64,
    /// Taken on another git branch than the one checked out now.
    #[serde(default)]
    pub other_branch: bool,
}

#[derive(Serialize)]
pub struct Task {
    pub id: &'static str,
    pub label: &'static str,
    pub command: &'static str,
}

/// A database Liberty may change: its own server, or a SQLite file in the project.
enum Target {
    Sqlite(PathBuf),
    Server(&'static str, String),
}

impl Target {
    fn engine(&self) -> &str {
        match self {
            Target::Sqlite(_) => "sqlite",
            Target::Server(engine, _) => engine,
        }
    }

    fn database(&self) -> String {
        match self {
            Target::Sqlite(file) => file.file_name().unwrap_or_default().to_string_lossy().into_owned(),
            Target::Server(_, database) => database.clone(),
        }
    }

    fn extension(&self) -> &'static str {
        match self {
            Target::Sqlite(_) => "sqlite",
            Target::Server(..) => "sql",
        }
    }
}

fn branch(dir: &Path) -> String {
    let mut git = dir.join(".git");
    // A worktree has a file that points at the real folder.
    if let Ok(pointer) = fs::read_to_string(&git) {
        if let Some(path) = pointer.trim().strip_prefix("gitdir:") {
            git = dir.join(path.trim());
        }
    }
    let head = fs::read_to_string(git.join("HEAD")).unwrap_or_default();
    head.trim().strip_prefix("ref: refs/heads/").unwrap_or_default().to_string()
}

fn production(env: &str) -> bool {
    envfile::get(env, "APP_ENV").as_deref() == Some("production")
}

// ---------- Artisan ----------

/// Split a typed line into arguments. Quotes group words; nothing is run through a shell.
pub fn split_args(line: &str) -> Result<Vec<String>> {
    let mut out = Vec::new();
    let mut word: Option<String> = None;
    let mut quote = None;
    for c in line.chars() {
        match quote {
            Some(q) if c == q => quote = None,
            Some(_) => word.get_or_insert_default().push(c),
            None if c == '"' || c == '\'' => {
                quote = Some(c);
                word.get_or_insert_default();
            }
            None if c.is_whitespace() => out.extend(word.take()),
            None => word.get_or_insert_default().push(c),
        }
    }
    if quote.is_some() {
        bail!("a quote is not closed");
    }
    out.extend(word);
    Ok(out)
}

/// Why this command cannot run from the window, if it cannot.
fn refusal(args: &[String]) -> Option<&'static str> {
    let has = |flag: &str| args.iter().any(|a| a == flag);
    match args.first().map(String::as_str)? {
        "tinker" | "db" => return Some("it needs a terminal (use the Terminal button on the Sites screen)"),
        "serve" => return Some("Liberty already serves this project"),
        "queue:work" if has("--once") || has("--stop-when-empty") => {}
        "queue:work" | "queue:listen" | "schedule:work" | "reverb:start" => {
            return Some("start it under Processes instead")
        }
        "dev" | "pail" | "horizon" | "octane:start" => return Some("it keeps running or does not work on Windows"),
        _ => {}
    }
    // --env would load another .env file, possibly one for a live server.
    args.iter().any(|a| a == "--env" || a.starts_with("--env=")).then_some("--env is not allowed here")
}

fn changes_database(args: &[String]) -> bool {
    let name = args.first().map(String::as_str).unwrap_or_default();
    let preview = matches!(name, "migrate" | "migrate:rollback") && args.iter().any(|a| a == "--pretend");
    (name == "db:wipe" || name == "db:seed" || name == "migrate" || name.starts_with("migrate:"))
        && name != "migrate:status"
        && !preview
}

#[derive(Serialize)]
pub struct Ran {
    pub ok: bool,
    pub output: String,
    /// Snapshot taken before the command, if it could change the database.
    pub snapshot: Option<String>,
}

// ---------- queue ----------

const QUEUE_SCRIPT: &str = r#"<?php
$dir = getcwd();
require $dir.'/vendor/autoload.php';
$app = require $dir.'/bootstrap/app.php';
$app->make(Illuminate\Contracts\Console\Kernel::class)->bootstrap();

$name = (string) config('queue.default');
$config = (array) config("queue.connections.$name");
$out = ['connection' => $name, 'driver' => $config['driver'] ?? '', 'waiting' => 0, 'pending' => [], 'failed_total' => 0, 'failed' => [], 'errors' => []];
$job = function ($payload) {
    return json_decode((string) $payload, true)['displayName'] ?? '?';
};
if ($out['driver'] === 'database') {
    try {
        $table = Illuminate\Support\Facades\DB::connection($config['connection'] ?? null)->table($config['table'] ?? 'jobs');
        $out['waiting'] = (clone $table)->count();
        foreach ($table->orderByDesc('id')->limit(100)->get() as $row) {
            $out['pending'][] = ['id' => (string) $row->id, 'queue' => $row->queue, 'name' => $job($row->payload),
                'attempts' => (int) $row->attempts, 'running' => $row->reserved_at !== null, 'available' => (int) $row->available_at];
        }
    } catch (Throwable $e) {
        $out['errors'][] = strtok($e->getMessage(), "\n");
    }
}
if ($out['driver'] === 'redis') {
    try {
        $out['waiting'] = Illuminate\Support\Facades\Queue::connection($name)->size();
    } catch (Throwable $e) {
        $out['errors'][] = strtok($e->getMessage(), "\n");
    }
}
try {
    $failed = collect($app->make('queue.failer')->all());
    $out['failed_total'] = $failed->count();
    foreach ($failed->take(100) as $row) {
        $row = (object) $row;
        $out['failed'][] = ['id' => (string) ($row->id ?? $row->uuid), 'queue' => $row->queue, 'name' => $job($row->payload),
            'error' => substr((string) strtok((string) $row->exception, "\n"), 0, 500), 'at' => (string) $row->failed_at];
    }
} catch (Throwable $e) {
    $out['errors'][] = strtok($e->getMessage(), "\n");
}
echo "\n<<<liberty\n".json_encode($out, JSON_INVALID_UTF8_SUBSTITUTE)."\nliberty>>>\n";
"#;

impl Stack {
    pub(crate) fn refuse_production(&self, site: &SiteInfo) -> Result<()> {
        if production(&Self::env_of(site)) {
            bail!("APP_ENV is production; Liberty does not change this project");
        }
        Ok(())
    }

    fn env_of(site: &SiteInfo) -> String {
        let env = fs::read_to_string(site.dir.join(".env")).unwrap_or_default();
        // Rust and Go treat an unset APP_ENV as production, so Liberty does too.
        if site.lang != Lang::Php && envfile::get(&env, "APP_ENV").is_none() {
            return effective_env(site.lang, &envfile::set(&env, "APP_ENV", Some("production")));
        }
        effective_env(site.lang, &env)
    }

    /// `file` comes from the list this function's caller was given, never from outside it.
    fn log_path(&self, site: &SiteInfo, file: &str) -> std::path::PathBuf {
        match file.strip_prefix(OUTPUT) {
            Some(kind) => self.root.logs().join(format!("app-{}-{kind}.log", site.name)),
            None => site.dir.join("storage").join("logs").join(file),
        }
    }

    pub fn laravel_log(&self, name: &str, file: Option<&str>) -> Result<Log> {
        let site = self.site(name)?;
        let folder = site.dir.join("storage").join("logs");
        let mut found: Vec<(std::time::SystemTime, String)> = fs::read_dir(&folder)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| {
                let name = e.file_name().to_string_lossy().into_owned();
                let meta = e.metadata().ok()?;
                (meta.is_file() && name.ends_with(".log"))
                    .then(|| (meta.modified().unwrap_or(std::time::UNIX_EPOCH), name))
            })
            .collect();
        found.sort_by(|a, b| b.cmp(a));
        let mut files: Vec<String> = found.into_iter().map(|(_, n)| n).collect();
        // Rust and Go log to the terminal by default, so what their processes printed is a log too.
        if site.lang != Lang::Php {
            let printed = crate::processes::KINDS.iter().map(|(kind, ..)| format!("{OUTPUT}{kind}"));
            files.extend(printed.filter(|f| self.log_path(&site, f).is_file()));
        }
        let file = match file.filter(|f| !f.is_empty()) {
            Some(wanted) => files.iter().find(|f| *f == wanted).context("no such log file")?.clone(),
            None => files.first().cloned().unwrap_or_default(),
        };
        if file.is_empty() {
            return Ok(Log { files, file, entries: Vec::new(), partial: false });
        }
        let path = self.log_path(&site, &file);
        let partial = fs::metadata(&path).is_ok_and(|m| m.len() > LOG_WINDOW);
        let mut entries = parse_log(&without_ansi(&tail_file(&path, LOG_WINDOW)));
        entries.drain(..entries.len().saturating_sub(500));
        Ok(Log { files, file, entries, partial })
    }

    /// Empty one log file.
    pub fn laravel_log_clear(&self, name: &str, file: &str) -> Result<()> {
        let log = self.laravel_log(name, Some(file))?;
        fs::File::create(self.log_path(&self.site(name)?, &log.file))?;
        Ok(())
    }

    // ---------- snapshots ----------

    fn target(&self, site: &SiteInfo) -> Result<Target> {
        let env = Self::env_of(site);
        if production(&env) {
            bail!("APP_ENV is production; Liberty does not change this database");
        }
        if site.dir.join("bootstrap/cache/config.php").exists() {
            bail!("the config is cached, so .env may not name the real database; clear it first (Overview)");
        }
        if driver(&env) == "sqlite" {
            if envfile::get(&env, "DB_URL").is_some_and(|u| !u.is_empty()) {
                bail!("DB_URL is set; Liberty cannot tell which database that is");
            }
            let file = Self::sqlite_file(&site.dir, &env);
            if !file.starts_with(&site.dir) || file.components().any(|c| c == Component::ParentDir) {
                bail!("the SQLite file is outside the project");
            }
            return Ok(Target::Sqlite(file));
        }
        let engine = self.own_database(&env).context("the database is not on one of Liberty's servers")?;
        let database = envfile::get(&env, "DB_DATABASE").unwrap_or_default();
        let system =
            ["", "mysql", "information_schema", "performance_schema", "sys", "postgres", "template0", "template1"];
        if system.contains(&database.to_ascii_lowercase().as_str()) {
            bail!("DB_DATABASE does not name a project database");
        }
        Ok(Target::Server(engine, database))
    }

    fn snapshot_folder(&self, name: &str) -> PathBuf {
        self.root.backups().join("snapshots").join(name)
    }

    /// Newest first.
    pub fn snapshots(&self, name: &str) -> Result<Vec<Snapshot>> {
        let current = branch(&self.site(name)?.dir);
        let folder = self.snapshot_folder(name);
        let mut list: Vec<Snapshot> = fs::read_dir(&folder)
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| e.path().extension().is_some_and(|x| x == "json"))
            .filter_map(|e| serde_json::from_str::<Snapshot>(&fs::read_to_string(e.path()).ok()?).ok())
            .filter_map(|mut s| {
                let extension = if s.engine == "sqlite" { "sqlite" } else { "sql" };
                s.bytes = fs::metadata(folder.join(format!("{}.{extension}", s.id))).ok()?.len();
                s.other_branch = !s.branch.is_empty() && !current.is_empty() && s.branch != current;
                Some(s)
            })
            .collect();
        list.sort_by(|a, b| (b.time, &b.id).cmp(&(a.time, &a.id)));
        Ok(list)
    }

    fn take_snapshot(&self, site: &SiteInfo, label: &str, automatic: bool) -> Result<Snapshot> {
        let target = self.target(site)?;
        let folder = self.snapshot_folder(&site.name);
        fs::create_dir_all(&folder)?;
        let time = stamp();
        let mut id = format!("{time}");
        for n in 2.. {
            if !folder.join(format!("{id}.json")).exists() {
                break;
            }
            id = format!("{time}-{n}");
        }
        let file = folder.join(format!("{id}.{}", target.extension()));
        match &target {
            Target::Sqlite(database) => {
                if !database.is_file() {
                    bail!("the SQLite file does not exist yet");
                }
                // VACUUM INTO gives a consistent copy even while the app is writing.
                let code = "$d = new PDO('sqlite:'.$argv[1]); $d->setAttribute(PDO::ATTR_ERRMODE, PDO::ERRMODE_EXCEPTION); $d->exec('VACUUM INTO '.$d->quote($argv[2]));";
                let php = site.php.clone().or_else(|| self.default_series());
                let series = php.context("a SQLite snapshot needs PHP (Packages screen)")?;
                run(self.php_in(&series, &site.dir)?.args(["-r", code, "--"]).arg(database).arg(&file))
                    .context("the snapshot failed")?;
            }
            Target::Server(engine, database) => self.dump(engine, database, &file)?,
        }
        let snapshot = Snapshot {
            id: id.clone(),
            time,
            engine: target.engine().into(),
            database: target.database(),
            branch: branch(&site.dir),
            label: label.trim().chars().take(80).collect(),
            automatic,
            bytes: fs::metadata(&file)?.len(),
            other_branch: false,
        };
        write_atomic(&folder.join(format!("{id}.json")), serde_json::to_vec_pretty(&snapshot)?)?;
        // Only the automatic ones are thrown away.
        for old in self.snapshots(&site.name)?.into_iter().filter(|s| s.automatic).skip(KEEP_AUTOMATIC) {
            self.snapshot_delete(&site.name, &old.id)?;
        }
        Ok(snapshot)
    }

    pub fn snapshot(&self, name: &str, label: &str) -> Result<Snapshot> {
        self.take_snapshot(&self.site(name)?, label, false)
    }

    fn find_snapshot(&self, name: &str, id: &str) -> Result<Snapshot> {
        self.snapshots(name)?.into_iter().find(|s| s.id == id).context("no such snapshot")
    }

    pub fn snapshot_delete(&self, name: &str, id: &str) -> Result<()> {
        let snapshot = self.find_snapshot(name, id)?;
        let folder = self.snapshot_folder(name);
        let extension = if snapshot.engine == "sqlite" { "sqlite" } else { "sql" };
        fs::remove_file(folder.join(format!("{}.{extension}", snapshot.id)))?;
        fs::remove_file(folder.join(format!("{}.json", snapshot.id)))?;
        Ok(())
    }

    /// Put the database back exactly as it was, after saving how it is now.
    pub fn snapshot_restore(&self, name: &str, id: &str) -> Result<()> {
        let site = self.site(name)?;
        let snapshot = self.find_snapshot(name, id)?;
        let target = self.target(&site)?;
        if snapshot.engine != target.engine() || snapshot.database != target.database() {
            bail!(
                "this snapshot is of {} on {}, but .env now uses {} on {}",
                snapshot.database,
                snapshot.engine,
                target.database(),
                target.engine()
            );
        }
        let file = self.snapshot_folder(name).join(format!("{}.{}", snapshot.id, target.extension()));
        // Workers must not write while the database is replaced.
        let running: Vec<&str> = ["queue", "schedule", "reverb"]
            .into_iter()
            .filter(|kind| self.services.state(&format!("app:{name}:{kind}")).0 == State::Running)
            .collect();
        for kind in &running {
            self.app_stop(name, kind)?;
        }
        // Saving the present state may prune the oldest snapshot, possibly this one, so work from a copy.
        let keep = file.with_extension("restoring");
        fs::copy(&file, &keep)?;
        let result = self.replace_database(&site, &target, &keep);
        if result.is_ok() {
            let _ = fs::remove_file(&keep);
        }
        for kind in running {
            let _ = self.app_start(name, kind);
        }
        result
    }

    fn replace_database(&self, site: &SiteInfo, target: &Target, file: &Path) -> Result<()> {
        match target {
            Target::Sqlite(database) => {
                if database.is_file() {
                    self.take_snapshot(site, "before restore", true)?;
                }
                // A leftover journal would be replayed onto the restored file.
                for suffix in ["-wal", "-shm", "-journal"] {
                    let mut extra = database.clone().into_os_string();
                    extra.push(suffix);
                    if Path::new(&extra).exists() {
                        fs::remove_file(&extra).context("the database is in use; try again")?;
                    }
                }
                write_atomic(database, fs::read(file)?).context("the database is in use; try again")?;
            }
            Target::Server(engine, database) => {
                if self.database_exists(engine, database)? {
                    self.take_snapshot(site, "before restore", true)?;
                    self.drop_database(engine, database)?;
                }
                self.create_database(engine, database)?;
                self.restore(engine, database, file)
                    .context("the restore failed; the snapshot named \"before restore\" has the previous state")?;
            }
        }
        Ok(())
    }

    fn drop_database(&self, engine: &str, database: &str) -> Result<()> {
        // Checked before dropping: create_database refuses other names, which would leave nothing behind.
        if database.len() > 63 || !database.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-') {
            bail!("Liberty only restores databases named with letters, digits, _ and -");
        }
        let mut cmd = if engine == "postgres" {
            let mut c = self.client(engine, "psql")?;
            c.args(["-d", "postgres", "-c", &format!("DROP DATABASE \"{database}\" WITH (FORCE)")]);
            c
        } else {
            let mut c = self.client(engine, if engine == "mysql" { "mysql" } else { "mariadb" })?;
            c.args(["-e", &format!("DROP DATABASE `{database}`")]);
            c
        };
        run(&mut cmd)?;
        Ok(())
    }

    // ---------- Artisan ----------

    /// Run a command, stopping it when asked or when it takes too long.
    pub(crate) fn watched(
        &self,
        cmd: &mut Command,
        limit: Duration,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<(bool, String)> {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let folder = self.root.run().join("scripts");
        fs::create_dir_all(&folder)?;
        let path = folder.join(format!("output-{}-{}.log", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
        let file = fs::File::create(&path)?;
        // A file, not a pipe: a chatty command can never block on us.
        let mut child = cmd.stdout(file.try_clone()?).stderr(file).spawn().context("could not start the command")?;
        let started = Instant::now();
        let mut stopped = "";
        let status = loop {
            if let Some(status) = child.try_wait()? {
                break status;
            }
            let reason = if cancelled() {
                "Stopped."
            } else if started.elapsed() > limit {
                "Stopped: it ran for too long."
            } else {
                ""
            };
            if !reason.is_empty() {
                stopped = reason;
                kill_pid(child.id());
                break child.wait()?;
            }
            std::thread::sleep(Duration::from_millis(50));
        };
        let mut output = without_ansi(&tail_file(&path, 200_000));
        let _ = fs::remove_file(&path);
        if !stopped.is_empty() {
            output.push_str(&format!("\n{stopped}"));
        }
        Ok((status.success() && stopped.is_empty(), output))
    }

    fn default_series(&self) -> Option<String> {
        self.php_list().into_iter().find(|p| p.default).map(|p| p.series)
    }

    pub(crate) fn artisan_in(&self, site: &SiteInfo) -> Result<Command> {
        if site.lang != Lang::Php {
            return self.app_command(site);
        }
        if !site.dir.join("vendor/autoload.php").exists() {
            bail!("install the PHP packages first (Overview)");
        }
        let mut cmd = self.php_in(site.php.as_deref().context("install PHP first")?, &site.dir)?;
        cmd.arg("artisan");
        Ok(cmd)
    }

    /// Every command the project offers, as Artisan describes them.
    pub fn artisan_commands(&self, name: &str) -> Result<Vec<Value>> {
        let site = self.site(name)?;
        if site.lang != Lang::Php {
            return self.native_commands(&site);
        }
        let output = run(self.artisan_in(&site)?.args(["list", "--format=json"]))?;
        let json = &output[output.find('{').context("Artisan did not answer with a list")?..];
        let mut parsed = serde_json::Deserializer::from_str(json).into_iter::<Value>();
        let list = parsed.next().context("Artisan did not answer with a list")??;
        Ok(list["commands"].as_array().cloned().unwrap_or_default())
    }

    fn artisan_checked(&self, site: &SiteInfo, args: &[String], cancelled: &dyn Fn() -> bool) -> Result<Ran> {
        if production(&Self::env_of(site)) {
            bail!("APP_ENV is production; Liberty does not run commands here");
        }
        if let Some(why) = refusal(args) {
            bail!("{} cannot run here: {why}", args[0]);
        }
        let mut snapshot = None;
        if changes_database(args) {
            if args.iter().any(|a| a == "--database" || a.starts_with("--database=")) {
                bail!("--database is not allowed here: Liberty can only protect the database in .env");
            }
            // A new SQLite project has nothing to save yet.
            if !matches!(self.target(site)?, Target::Sqlite(file) if !file.is_file()) {
                snapshot = Some(self.take_snapshot(site, &format!("before {}", args[0]), true)?.id);
            }
        }
        let mut cmd = self.artisan_in(site)?;
        cmd.args(args).arg("--no-interaction");
        if site.lang == Lang::Php {
            cmd.arg("--no-ansi");
        }
        let (ok, output) = self.watched(&mut cmd, Duration::from_secs(600), cancelled)?;
        Ok(Ran { ok, output, snapshot })
    }

    /// A typed command line, without "php artisan".
    pub fn artisan_run(&self, name: &str, line: &str, cancelled: &dyn Fn() -> bool) -> Result<Ran> {
        let site = self.site(name)?;
        let args = split_args(line)?;
        let wanted = args.first().context("type a command")?;
        // Exact names only: Artisan accepts abbreviations, which would slip past the checks.
        if !self.artisan_commands(name)?.iter().any(|c| c["name"] == wanted.as_str()) {
            bail!("{wanted} is not a command of this project (use the full name)");
        }
        self.artisan_checked(&site, &args, cancelled)
    }

    /// The buttons on the Database tab.
    pub fn db_action(&self, name: &str, action: &str) -> Result<Ran> {
        let args: &[&str] = match action {
            "migrate" => &["migrate"],
            "rollback" => &["migrate:rollback", "--step=1"],
            "fresh" => &["migrate:fresh", "--seed"],
            "seed" => &["db:seed"],
            "pretend" => &["migrate", "--pretend"],
            _ => bail!("unknown database action"),
        };
        let site = self.site(name)?;
        let args: Vec<String> = args.iter().map(|a| a.to_string()).collect();
        self.artisan_checked(&site, &args, &|| false)
    }

    // ---------- build, test, format ----------

    /// The developer tasks a project offers.
    pub fn tasks(&self, name: &str) -> Result<Vec<Task>> {
        let site = self.site(name)?;
        let task = |id, label, command: &'static str| Task { id, label, command };
        let mut list = match site.lang {
            Lang::Php => vec![task("test", "Test", "php artisan test"), task("format", "Format", "vendor/bin/pint")],
            Lang::Rust => vec![
                task("test", "Test", "cargo test"),
                task("build", "Build", "cargo build"),
                task("format", "Format", "cargo fmt"),
                task("lint", "Lint", "cargo clippy --all-targets"),
            ],
            Lang::Go => vec![
                task("test", "Test", "go test ./..."),
                task("build", "Build", "go build ./..."),
                task("format", "Format", "gofmt -w ."),
                task("lint", "Vet", "go vet ./..."),
            ],
        };
        if site.dir.join("package.json").is_file() {
            list.push(task("assets", "Build front end", "npm run build"));
        }
        Ok(list)
    }

    pub fn task_run(&self, name: &str, id: &str, cancelled: &dyn Fn() -> bool) -> Result<Ran> {
        let site = self.site(name)?;
        let task = self.tasks(name)?.into_iter().find(|t| t.id == id).context("no such task")?;
        self.refuse_production(&site)?;
        if id == "assets" {
            self.npm(&site, &["run", "build"])?;
            return Ok(Ran { ok: true, output: "Built.".into(), snapshot: None });
        }
        let words: Vec<&str> = task.command.split(' ').collect();
        let mut cmd = match site.lang {
            Lang::Php => {
                let mut cmd = self.artisan_in(&site)?;
                if id == "format" {
                    if !site.dir.join("vendor/bin/pint").is_file() {
                        bail!("add laravel/pint to the project first (Packages)");
                    }
                    cmd = self.php_in(site.php.as_deref().context("install PHP first")?, &site.dir)?;
                    cmd.arg("vendor/bin/pint");
                } else {
                    cmd.arg("test");
                }
                cmd
            }
            Lang::Go if words[0] == "gofmt" => {
                let go = self.go_exe().context("Go is not installed (Packages screen)")?;
                let mut cmd = crate::util::command(go.with_file_name("gofmt.exe"));
                cmd.current_dir(&site.dir).args(&words[1..]);
                cmd
            }
            lang => {
                let mut cmd = self.tool_in(lang, &site.dir)?;
                cmd.args(&words[1..]);
                cmd
            }
        };
        let (ok, output) = self.watched(&mut cmd, Duration::from_secs(1800), cancelled)?;
        Ok(Ran { ok, output, snapshot: None })
    }

    // ---------- queue ----------

    pub fn queue(&self, name: &str) -> Result<Value> {
        let site = self.site(name)?;
        if site.lang != Lang::Php {
            // These have no PHP to ask, so their own command tells.
            let output = run(self.app_command(&site)?.args(["queue:failed", "--no-interaction"]))?;
            return Ok(serde_json::json!({ "text": without_ansi(&output) }));
        }
        if !site.dir.join("vendor/autoload.php").exists() {
            bail!("install the PHP packages first (Overview)");
        }
        let script = self.root.run().join("scripts").join("queue.php");
        write_atomic(&script, QUEUE_SCRIPT)?;
        let series = site.php.as_deref().context("install PHP first")?;
        let output = run(self.php_in(series, &site.dir)?.arg(&script))?;
        let json = output
            .split_once("<<<liberty\n")
            .and_then(|(_, rest)| rest.split_once("\nliberty>>>"))
            .context("the project did not start; see the Logs tab")?
            .0;
        Ok(serde_json::from_str(json)?)
    }

    pub fn queue_action(&self, name: &str, action: &str, id: &str) -> Result<Ran> {
        let site = self.site(name)?;
        let one = || -> Result<String> {
            // It becomes an argument, so it must look like a job id.
            if id.is_empty() || id.starts_with('-') || !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
                bail!("not a job id");
            }
            Ok(id.to_string())
        };
        let args = match action {
            "retry" => vec!["queue:retry".to_string(), one()?],
            "forget" => vec!["queue:forget".to_string(), one()?],
            "retry_all" => vec!["queue:retry".to_string(), "all".into()],
            "flush" => vec!["queue:flush".to_string()],
            "clear" => vec!["queue:clear".to_string(), "--force".into()],
            "once" => vec!["queue:work".to_string(), "--once".into(), "--tries=1".into()],
            _ => bail!("unknown queue action"),
        };
        self.artisan_checked(&site, &args, &|| false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn log_entries_keep_their_stack_traces() {
        let text = "tail of an older entry\r\n[2026-12-01 10:00:00] local.INFO: Hello {\"a\":1} \r\n[2026-12-01 10:00:01] local.ERROR: Boom {\"userId\":1,\"exception\":\"[object] (App\\\\Oops(code: 0): Boom at C:\\\\site\\\\routes\\\\web.php:7)\r\n[stacktrace]\r\n#0 {main}\r\n\"} \r\n";
        let entries = parse_log(text);
        assert_eq!(entries.len(), 2);
        assert_eq!((entries[0].level.as_str(), entries[0].time.as_str()), ("info", "2026-12-01 10:00:00"));
        assert_eq!(entries[1].message, "Boom");
        assert_eq!(entries[1].class, "App\\Oops");
        assert_eq!(entries[1].at, "C:\\site\\routes\\web.php:7");
        assert!(entries[1].detail.contains("#0 {main}"));
    }

    #[test]
    fn rust_and_go_log_lines_are_entries() {
        let text = "2026-12-21T10:00:00.5Z  WARN app::jobs: slow job=1\n  more detail\ntime=2026-12-21T10:00:01Z level=ERROR msg=\"boom\" key=1\nplain output\n";
        let found = parse_log(text);
        assert_eq!(found.len(), 2);
        assert_eq!((found[0].level.as_str(), found[0].detail.as_str()), ("warning", "  more detail"));
        assert_eq!((found[1].level.as_str(), found[1].time.as_str()), ("error", "2026-12-21T10:00:01Z"));
    }

    #[test]
    fn typed_arguments_are_split_without_a_shell() {
        assert_eq!(
            split_args(r#"make:model  Post --path="a b" '' & del"#).unwrap(),
            ["make:model", "Post", "--path=a b", "", "&", "del"]
        );
        assert!(split_args("x \"open").is_err());
        assert!(split_args("   ").unwrap().is_empty());
    }

    #[test]
    fn long_running_commands_and_other_env_files_are_refused() {
        let args = |line| split_args(line).unwrap();
        for line in ["tinker", "serve", "queue:work", "schedule:work", "migrate --env=production"] {
            assert!(refusal(&args(line)).is_some(), "{line}");
        }
        for line in ["queue:work --once", "route:list", "about"] {
            assert!(refusal(&args(line)).is_none(), "{line}");
        }
        for line in ["migrate", "migrate:fresh --seed", "db:wipe", "db:seed", "migrate:reset --pretend"] {
            assert!(changes_database(&args(line)), "{line}");
        }
        for line in ["migrate:status", "migrate --pretend", "make:migration x"] {
            assert!(!changes_database(&args(line)), "{line}");
        }
    }
}
