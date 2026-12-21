//! dump() and dd() calls, recorded by a small file PHP loads before every script.

use crate::stack::Stack;
use crate::util::{slashes, tail_file, write_atomic, Root};
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

const BRIDGE: &str = include_str!("dump-bridge.php");
/// What the file holds while off. It stays: a running PHP may still be told to load it.
const OFF: &str = "<?php\n";
pub(crate) const LOG: &str = "dumps.jsonl";

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Dump {
    /// Seconds since 1970.
    pub at: f64,
    pub kind: String,
    pub file: String,
    pub line: u32,
    /// The request, or the command for a script.
    pub source: String,
    pub text: String,
}

#[derive(Serialize)]
pub struct Dumps {
    pub enabled: bool,
    /// Newest first.
    pub entries: Vec<Dump>,
}

pub(crate) fn bridge(root: &Root) -> PathBuf {
    // Laravel only names your file and line when dump() sits in a file with this ending, as Symfony's does.
    root.generated().join("dump/symfony/var-dumper/Resources/functions/dump.php")
}

/// Those called from a file inside `dir`, newest first, with `file` relative to it.
fn within(log: &str, dir: &Path) -> Vec<Dump> {
    let prefix = format!("{}/", slashes(dir).trim_end_matches('/'));
    let inside = |mut d: Dump| {
        let file = d.file.replace('\\', "/");
        // Windows paths do not care about case.
        let head = file.get(..prefix.len())?;
        head.eq_ignore_ascii_case(&prefix).then(|| {
            d.file = file[prefix.len()..].to_string();
            d
        })
    };
    let mut out: Vec<Dump> = log.lines().filter_map(|l| serde_json::from_str(l).ok()).filter_map(inside).collect();
    out.reverse();
    out.truncate(100);
    out
}

impl Stack {
    /// Rewritten from the settings and this folder's path at every start, so a moved or updated Liberty is right.
    pub(crate) fn write_bridge(&self) -> Result<()> {
        let file = bridge(&self.root);
        let log = slashes(&self.root.logs().join(LOG)).replace('\'', "\\'");
        let on = self.settings().dumps;
        // Never switched on: nothing has been told to load it.
        if !on && !file.exists() {
            return Ok(());
        }
        std::fs::create_dir_all(file.parent().context("generated folder")?)?;
        write_atomic(&file, if on { BRIDGE.replace("__LOG__", &log) } else { OFF.to_string() })
    }

    pub fn dumps(&self, name: &str) -> Result<Dumps> {
        let site = self.sites().into_iter().find(|s| s.name == name).context("no such site")?;
        let log = tail_file(&self.root.logs().join(LOG), 4 << 20);
        Ok(Dumps { enabled: self.settings().dumps, entries: within(&log, &site.dir) })
    }

    /// For every site at once. Running PHP servers restart so they load the file, or stop loading its contents.
    pub fn set_dumps(&self, on: bool) -> Result<()> {
        self.update(|s| s.dumps = on)?;
        self.write_bridge()?;
        for php in self.php_list() {
            self.apply(&format!("php:{}", php.series), |_| {})?;
        }
        Ok(())
    }

    pub fn dumps_clear(&self) -> Result<()> {
        write_atomic(&self.root.logs().join(LOG), "")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_only_this_projects_dumps_newest_first() {
        let line = |file: &str, text: &str| {
            serde_json::to_string(&Dump {
                at: 1.0,
                kind: "dump".into(),
                file: file.into(),
                line: 3,
                source: "GET /".into(),
                text: text.into(),
            })
            .unwrap()
        };
        let log = [
            line(r"C:\www\shop\app\A.php", "1"),
            line(r"C:\www\shop2\b.php", "2"),
            line(r"c:\WWW\shop\c.php", "3"),
            "half a li".to_string(),
        ]
        .join("\n");
        let got: Vec<_> = within(&log, Path::new(r"C:\www\shop")).into_iter().map(|d| (d.text, d.file)).collect();
        assert_eq!(got, [("3".into(), "c.php".into()), ("1".into(), "app/A.php".into())]);
    }
}
