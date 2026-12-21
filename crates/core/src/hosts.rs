//! The Liberty block inside the Windows hosts file.

use crate::sites::valid_name;
use anyhow::{bail, Context, Result};
use std::{
    fs,
    path::{Path, PathBuf},
};

const BEGIN: &str = "# liberty begin";
const END: &str = "# liberty end";

pub fn system_path() -> PathBuf {
    let windows = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".into());
    PathBuf::from(windows).join("System32\\drivers\\etc\\hosts")
}

/// Only plain "name.test" hosts are ever written, whoever asks.
pub fn check_host(host: &str) -> Result<()> {
    match host.strip_suffix(".test") {
        Some(name) if name.split('.').all(valid_name) => Ok(()),
        _ => bail!("refusing to write '{host}' to the hosts file"),
    }
}

/// Hosts currently listed in our block.
pub fn current(content: &str) -> Vec<String> {
    let mut inside = false;
    let mut out = Vec::new();
    for line in content.lines() {
        match line.trim() {
            BEGIN => inside = true,
            END => inside = false,
            l if inside => out.extend(l.split_whitespace().nth(1).map(str::to_string)),
            _ => {}
        }
    }
    out
}

/// Replace our block, leaving every other line exactly as it was.
pub fn rewrite(content: &str, hosts: &[String]) -> Result<String> {
    for host in hosts {
        check_host(host)?;
    }
    let mut kept: Vec<&str> = Vec::new();
    let mut block: Vec<&str> = Vec::new();
    let mut inside = false;
    for line in content.lines() {
        if line.trim() == BEGIN {
            inside = true;
            block.clear();
        }
        if inside {
            block.push(line);
            if line.trim() == END {
                inside = false;
                block.clear();
            }
        } else {
            kept.push(line);
        }
    }
    // A begin marker with no end: keep those lines instead of deleting the rest of the file.
    if inside {
        kept.extend(block.iter().skip(1));
    }
    let mut out: Vec<String> = kept.iter().map(|l| l.to_string()).collect();
    if !hosts.is_empty() {
        out.push(BEGIN.into());
        out.extend(hosts.iter().map(|h| format!("127.0.0.1 {h}")));
        out.push(END.into());
    }
    let mut text = out.join("\r\n");
    text.push_str("\r\n");
    Ok(text)
}

/// Write the backup only once, so it keeps the file as it was before the first change.
fn keep_first(backup: &Path, content: &str) -> std::io::Result<()> {
    if backup.exists() {
        return Ok(());
    }
    fs::write(backup, content)
}

pub fn apply(path: &Path, hosts: &[String]) -> Result<()> {
    let content = fs::read_to_string(path).with_context(|| format!("read {}", path.display()))?;
    let new = rewrite(&content, hosts)?;
    let mut backup = path.as_os_str().to_owned();
    backup.push(".liberty.bak");
    keep_first(Path::new(&backup), &content).context("could not back up the hosts file")?;
    fs::write(path, new).with_context(|| format!("write {}", path.display()))
}

/// Do the system hosts entries differ from what the sites need?
pub fn out_of_date(path: &Path, hosts: &[String]) -> bool {
    let mut have = current(&fs::read_to_string(path).unwrap_or_default());
    let mut want = hosts.to_vec();
    have.sort();
    want.sort();
    have != want
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hosts(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn keeps_other_lines_and_replaces_block() {
        let original = "# mine\r\n10.0.0.1 nas\r\n";
        let one = rewrite(original, &hosts(&["a.test"])).unwrap();
        assert!(one.starts_with(original));
        let two = rewrite(&one, &hosts(&["b.test", "c.test"])).unwrap();
        assert_eq!(current(&two), hosts(&["b.test", "c.test"]));
        assert_eq!(rewrite(&two, &[]).unwrap(), original);
    }

    #[test]
    fn backup_keeps_the_original() {
        let file = std::env::temp_dir().join(format!("liberty-hosts-{}", std::process::id()));
        let _ = fs::remove_file(&file);
        keep_first(&file, "original").unwrap();
        keep_first(&file, "changed").unwrap();
        assert_eq!(fs::read_to_string(&file).unwrap(), "original");
        fs::remove_file(&file).unwrap();
    }

    #[test]
    fn unterminated_block_loses_nothing() {
        let broken = "# liberty begin\r\n10.0.0.1 nas\r\n";
        assert!(rewrite(broken, &[]).unwrap().contains("10.0.0.1 nas"));
    }

    #[test]
    fn rejects_anything_but_test_names() {
        for bad in ["google.com", "a.test evil.com", "a.test\r\n1.2.3.4 bank.com", ".test"] {
            assert!(rewrite("", &hosts(&[bad])).is_err(), "{bad}");
        }
    }
}
