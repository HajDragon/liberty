//! Which folders become <name>.test sites.

use crate::{settings::Settings, util::Root};
use serde::Serialize;
use std::{
    collections::HashSet,
    fs,
    path::{Component, Path, PathBuf},
};

/// What a Laravel project is written in.
#[derive(Serialize, Clone, Copy, Debug, Default, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Lang {
    #[default]
    Php,
    Rust,
    Go,
}

/// The Laravel flavour a folder holds, if any.
pub fn detect(dir: &Path) -> Option<Lang> {
    if dir.join("artisan").is_file() {
        return Some(Lang::Php);
    }
    let read = |file: &str| fs::read_to_string(dir.join(file)).unwrap_or_default();
    let cargo: toml::Table = read("Cargo.toml").parse().unwrap_or_default();
    if cargo.get("dependencies").and_then(|d| d.get("laravel-rust")).is_some() {
        return Some(Lang::Rust);
    }
    let go = read("go.mod").lines().any(|line| {
        let mut words = line.split_whitespace().skip_while(|w| *w == "require");
        words.next() == Some("go.laravel.com")
    });
    go.then_some(Lang::Go)
}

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
    /// Which Laravel; `Php` for every other site too.
    pub lang: Lang,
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

/// True if a web root stays inside the site folder: no `..`, drive or leading slash.
pub fn inside_folder(root: &str) -> bool {
    Path::new(root).components().all(|c| matches!(c, Component::Normal(_) | Component::CurDir))
}

/// Site names for the folders in www/, in the same order. Folders such as `My_Shop` and
/// `My-Shop` would get the same name, so every later one gets a number.
fn unique_names(folders: &[String]) -> Vec<String> {
    let base: Vec<String> = folders.iter().map(|f| suggest_name(f)).collect();
    let mut taken: HashSet<String> = base.iter().cloned().collect();
    let mut seen = HashSet::new();
    base.into_iter()
        .map(|name| {
            if name.is_empty() || seen.insert(name.clone()) {
                return name;
            }
            let mut n = 2;
            loop {
                let suffix = format!("-{n}");
                let stem = name[..name.len().min(63 - suffix.len())].trim_end_matches('-');
                let next = format!("{stem}{suffix}");
                if taken.insert(next.clone()) {
                    return next;
                }
                n += 1;
            }
        })
        .collect()
}

/// `installed_php` is newest first.
pub fn list(root: &Root, settings: &Settings, installed_php: &[String]) -> Vec<SiteInfo> {
    let default = default_php(settings, installed_php);
    let mut folders: Vec<(String, PathBuf, bool)> = Vec::new();
    let mut found: Vec<(String, PathBuf)> = fs::read_dir(root.www())
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| entry.path().is_dir())
        .map(|entry| (entry.file_name().to_string_lossy().into_owned(), entry.path()))
        .collect();
    found.sort();
    let (names, dirs): (Vec<String>, Vec<PathBuf>) = found.into_iter().unzip();
    for (name, dir) in unique_names(&names).into_iter().zip(dirs) {
        folders.push((name, dir, true));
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
            let web_root = if !cfg.root.is_empty() && inside_folder(&cfg.root) {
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
            let found = detect(&dir);
            let lang = found.unwrap_or_default();
            SiteInfo {
                laravel: found.is_some(),
                lang,
                name,
                dir,
                root: web_root,
                // Rust and Go apps serve themselves.
                php: php.filter(|_| lang == Lang::Php),
                https: cfg.https,
                in_www,
            }
        })
        .collect()
}

pub fn default_php(settings: &Settings, installed_php: &[String]) -> Option<String> {
    let series: Vec<String> = installed_php.iter().map(|v| crate::catalog::series("php", v)).collect();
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

    #[test]
    fn same_names_get_a_number() {
        let folders = ["My-Shop", "My_Shop", "my-shop-2", "my shop"].map(String::from);
        assert_eq!(unique_names(&folders), ["my-shop", "my-shop-3", "my-shop-2", "my-shop-4"]);
    }

    #[test]
    fn web_root_stays_inside() {
        for good in ["public", "web/public", "./public", "a..b"] {
            assert!(inside_folder(good), "{good}");
        }
        for bad in ["..", "public/../..", "/etc", r"\Windows", r"C:\Windows", "C:public"] {
            assert!(!inside_folder(bad), "{bad}");
        }
    }

    #[test]
    fn tells_the_three_laravels_apart() {
        let dir = std::env::temp_dir().join(format!("liberty-lang-{}", std::process::id()));
        let write = |file: &str, text: &str| {
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            fs::write(dir.join(file), text).unwrap();
            detect(&dir)
        };
        assert_eq!(write("artisan", ""), Some(Lang::Php));
        assert_eq!(write("Cargo.toml", "[dependencies]\nlaravel-rust = \"0.4\"\n"), Some(Lang::Rust));
        assert_eq!(write("Cargo.toml", "[dependencies]\nserde = \"1\"\n"), None);
        assert_eq!(write("go.mod", "module app\n\nrequire go.laravel.com v0.4.0\n"), Some(Lang::Go));
        assert_eq!(write("go.mod", "module app\n\nrequire (\n\tgo.laravel.com v0.4.0\n)\n"), Some(Lang::Go));
        assert_eq!(write("go.mod", "module go.laravel.com\n"), None);
        let _ = fs::remove_dir_all(&dir);
    }
}
