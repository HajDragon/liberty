//! What is worth a Windows notification: a program that failed, and mail Mailpit caught.

use crate::{services::State, util::command, util::run, Stack};
use serde_json::Value;
use std::collections::HashSet;

pub struct Notice {
    pub title: String,
    pub body: String,
}

/// What has been seen already, so each thing is told once.
#[derive(Default)]
pub struct Notices {
    failed: HashSet<String>,
    /// None until Mailpit has answered once: mail from before is not news.
    mail: Option<HashSet<String>>,
}

fn shorten(text: &str) -> String {
    text.trim().lines().next().unwrap_or_default().chars().take(120).collect()
}

impl Notices {
    fn failures(&mut self, failed: Vec<(String, String)>) -> Vec<Notice> {
        let new = failed
            .iter()
            .filter(|(id, _)| !self.failed.contains(id))
            .map(|(id, message)| {
                let what = match id.strip_prefix("app:").and_then(|rest| rest.split_once(':')) {
                    Some((site, kind)) => format!("{site}: {kind}"),
                    None => id.replace(':', " "),
                };
                Notice { title: format!("{what} failed"), body: shorten(message) }
            })
            .collect();
        self.failed = failed.into_iter().map(|(id, _)| id).collect();
        new
    }

    /// `list` is Mailpit's newest messages.
    fn mail(&mut self, list: &Value) -> Vec<Notice> {
        let messages: Vec<&Value> = list["messages"].as_array().into_iter().flatten().collect();
        let ids: HashSet<String> = messages.iter().filter_map(|m| m["ID"].as_str().map(String::from)).collect();
        let Some(seen) = self.mail.replace(ids) else { return Vec::new() };
        let new: Vec<&&Value> =
            messages.iter().filter(|m| m["ID"].as_str().is_some_and(|id| !seen.contains(id))).collect();
        if new.len() > 3 {
            return vec![Notice { title: format!("{} new messages", new.len()), body: "Caught by Mailpit.".into() }];
        }
        let text = |v: &Value| shorten(v.as_str().unwrap_or_default());
        new.iter()
            .map(|m| Notice {
                title: format!("Mail: {}", text(&m["Subject"])),
                body: format!("From {}", text(&m["From"]["Address"])),
            })
            .collect()
    }
}

impl Stack {
    /// What happened since the last call. Nothing while notifications are off.
    pub fn notices(&self, seen: &mut Notices) -> Vec<Notice> {
        if !self.settings().notifications {
            *seen = Notices::default();
            return Vec::new();
        }
        let mut found = seen.failures(self.services.failed());
        if self.services.state("mailpit").0 == State::Running {
            if let Ok(list) = self.mail_list(None) {
                found.extend(seen.mail(&list));
            }
        }
        found
    }

    /// Windows drops notifications from a program it does not know, and Liberty has no installer
    /// to register it. `id` is the app's identifier.
    pub fn register_notifications(&self, id: &str) {
        let key = format!("HKCU\\Software\\Classes\\AppUserModelId\\{id}");
        // Without it there is no notification, which the test button shows.
        let _ = run(command("reg").args(["add", &key, "/v", "DisplayName", "/d", "Liberty", "/f"]));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn each_thing_is_told_once() {
        let mut seen = Notices::default();
        let failed = |ids: &[&str]| ids.iter().map(|id| (id.to_string(), "kept crashing.\nlog".into())).collect();
        let first = seen.failures(failed(&["app:shop:queue", "php:8.5"]));
        assert_eq!(first[0].title, "shop: queue failed");
        assert_eq!((first[1].title.as_str(), first[1].body.as_str()), ("php 8.5 failed", "kept crashing."));
        assert!(seen.failures(failed(&["php:8.5"])).is_empty());
        assert_eq!(seen.failures(failed(&["app:shop:queue"])).len(), 1, "it failed again");

        let mail = |ids: &[&str]| json!({ "messages": ids.iter().map(|i| json!({ "ID": i, "Subject": "Hi", "From": { "Address": "a@b.test" } })).collect::<Vec<_>>() });
        assert!(seen.mail(&mail(&["old"])).is_empty(), "mail from before");
        let new = seen.mail(&mail(&["a", "old"]));
        assert_eq!((new.len(), new[0].title.as_str(), new[0].body.as_str()), (1, "Mail: Hi", "From a@b.test"));
        assert_eq!(seen.mail(&mail(&["e", "d", "c", "b", "a", "old"]))[0].title, "4 new messages");
    }
}
