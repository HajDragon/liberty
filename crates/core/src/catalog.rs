//! Downloadable server software: a built-in verified list, and what is installed.

use crate::util::Root;
use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{Read, Write},
    path::Path,
};

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Package {
    pub service: String,
    pub version: String,
    pub url: String,
    pub sha256: String,
    pub size_mb: u32,
    #[serde(default)]
    pub note: String,
}

pub fn packages() -> Vec<Package> {
    serde_json::from_str(include_str!("catalog.json")).expect("catalog.json is built in")
}

/// "8.5.13" -> "8.5", "18.7-3" -> "18": the part whose data and settings stay compatible.
pub fn series(service: &str, version: &str) -> String {
    let parts: Vec<&str> = version.split(['.', '-']).collect();
    let keep = if service == "postgres" { 1 } else { 2 };
    parts[..keep.min(parts.len())].join(".")
}

/// Numeric ordering, so 8.10 is newer than 8.9.
pub fn version_key(version: &str) -> Vec<u64> {
    version
        .split(['.', '-'])
        .map(|p| p.parse().unwrap_or(0))
        .collect()
}

/// The program that proves a version folder is usable.
pub fn main_exe(service: &str) -> &'static str {
    match service {
        "nginx" => "nginx.exe",
        "php" => "php-cgi.exe",
        "mysql" => "bin/mysqld.exe",
        "mariadb" => "bin/mariadbd.exe",
        "postgres" => "bin/pg_ctl.exe",
        "mailpit" => "mailpit.exe",
        "redis" => "redis-server.exe",
        "meilisearch" => "meilisearch.exe",
        "rustfs" => "rustfs.exe",
        "composer" => "composer.phar",
        "node" => "node.exe",
        _ => "missing",
    }
}

/// Installed versions, newest first. Folders added by hand count too.
pub fn installed(root: &Root, service: &str) -> Vec<String> {
    let mut found: Vec<String> = fs::read_dir(root.bin().join(service))
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().join(main_exe(service)).exists())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| !n.starts_with('.') && n != "current")
        .collect();
    found.sort_by_key(|v| std::cmp::Reverse(version_key(v)));
    found
}

pub fn is_verified(root: &Root, service: &str, version: &str) -> bool {
    root.version_dir(service, version).join(".verified").exists()
}

fn hash_file(path: &Path) -> Result<String> {
    let mut file = fs::File::open(path)?;
    let mut hash = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hash.update(&buf[..n]);
    }
    Ok(hash.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

/// Fetch to downloads/ and check the hash. A cached good copy is reused.
pub fn fetch(
    root: &Root,
    url: &str,
    sha256: &str,
    progress: &dyn Fn(u64, u64),
) -> Result<std::path::PathBuf> {
    if !url.starts_with("https://") {
        bail!("refusing a download that is not HTTPS: {url}");
    }
    let name = url.rsplit('/').next().unwrap_or("download");
    fs::create_dir_all(root.downloads())?;
    let target = root.downloads().join(name);
    if target.exists() && hash_file(&target)? == sha256 {
        return Ok(target);
    }
    let part = root.downloads().join(format!("{name}.part"));
    let response = ureq::get(url)
        .call()
        .with_context(|| format!("download failed: {url}"))?;
    let total = response.body().content_length().unwrap_or(0);
    let mut reader = response.into_body().into_reader();
    let mut file = fs::File::create(&part)?;
    let mut buf = vec![0u8; 1 << 16];
    let (mut done, mut reported) = (0u64, 0u64);
    loop {
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        file.write_all(&buf[..n])?;
        done += n as u64;
        if done - reported > 1 << 20 {
            reported = done;
            progress(done, total);
        }
    }
    drop(file);
    let actual = hash_file(&part)?;
    if actual != sha256 {
        let _ = fs::remove_file(&part);
        bail!("the downloaded file does not match its checksum (got {actual}); nothing was installed");
    }
    fs::rename(&part, &target)?;
    Ok(target)
}

/// Parts of the vendor zips a dev stack never uses.
fn skipped(path: &str) -> bool {
    let p = path.to_ascii_lowercase();
    p.ends_with(".pdb")
        || [
            "pgadmin 4/",
            "stackbuilder/",
            "symbols/",
            "mysql-test/",
            "lib/debug/",
            "sql-bench/",
            "mariadb-test/",
        ]
        .iter()
        .any(|s| p.contains(s))
}

/// Unzip into `dest`, dropping a single top-level folder if the zip has one.
pub fn extract(zip_path: &Path, dest: &Path) -> Result<()> {
    let mut archive = zip::ZipArchive::new(fs::File::open(zip_path)?)?;
    let mut top: Option<String> = None;
    let mut single = true;
    for name in archive.file_names() {
        let name = name?;
        match name.split_once('/') {
            Some((first, _)) => match &top {
                Some(t) if t != first => single = false,
                _ => top = Some(first.to_string()),
            },
            None => single = false,
        }
    }
    let strip = if single { top } else { None };
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i)?;
        let name = entry.name()?.replace('\\', "/");
        let Some(path) = entry.enclosed_name() else {
            bail!("the archive contains an unsafe path: {name}");
        };
        let path = match &strip {
            Some(t) => path.strip_prefix(t).map(Path::to_path_buf).unwrap_or(path),
            None => path,
        };
        if path.as_os_str().is_empty() || skipped(&name) {
            continue;
        }
        let out = dest.join(path);
        if entry.is_dir() {
            fs::create_dir_all(&out)?;
        } else {
            if let Some(parent) = out.parent() {
                fs::create_dir_all(parent)?;
            }
            std::io::copy(&mut entry, &mut fs::File::create(&out)?)?;
        }
    }
    Ok(())
}

pub fn install(root: &Root, package: &Package, progress: &dyn Fn(u64, u64)) -> Result<()> {
    let target = root.version_dir(&package.service, &package.version);
    if target.join(main_exe(&package.service)).exists() {
        return Ok(());
    }
    let file = fetch(root, &package.url, &package.sha256, progress)?;
    let staging = root
        .bin()
        .join(&package.service)
        .join(format!(".new-{}", package.version));
    let _ = fs::remove_dir_all(&staging);
    fs::create_dir_all(&staging)?;
    // Composer and Meilisearch are a single file, not an archive.
    if file.extension().is_some_and(|e| e == "phar" || e == "exe") {
        fs::copy(&file, staging.join(main_exe(&package.service)))?;
    } else {
        extract(&file, &staging)?;
    }
    if !staging.join(main_exe(&package.service)).exists() {
        bail!("the archive does not contain {}", main_exe(&package.service));
    }
    fs::write(staging.join(".verified"), &package.sha256)?;
    let _ = fs::remove_dir_all(&target);
    fs::rename(&staging, &target)?;
    Ok(())
}

/// Delete an installed version's program files. Data folders are never touched.
pub fn uninstall(root: &Root, service: &str, version: &str) -> Result<()> {
    if !installed(root, service).iter().any(|v| v == version) {
        bail!("{service} {version} is not installed");
    }
    fs::remove_dir_all(root.version_dir(service, version))
        .context("could not remove it; stop the service first")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_is_https_with_full_hashes() {
        for p in packages() {
            assert!(p.url.starts_with("https://"), "{}", p.url);
            assert_eq!(p.sha256.len(), 64, "{} {}", p.service, p.version);
        }
    }

    #[test]
    fn series_and_ordering() {
        assert_eq!(series("php", "8.5.13"), "8.5");
        assert_eq!(series("postgres", "18.7-3"), "18");
        assert!(version_key("8.10.0") > version_key("8.9.9"));
    }

    #[test]
    fn extract_strips_top_folder_and_rejects_escapes() {
        let dir = std::env::temp_dir().join(format!("liberty-zip-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let make = |file: &str, entries: &[&str]| {
            let path = dir.join(file);
            let mut zip = zip::ZipWriter::new(fs::File::create(&path).unwrap());
            for e in entries {
                zip.start_file(*e, zip::write::SimpleFileOptions::default()).unwrap();
                zip.write_all(b"x").unwrap();
            }
            zip.finish().unwrap();
            path
        };
        extract(&make("ok.zip", &["top/a.exe", "top/sub/b"]), &dir.join("ok")).unwrap();
        assert!(dir.join("ok/a.exe").exists() && dir.join("ok/sub/b").exists());
        assert!(extract(&make("bad.zip", &["../escape.txt"]), &dir.join("bad")).is_err());
        assert!(!dir.join("escape.txt").exists());
        let _ = fs::remove_dir_all(&dir);
    }
}
