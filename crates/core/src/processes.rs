//! A project's own long-running programs: Vite, the queue, the scheduler and Reverb.

use crate::{
    catalog, envfile,
    laravel::{requires, reverb_port},
    native::app_port,
    services::{Cmd, Launch, State},
    sites::{Lang, SiteInfo},
    util::{run, tail_file},
    Stack,
};
use anyhow::{bail, Context, Result};
use serde::Serialize;
use std::{
    fs,
    io::Write,
    net::{TcpStream, ToSocketAddrs},
    path::{Path, PathBuf},
    sync::OnceLock,
    time::Duration,
};

#[derive(Serialize)]
pub struct AppProcess {
    pub kind: &'static str,
    pub label: &'static str,
    pub command: String,
    pub state: State,
    pub message: String,
    /// Where the Vite dev server says it is listening.
    pub url: Option<String>,
}

pub(crate) const KINDS: [(&str, &str, &str); 6] = [
    // The command is the one typed in the site's options.
    ("dev", "Dev server", ""),
    ("server", "App server", "npm run dev:server"),
    ("vite", "Vite", "npm run dev"),
    ("queue", "Queue", "artisan queue:listen"),
    ("schedule", "Scheduler", "artisan schedule:work"),
    ("reverb", "Reverb", "artisan reverb:start"),
];

/// The kind becomes part of file names and a command line, so only the listed ones exist.
fn known(kind: &str) -> Result<()> {
    if !KINDS.iter().any(|(k, ..)| *k == kind) {
        bail!("unknown process");
    }
    Ok(())
}

fn id(name: &str, kind: &str) -> String {
    format!("app:{name}:{kind}")
}

fn script(dir: &Path, name: &str) -> Option<String> {
    let text = fs::read_to_string(dir.join("package.json")).ok()?;
    let json: serde_json::Value = serde_json::from_str(&text).ok()?;
    json["scripts"][name].as_str().map(str::to_string)
}

fn dev_script(dir: &Path) -> Option<String> {
    script(dir, "dev")
}

pub(crate) fn without_ansi(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' {
            // Skip "ESC [ ... letter".
            for c in chars.by_ref() {
                if c.is_ascii_alphabetic() {
                    break;
                }
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// A leftover public/hot makes pages load their assets from a dev server that is gone.
pub fn stale_hot(dir: &Path) -> bool {
    let Ok(url) = fs::read_to_string(dir.join("public/hot")) else { return false };
    // Ask the very address in the file: another server may use the same port elsewhere.
    let address = url.trim().split("://").last().unwrap_or_default().trim_end_matches('/');
    let reachable = address
        .to_socket_addrs()
        .is_ok_and(|mut found| found.any(|a| TcpStream::connect_timeout(&a, Duration::from_millis(300)).is_ok()));
    !reachable
}

/// The version `.nvmrc` or `.node-version` asks for, such as "22" or "22.3.1".
/// Names such as `lts/*` or `node` ask for none.
fn wanted_node(dir: &Path) -> Option<String> {
    [".nvmrc", ".node-version"].iter().find_map(|file| {
        let text = fs::read_to_string(dir.join(file)).ok()?;
        let line = text
            .trim_start_matches('\u{feff}')
            .lines()
            .map(str::trim)
            .find(|l| !l.is_empty() && !l.starts_with('#'))?;
        let version = line.trim_start_matches('v');
        let number = |part: &str| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit());
        version.split('.').all(number).then(|| version.to_string())
    })
}

fn path_node() -> Option<PathBuf> {
    std::env::split_paths(&std::env::var_os("PATH")?).map(|d| d.join("node.exe")).find(|p| p.is_file())
}

/// The Node on PATH and its version.
fn pc_node() -> Option<&'static (PathBuf, String)> {
    // shortcut: asked once, so a Node installed while Liberty runs is seen after a restart.
    static FOUND: OnceLock<Option<(PathBuf, String)>> = OnceLock::new();
    FOUND
        .get_or_init(|| {
            let exe = path_node()?;
            let version = run(crate::util::command(&exe).arg("-v")).ok()?;
            Some((exe, version.trim().trim_start_matches('v').to_string()))
        })
        .as_ref()
}

/// "22" is satisfied by 22.3.1, and "22.3" by no 22.30.
fn satisfies(version: &str, wanted: &str) -> bool {
    version.strip_prefix(wanted).is_some_and(|rest| rest.is_empty() || rest.starts_with('.'))
}

impl Stack {
    /// The Node for a project folder: the version it asks for if this PC has it, otherwise `node`.
    pub fn node_for(&self, dir: &Path) -> Option<PathBuf> {
        wanted_node(dir).and_then(|wanted| self.node_matching(&wanted)).or_else(|| self.node())
    }

    /// The version a project asks for and this PC does not have.
    pub(crate) fn missing_node(&self, dir: &Path) -> Option<String> {
        wanted_node(dir).filter(|wanted| self.node_matching(wanted).is_none())
    }

    /// Among Liberty's versions, those of nvm-windows, and the one on PATH.
    fn node_matching(&self, wanted: &str) -> Option<PathBuf> {
        let own = catalog::installed(&self.root, "node")
            .into_iter()
            .map(|v| (self.root.version_dir("node", &v).join("node.exe"), v));
        let mut nvm: Vec<(PathBuf, String)> = std::env::var_os("NVM_HOME")
            .and_then(|home| fs::read_dir(home).ok())
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| Some((e.path().join("node.exe"), e.file_name().to_str()?.strip_prefix('v')?.to_string())))
            .filter(|(exe, _)| exe.is_file())
            .collect();
        nvm.sort_by_key(|(_, v)| std::cmp::Reverse(catalog::version_key(v)));
        let found = own.chain(nvm).find(|(_, v)| satisfies(v, wanted)).map(|(exe, _)| exe);
        found.or_else(|| pc_node().filter(|(_, v)| satisfies(v, wanted)).map(|(exe, _)| exe.clone()))
    }

    /// node.exe: the newer of Liberty's and this PC's, so installing an old version for one
    /// project does not move every other project back to it.
    pub fn node(&self) -> Option<PathBuf> {
        let Some(own) = catalog::installed(&self.root, "node").into_iter().next() else { return path_node() };
        match pc_node() {
            Some((exe, pc)) if catalog::version_key(pc) > catalog::version_key(&own) => Some(exe.clone()),
            _ => Some(self.root.version_dir("node", &own).join("node.exe")),
        }
    }

    fn npm_cli(node: &Path) -> Result<PathBuf> {
        let cli = node.with_file_name("node_modules").join("npm/bin/npm-cli.js");
        if !cli.is_file() {
            bail!("npm was not found next to {}", node.display());
        }
        Ok(cli)
    }

    /// PATH and PHP settings for programs run by Node (some call `php artisan`).
    fn node_env(&self, site: &SiteInfo, node: Option<&Path>) -> Result<Vec<(String, String)>> {
        let mut path: Vec<PathBuf> = node.and_then(Path::parent).map(Path::to_path_buf).into_iter().collect();
        let mut env = Vec::new();
        match &site.php {
            Some(series) => {
                let php = self.php_env(series)?;
                path.extend(std::env::split_paths(&php.path));
                env.extend(php.vars.into_iter().map(|(k, v)| (k.to_string(), v.to_string_lossy().into_owned())));
            }
            None => path.extend(std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())),
        }
        env.push(("PATH".into(), std::env::join_paths(path)?.to_string_lossy().into_owned()));
        env.push(("NO_COLOR".into(), "1".into()));
        env.push(("FORCE_COLOR".into(), "0".into()));
        Ok(env)
    }

    /// `npm <args>` in the project folder.
    pub(crate) fn npm(&self, site: &SiteInfo, args: &[&str]) -> Result<()> {
        let node = self.node_for(&site.dir).context("Node is not installed (Packages screen)")?;
        let env = self.node_env(site, Some(&node))?;
        run(crate::util::command(&node).arg(Self::npm_cli(&node)?).args(args).current_dir(&site.dir).envs(env))?;
        Ok(())
    }

    fn offers(&self, site: &SiteInfo, env: &str, kind: &str) -> bool {
        if kind == "dev" {
            return !self.dev_command(&site.name).is_empty();
        }
        if !site.laravel {
            return false;
        }
        let native = site.lang != Lang::Php;
        match kind {
            "server" => native,
            "vite" if native => script(&site.dir, "dev:vite").is_some(),
            "vite" => dev_script(&site.dir).is_some(),
            "queue" => envfile::get(env, "QUEUE_CONNECTION").as_deref() != Some("sync"),
            "reverb" if native => envfile::get(env, "BROADCAST_CONNECTION").as_deref() == Some("reverb"),
            "reverb" => requires(&site.dir, "laravel/reverb"),
            _ => true,
        }
    }

    fn dev_command(&self, name: &str) -> String {
        self.settings().sites.get(name).map(|s| s.command.clone()).unwrap_or_default()
    }

    /// A Laravel project, or any site with a command of its own.
    fn runnable(&self, name: &str) -> Result<SiteInfo> {
        let site = self.sites().into_iter().find(|s| s.name == name).context("no such site")?;
        if !site.laravel && self.dev_command(name).is_empty() {
            bail!("{name} has nothing to run");
        }
        Ok(site)
    }

    pub fn app_processes(&self, name: &str) -> Result<Vec<AppProcess>> {
        let site = self.runnable(name)?;
        let env = fs::read_to_string(site.dir.join(".env")).unwrap_or_default();
        Ok(KINDS
            .iter()
            .filter(|(kind, ..)| self.offers(&site, &env, kind))
            .map(|&(kind, label, command)| {
                let (state, message, _) = self.services.state(&id(name, kind));
                let url = (kind == "vite" && state == State::Running)
                    .then(|| fs::read_to_string(site.dir.join("public/hot")).ok())
                    .flatten();
                let command = match (site.lang, kind) {
                    (_, "dev") => {
                        return AppProcess { kind, label, command: self.dev_command(name), state, message, url }
                    }
                    (Lang::Php, _) => command,
                    (_, "vite") => "npm run dev:vite",
                    (_, "queue") => "npm run dev:queue",
                    (_, "schedule") => "schedule:work",
                    (_, "reverb") => "reverb:start",
                    _ => command,
                };
                AppProcess { kind, label, command: command.to_string(), state, message, url }
            })
            .collect())
    }

    fn app_launch(&self, site: &SiteInfo, kind: &str) -> Result<Launch> {
        let env = fs::read_to_string(site.dir.join(".env")).unwrap_or_default();
        if !self.offers(site, &env, kind) {
            bail!("this project has no {kind} to run");
        }
        if kind == "dev" {
            return self.dev_launch(site);
        }
        if site.lang != Lang::Php {
            return self.native_launch(site, kind, &env);
        }
        let mut cleanup = None;
        let (port, cmd) = if kind == "vite" {
            let node = self.node_for(&site.dir).context("Node is not installed (Packages screen)")?;
            if !site.dir.join("node_modules").is_dir() {
                bail!("install the JavaScript packages first (npm install)");
            }
            let direct = site.dir.join("node_modules/vite/bin/vite.js");
            let args = if dev_script(&site.dir).as_deref() == Some("vite") && direct.is_file() {
                vec![direct.to_string_lossy().into_owned()]
            } else {
                vec![Self::npm_cli(&node)?.to_string_lossy().into_owned(), "run".into(), "dev".into()]
            };
            // Vite gets no certificate: it runs over http on this PC, exactly as `npm run dev` would.
            // Browsers allow that from an https page, while an https Vite is dropped silently (a blank
            // page) by any browser that does not trust Liberty's authority, such as Firefox or Zen.
            let vars = self.node_env(site, Some(&node))?;
            cleanup = Some(site.dir.join("public/hot"));
            let mut cmd = Cmd::new(node, &[]);
            cmd.args = args;
            cmd.env = vars;
            (0, cmd)
        } else {
            if envfile::get(&env, "APP_ENV").as_deref() == Some("production") {
                bail!("APP_ENV is production; Liberty does not run workers against it");
            }
            let series = site.php.as_deref().context("install PHP first")?;
            let php = self.php_env(series)?;
            let (port, args): (u16, Vec<String>) = match kind {
                "queue" => (0, vec!["queue:listen".into(), "--tries=1".into()]),
                "schedule" => (0, vec!["schedule:work".into()]),
                _ => {
                    let port = reverb_port(&env);
                    (port, vec!["reverb:start".into(), "--host=127.0.0.1".into(), format!("--port={port}")])
                }
            };
            let mut cmd = Cmd::new(php.exe, &["artisan"]);
            cmd.args.extend(args);
            cmd.args.push("--no-ansi".into());
            cmd.env = php.vars.into_iter().map(|(k, v)| (k.to_string(), v.to_string_lossy().into_owned())).collect();
            cmd.env.push(("PATH".into(), php.path.to_string_lossy().into_owned()));
            (port, cmd)
        };
        Ok(self.launch_of(site, kind, port, cmd, cleanup))
    }

    /// The command from the site's options, with Node and the site's PHP on PATH and `PORT` set.
    fn dev_launch(&self, site: &SiteInfo) -> Result<Launch> {
        let cfg = self.settings().sites.get(&site.name).cloned().unwrap_or_default();
        if crate::util::loopback_open(cfg.port) {
            bail!("port {} is already in use", cfg.port);
        }
        let vars = self.node_env(site, self.node_for(&site.dir).as_deref())?;
        let shell = std::env::var_os("ComSpec").map_or_else(|| PathBuf::from("cmd.exe"), PathBuf::from);
        let mut cmd = Cmd::new(shell, &["/d", "/c"]);
        // shortcut: split on spaces because quotes are refused; paths with spaces need a script file.
        cmd.args.extend(cfg.command.split_whitespace().map(str::to_string));
        cmd.env = vars;
        cmd.env.push(("PORT".into(), cfg.port.to_string()));
        let launch = self.launch_of(site, "dev", cfg.port, cmd, None);
        // These sites have no health check, so the output is where this can be said.
        if let Some(version) = self.missing_node(&site.dir) {
            let log = fs::OpenOptions::new().create(true).append(true).open(&launch.log);
            if let Ok(mut log) = log {
                let _ = writeln!(
                    log,
                    "Liberty: Node {version} is not installed (Packages screen); using the default Node."
                );
            }
        }
        Ok(launch)
    }

    fn launch_of(&self, site: &SiteInfo, kind: &str, port: u16, cmd: Cmd, cleanup: Option<PathBuf>) -> Launch {
        Launch {
            processes: vec![(port, cmd)],
            cwd: site.dir.clone(),
            log: self.root.logs().join(format!("app-{}-{kind}.log", site.name)),
            kill_with_app: true,
            detached: false,
            pid_file: None,
            stop: None,
            careful: false,
            cleanup,
        }
    }

    /// Rust and Go: the project's own `npm run dev:*` scripts, so code changes reload as with `laravel dev`.
    fn native_launch(&self, site: &SiteInfo, kind: &str, env: &str) -> Result<Launch> {
        let production = envfile::get(env, "APP_ENV").is_none_or(|e| e == "production");
        if production && kind != "vite" {
            bail!("APP_ENV is production; Liberty does not run this project's processes");
        }
        let name = match kind {
            "server" => "dev:server",
            "queue" => "dev:queue",
            "vite" => "dev:vite",
            _ => "",
        };
        let mut cmd = if !name.is_empty() && script(&site.dir, name).is_some() {
            if !site.dir.join("node_modules").is_dir() {
                bail!("install the JavaScript packages first (npm install)");
            }
            let node = self.node_for(&site.dir).context("Node is not installed (Packages screen)")?;
            Cmd::new(node.clone(), &[&Self::npm_cli(&node)?.to_string_lossy(), "run", name])
        } else {
            let tool = if site.lang == Lang::Rust { self.cargo_exe() } else { self.go_exe() };
            let start: &[&str] = if site.lang == Lang::Rust { &["run", "--quiet", "--"] } else { &["run", "."] };
            let mut cmd = Cmd::new(tool.context("the toolchain is not installed")?, start);
            cmd.args.push(
                match kind {
                    "server" => "serve",
                    "queue" => "queue:work",
                    "schedule" => "schedule:work",
                    "reverb" => "reverb:start",
                    _ => bail!("this project has no {kind} to run"),
                }
                .into(),
            );
            cmd
        };
        cmd.env = self.native_env(&site.dir)?;
        let port = if kind == "server" { app_port(env) } else { 0 };
        let cleanup = (kind == "vite").then(|| site.dir.join("public/hot"));
        Ok(self.launch_of(site, kind, port, cmd, cleanup))
    }

    pub fn app_start(&self, name: &str, kind: &str) -> Result<()> {
        known(kind)?;
        let site = self.runnable(name)?;
        let id = id(name, kind);
        if self.services.state(&id).0 == State::Running {
            return Ok(());
        }
        let launch = self.app_launch(&site, kind)?;
        self.services.start(&id, launch)
    }

    pub fn app_stop(&self, name: &str, kind: &str) -> Result<()> {
        known(kind)?;
        self.services.stop(&id(name, kind), false)
    }

    pub fn app_log(&self, name: &str, kind: &str) -> Result<String> {
        self.runnable(name)?;
        known(kind)?;
        let file = self.root.logs().join(format!("app-{name}-{kind}.log"));
        Ok(without_ansi(&tail_file(&file, 40_000)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_hot_file_is_stale_only_when_nothing_answers_there() {
        let dir = std::env::temp_dir().join(format!("liberty-hot-{}", std::process::id()));
        fs::create_dir_all(dir.join("public")).unwrap();
        assert!(!stale_hot(&dir), "no file");
        // [::1] is what a stock Vite writes.
        for host in ["127.0.0.1:0", "[::1]:0"] {
            let server = std::net::TcpListener::bind(host).unwrap();
            let url = format!("http://{}", server.local_addr().unwrap());
            fs::write(dir.join("public/hot"), &url).unwrap();
            assert!(!stale_hot(&dir), "{url}");
            drop(server);
            assert!(stale_hot(&dir), "{url}");
        }
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_project_can_ask_for_a_node_version() {
        let dir = std::env::temp_dir().join(format!("liberty-nvmrc-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        assert_eq!(wanted_node(&dir), None);
        fs::write(dir.join(".node-version"), "20.1.0\n").unwrap();
        assert_eq!(wanted_node(&dir).as_deref(), Some("20.1.0"));
        for (text, found) in [("v22\r\n", Some("22")), ("# ours\n22.3\n", Some("22.3")), ("lts/*", Some("20.1.0"))] {
            fs::write(dir.join(".nvmrc"), text).unwrap();
            assert_eq!(wanted_node(&dir).as_deref(), found, "{text}");
        }
        assert!(satisfies("22.3.1", "22") && satisfies("22.3.1", "22.3.1"));
        assert!(!satisfies("22.30.0", "22.3") && !satisfies("24.0.0", "2"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn only_the_listed_processes_exist() {
        assert!(known("vite").is_ok() && known("server").is_ok());
        assert!(known("../x").is_err() && known("serve").is_err());
    }

    #[test]
    fn colour_codes_are_removed_from_output() {
        assert_eq!(without_ansi("\u{1b}[32mready\u{1b}[39m in 3ms"), "ready in 3ms");
    }
}
