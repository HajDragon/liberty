//! The mail Mailpit caught, read through its API. Each project signs in with its own name.

use crate::{catalog, envfile, services::State, Stack};
use anyhow::{bail, Context, Result};
use serde::Serialize;
use serde_json::{json, Value};
use std::{fs, time::Duration};

#[derive(Serialize)]
pub struct MailStatus {
    pub installed: bool,
    pub running: bool,
    /// .env sends mail to Mailpit under this project's name.
    pub synced: bool,
}

fn agent() -> ureq::Agent {
    // Never through a proxy from the environment: this is a program on this PC.
    ureq::Agent::config_builder().proxy(None).timeout_global(Some(Duration::from_secs(10))).build().into()
}

impl Stack {
    fn mailpit(&self, path: &str) -> String {
        format!("http://127.0.0.1:{}/api/v1/{path}", self.settings().mailpit.port)
    }

    fn mail_get(&self, path: &str) -> Result<Value> {
        let mut response = agent().get(self.mailpit(path)).call().context("Mailpit is not answering")?;
        Ok(serde_json::from_str(&response.body_mut().read_to_string()?)?)
    }

    pub fn mail_status(&self, name: &str) -> Result<MailStatus> {
        let env = fs::read_to_string(self.site(name)?.dir.join(".env")).unwrap_or_default();
        let is = |key: &str, value: &str| envfile::get(&env, key).as_deref() == Some(value);
        Ok(MailStatus {
            installed: self.version("mailpit").is_some(),
            running: self.services.state("mailpit").0 == State::Running,
            synced: is("MAIL_MAILER", "smtp") && is("MAIL_PORT", "1025") && is("MAIL_USERNAME", name),
        })
    }

    /// Download Mailpit if needed, switch it on and start it.
    pub fn mail_setup(&self) -> Result<()> {
        if self.version("mailpit").is_none() {
            let package = catalog::packages().into_iter().find(|p| p.service == "mailpit").context("Mailpit is not in the download list")?;
            catalog::install(&self.root, &package, &|_, _| {})?;
        }
        self.update(|s| s.mailpit.enabled = true)?;
        self.start("mailpit")
    }

    /// Newest first. Without a project: everything.
    pub fn mail_list(&self, project: Option<&str>) -> Result<Value> {
        match project {
            Some(name) => {
                self.site(name)?;
                self.mail_get(&format!("search?query=tag:{name}&limit=100"))
            }
            None => self.mail_get("messages?limit=100"),
        }
    }

    pub fn mail_message(&self, id: &str) -> Result<Value> {
        check_id(id)?;
        self.mail_get(&format!("message/{id}"))
    }

    pub fn mail_delete(&self, ids: &[String]) -> Result<()> {
        // Mailpit reads an empty list as "everything".
        if ids.is_empty() {
            bail!("nothing to delete");
        }
        ids.iter().try_for_each(|id| check_id(id))?;
        agent()
            .delete(self.mailpit("messages"))
            .force_send_body()
            .content_type("application/json")
            .send(json!({ "IDs": ids }).to_string())
            .context("Mailpit is not answering")?;
        Ok(())
    }
}

/// It becomes part of a URL.
fn check_id(id: &str) -> Result<()> {
    if id.is_empty() || !id.chars().all(|c| c.is_ascii_alphanumeric()) {
        bail!("not a message id");
    }
    Ok(())
}
