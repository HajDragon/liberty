//! A temporary public address for one site, through a Cloudflare quick tunnel.
//!
//! Nothing here is stored or allowed to connected agents: a share exists only because someone at
//! this PC asked for it, and ends with Liberty.

use crate::{
    native::{effective_env, is_production},
    services::{Cmd, Launch, State},
    util::{port_free, tail_file},
    Stack,
};
use anyhow::{bail, Context, Result};
use serde::Serialize;
use std::fs;

#[derive(Serialize)]
pub struct Share {
    pub name: String,
    pub url: Option<String>,
    pub state: State,
    pub message: String,
}

fn id(name: &str) -> String {
    format!("share:{name}")
}

/// The address cloudflared was given. Its own API's name shows up in error messages.
fn public_url(log: &str) -> Option<String> {
    log.rsplit("https://").find_map(|rest| {
        let host: String = rest.chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '.').collect();
        let ours = host.ends_with(".trycloudflare.com") && host != "api.trycloudflare.com";
        ours.then(|| format!("https://{host}"))
    })
}

impl Stack {
    pub fn shares(&self) -> Vec<Share> {
        let names: Vec<String> = self.shared().keys().cloned().collect();
        names
            .into_iter()
            .map(|name| {
                let (state, message, _) = self.services.state(&id(&name));
                let log = tail_file(&self.root.logs().join(format!("share-{name}.log")), 20_000);
                let url = (state == State::Running).then(|| public_url(&log)).flatten();
                Share { name, url, state, message }
            })
            .collect()
    }

    /// Open a port on this PC that serves this site alone, under whatever name a request uses.
    pub fn share_listen(&self, name: &str) -> Result<u16> {
        let site = self.sites().into_iter().find(|s| s.name == name).context("no such site")?;
        let s = self.settings();
        if s.nginx.takeover || s.sites.get(name).is_some_and(|c| c.takeover) {
            bail!("this site's Nginx config is yours, so Liberty cannot add to it");
        }
        let env = fs::read_to_string(site.dir.join(".env")).unwrap_or_default();
        if is_production(site.lang, &effective_env(site.lang, &env)) {
            bail!("APP_ENV is production; Liberty does not publish it");
        }
        if self.services.state("nginx").0 != State::Running {
            bail!("start Nginx first");
        }
        let port = {
            let mut shared = self.shared();
            if let Some(port) = shared.get(name) {
                return Ok(*port);
            }
            let port = (9400..9500)
                .find(|p| !shared.values().any(|used| used == p) && port_free(*p))
                .context("ports 9400 to 9499 are all taken")?;
            shared.insert(name.to_string(), port);
            port
        };
        if let Err(e) = self.apply("nginx", |_| {}) {
            self.shared().remove(name);
            return Err(e);
        }
        Ok(port)
    }

    pub fn share_start(&self, name: &str) -> Result<()> {
        if self.services.state(&id(name)).0 == State::Running {
            return Ok(());
        }
        self.install_listed("cloudflared")?;
        let exe = self.installed_exe("cloudflared").context("cloudflared is not installed")?;
        let port = self.share_listen(name)?;
        let log = self.root.logs().join(format!("share-{name}.log"));
        // The address of an earlier share is no longer good.
        let _ = fs::remove_file(&log);
        let url = format!("http://127.0.0.1:{port}");
        let launch = Launch {
            processes: vec![(0, Cmd::new(exe, &["tunnel", "--no-autoupdate", "--url", &url]))],
            cwd: self.root.0.clone(),
            log,
            kill_with_app: true,
            detached: false,
            pid_file: None,
            stop: None,
            careful: false,
            cleanup: None,
        };
        if let Err(e) = self.services.start(&id(name), launch) {
            let _ = self.share_stop(name);
            return Err(e);
        }
        Ok(())
    }

    pub fn share_stop(&self, name: &str) -> Result<()> {
        self.services.stop(&id(name), false)?;
        if self.shared().remove(name).is_some() {
            self.apply("nginx", |_| {})?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_public_address_is_read_from_the_output() {
        assert_eq!(public_url("failed: Post \"https://api.trycloudflare.com/tunnel\""), None);
        let log = "see https://developers.cloudflare.com\n|  https://red-fox-1.trycloudflare.com  |\n";
        assert_eq!(public_url(log).as_deref(), Some("https://red-fox-1.trycloudflare.com"));
    }
}
