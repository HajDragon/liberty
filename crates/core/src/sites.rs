//! Which folders become <name>.test sites.

use crate::{settings::Settings, util::Root};
use serde::Serialize;
use std::{fs, path::PathBuf};

#[derive(Serialize, Clone, Debug)]
pub struct SiteInfo {
    pub name: String,
    pub dir: PathBuf,
    /// Folder served by the web server.
    pub root: PathBuf,
    /// PHP series in use, if PHP is installed.
    pub php: Option<String>,
    pub https: bool,
    /// Inside www/ (true) or added by hand (false).
    pub in_www: bool,
    pub laravel: bool,
}

/// One DNS label: lower-case letters, digits and inner dashes.
pub fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 63
        && !name.starts_with('-')
        && !name.ends_with('-')
        && name != "localhost"
        && name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

/// "My Shop_v2" -> "my-shop-v2".
pub fn suggest_name(folder: &str) -> String {
    let mut out = String::new();
    for c in folder.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if !out.is_empty() && !out.ends_with('-') {
            out.push('-');
        }
    }
    out.truncate(63);
    out.trim_matches('-').to_string()
}

/// `installed_php` is newest first.
pub fn list(root: &Root, settings: &Settings, installed_php: &[String]) -> Vec<SiteInfo> {
    let default = default_php(settings, installed_php);
    let mut folders: Vec<(String, PathBuf, bool)> = Vec::new();
    for entry in fs::read_dir(root.www()).into_iter().flatten().flatten() {
        if !entry.path().is_dir() {
            continue;
        }
        let name = suggest_name(&entry.file_name().to_string_lossy());
        folders.push((name, entry.path(), true));
    }
    for (name, site) in &settings.sites {
        if !site.path.is_empty() {
            folders.push((name.clone(), PathBuf::from(&site.path), false));
        }
    }
    folders.sort();
    folders.dedup_by(|a, b| a.0 == b.0);
    folders
        .into_iter()
        .filter(|(name, dir, _)| valid_name(name) && dir.is_dir())
        .map(|(name, dir, in_www)| {
            let cfg = settings.sites.get(&name).cloned().unwrap_or_default();
            let web_root = if !cfg.root.is_empty() {
                dir.join(&cfg.root)
            } else if dir.join("public/index.php").exists() || dir.join("public/index.html").exists() {
                dir.join("public")
            } else {
                dir.clone()
            };
            let php = installed_php
                .iter()
                .map(|v| crate::catalog::series("php", v))
                .find(|s| *s == cfg.php)
                .or_else(|| default.clone());
            SiteInfo {
                laravel: crate::laravel::is_project(&dir),
                name,
                dir,
                root: web_root,
                php,
                https: cfg.https,
                in_www,
            }
        })
        .collect()
}

pub fn default_php(settings: &Settings, installed_php: &[String]) -> Option<String> {
    let series: Vec<String> = installed_php
        .iter()
        .map(|v| crate::catalog::series("php", v))
        .collect();
    if series.contains(&settings.php_default) {
        Some(settings.php_default.clone())
    } else {
        series.first().cloned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        assert!(valid_name("shop-2"));
        for bad in ["", "-a", "a-", "A", "a.b", "a b", "localhost", "a_b"] {
            assert!(!valid_name(bad), "{bad}");
        }
        assert_eq!(suggest_name("My Shop_v2!"), "my-shop-v2");
        assert_eq!(suggest_name("___"), "");
    }
}
