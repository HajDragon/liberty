//! A project's own long-running programs: Vite, the queue, the scheduler and Reverb.

use crate::{
    catalog, certs, envfile,
    laravel::{requires, reverb_port},
    services::{Cmd, Launch, State},
    sites::SiteInfo,
    util::{run, tail_file},
    Stack,
};
use anyhow::{bail, Context, Result};
use serde::Serialize;
use std::{
    fs,
    net::{TcpStream, ToSocketAddrs},
    path::{Path, PathBuf},
    time::Duration,
};

#[derive(Serialize)]
pub struct AppProcess {
    pub kind: &'static str,
    pub label: &'static str,
    pub command: &'static str,
    pub state: State,
    pub message: String,
    /// Where the Vite dev server says it is listening.
    pub url: Option<String>,
}

const KINDS: [(&str, &str, &str); 4] = [
    ("vite", "Vite", "npm run dev"),
    ("queue", "Queue", "artisan queue:listen"),
    ("schedule", "Scheduler", "artisan schedule:work"),
    ("reverb", "Reverb", "artisan reverb:start"),
];

/// The kind becomes part of file names and a command line, so only the four exist.
fn known(kind: &str) -> Result<()> {
    if !KINDS.iter().any(|(k, ..)| *k == kind) {
        bail!("unknown process");
    }
    Ok(())
}

fn id(name: &str, kind: &str) -> String {
    format!("app:{name}:{kind}")
}

fn dev_script(dir: &Path) -> Option<String> {
    let text = fs::read_to_string(dir.join("package.json")).ok()?;
    let json: serde_json::Value = serde_json::from_str(&text).ok()?;
    json["scripts"]["dev"].as_str().map(str::to_string)
}

/// vite.config pins the dev server to this PC's loopback name, so the project expects it there, over plain http.
// shortcut: text match on server.host, misses a host set in an imported file; add a per-site setting if that comes up.
fn pins_loopback(config: &str) -> bool {
    let code: String = config.lines().filter(|l| !l.trim_start().starts_with("//")).collect::<Vec<_>>().join("
");
    let Some(server) = code.find("server:") else { return false };
    let mut depth = 0;
    let mut own = String::new();
    for c in code[server + "server:".len()..].chars() {
        match c {
            '{' => depth += 1,
            '}' if depth <= 1 => break,
            '}' => depth -= 1,
            // Only the block's own keys: hmr.host and the like mean something else.
            _ if depth == 1 && !c.is_whitespace() => own.push(c),
            _ => {}
        }
    }
    ["localhost", "127.0.0.1"].iter().any(|h| own.contains(&format!("host:'{h}'")) || own.contains(&format!("host:\"{h}\"")))
}

fn loopback_vite(dir: &Path) -> bool {
    ["ts", "js", "mts", "mjs"].iter().any(|ext| fs::read_to_string(dir.join(format!("vite.config.{ext}"))).is_ok_and(|c| pins_loopback(&c)))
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
    let reachable = address.to_socket_addrs().is_ok_and(|mut found| {
        found.any(|a| TcpStream::connect_timeout(&a, Duration::from_millis(300)).is_ok())
    });
    !reachable
}

impl Stack {
    /// node.exe: Liberty's own if installed, otherwise the one on this PC.
    pub fn node(&self) -> Option<PathBuf> {
        if let Some(version) = catalog::installed(&self.root, "node").into_iter().next() {
            return Some(self.root.version_dir("node", &version).join("node.exe"));
        }
        std::env::split_paths(&std::env::var_os("PATH")?).map(|d| d.join("node.exe")).find(|p| p.is_file())
    }

    fn npm_cli(node: &Path) -> Result<PathBuf> {
        let cli = node.with_file_name("node_modules").join("npm/bin/npm-cli.js");
        if !cli.is_file() {
            bail!("npm was not found next to {}", node.display());
        }
        Ok(cli)
    }

    /// PATH and PHP settings for programs run by Node (some call `php artisan`).
    fn node_env(&self, site: &SiteInfo, node: &Path) -> Result<Vec<(String, String)>> {
        let mut path: Vec<PathBuf> = node.parent().map(Path::to_path_buf).into_iter().collect();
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
        let node = self.node().context("Node is not installed (Packages screen)")?;
        let env = self.node_env(site, &node)?;
        run(crate::util::command(&node).arg(Self::npm_cli(&node)?).args(args).current_dir(&site.dir).envs(env))?;
        Ok(())
    }

    fn offers(&self, site: &SiteInfo, env: &str, kind: &str) -> bool {
        match kind {
            "vite" => dev_script(&site.dir).is_some(),
            "queue" => envfile::get(env, "QUEUE_CONNECTION").as_deref() != Some("sync"),
            "reverb" => requires(&site.dir, "laravel/reverb"),
            _ => true,
        }
    }

    pub fn app_processes(&self, name: &str) -> Result<Vec<AppProcess>> {
        let site = self.site(name)?;
        let env = fs::read_to_string(site.dir.join(".env")).unwrap_or_default();
        Ok(KINDS
            .iter()
            .filter(|(kind, ..)| self.offers(&site, &env, kind))
            .map(|&(kind, label, command)| {
                let (state, message, _) = self.services.state(&id(name, kind));
                let url = (kind == "vite" && state == State::Running)
                    .then(|| fs::read_to_string(site.dir.join("public/hot")).ok())
                    .flatten();
                AppProcess { kind, label, command, state, message, url }
            })
            .collect())
    }

    fn app_launch(&self, site: &SiteInfo, kind: &str) -> Result<Launch> {
        let env = fs::read_to_string(site.dir.join(".env")).unwrap_or_default();
        if !self.offers(site, &env, kind) {
            bail!("this project has no {kind} to run");
        }
        let mut cleanup = None;
        let (port, cmd) = if kind == "vite" {
            let node = self.node().context("Node is not installed (Packages screen)")?;
            if !site.dir.join("node_modules").is_dir() {
                bail!("install the JavaScript packages first (npm install)");
            }
            let direct = site.dir.join("node_modules/vite/bin/vite.js");
            let args = if dev_script(&site.dir).as_deref() == Some("vite") && direct.is_file() {
                vec![direct.to_string_lossy().into_owned()]
            } else {
                vec![Self::npm_cli(&node)?.to_string_lossy().into_owned(), "run".into(), "dev".into()]
            };
            let mut vars = self.node_env(site, &node)?;
            let host = format!("{}.test", site.name);
            // A project with its own loopback host gets Vite exactly as it is: its security headers
            // typically allow http://localhost and would block an https one.
            let own_host = loopback_vite(&site.dir);
            if site.https && !own_host {
                if (host.as_str(), 443).to_socket_addrs().is_err() {
                    bail!("{host} does not resolve yet: update the hosts file first");
                }
                // laravel-vite-plugin reads these, so vite.config.js stays untouched.
                let (crt, key) = certs::site_cert(&self.root, &site.name)?;
                vars.push(("VITE_DEV_SERVER_CERT".into(), crt.to_string_lossy().into_owned()));
                vars.push(("VITE_DEV_SERVER_KEY".into(), key.to_string_lossy().into_owned()));
            }
            // Without a port: the plugin uses this as the host name to listen on.
            if !own_host {
                vars.push(("APP_URL".into(), format!("{}://{host}", if site.https { "https" } else { "http" })));
            }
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
        Ok(Launch {
            processes: vec![(port, cmd)],
            cwd: site.dir.clone(),
            log: self.root.logs().join(format!("app-{}-{kind}.log", site.name)),
            kill_with_app: true,
            detached: false,
            pid_file: None,
            stop: None,
            careful: false,
            cleanup,
        })
    }

    pub fn app_start(&self, name: &str, kind: &str) -> Result<()> {
        known(kind)?;
        let site = self.site(name)?;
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
        self.site(name)?;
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
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", server.local_addr().unwrap());
        fs::write(dir.join("public/hot"), &url).unwrap();
        assert!(!stale_hot(&dir), "{url}");
        drop(server);
        assert!(stale_hot(&dir), "{url}");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_loopback_host_in_vite_config_is_noticed() {
        assert!(pins_loopback("export default defineConfig({ server: {
 host: 'localhost',
 watch: { ignored: [] } } })"));
        assert!(pins_loopback("server: { watch: {}, host: \"127.0.0.1\" }"));
        assert!(!pins_loopback("export default defineConfig({ plugins: [] })"));
        assert!(!pins_loopback("server: { hmr: { host: 'localhost' } }"));
        assert!(!pins_loopback("server: { host: 'shop.test' }, preview: { host: 'localhost' }"));
        assert!(!pins_loopback("server: {
 // host: 'localhost',
 }"));
    }

    #[test]
    fn only_the_four_processes_exist() {
        assert!(known("vite").is_ok());
        assert!(known("../x").is_err() && known("serve").is_err());
    }

    #[test]
    fn colour_codes_are_removed_from_output() {
        assert_eq!(without_ansi("\u{1b}[32mready\u{1b}[39m in 3ms"), "ready in 3ms");
    }
}
