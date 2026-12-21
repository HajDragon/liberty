//! Liberty updating itself from its latest GitHub release.
//!
//! shortcut: the checksum comes from the same release as the zip, so it catches a broken
//! download but not a taken-over GitHub account; sign releases if that matters.

use crate::{catalog, util::Root};
use anyhow::{bail, Context, Result};
use serde_json::Value;
use std::{fs, path::Path};

const LATEST: &str = "https://api.github.com/repos/HajDragon/liberty/releases/latest";
const PROGRAMS: [&str; 3] = ["liberty.exe", "liberty-cli.exe", "hosts-helper.exe"];
const TEXTS: [&str; 4] = ["LICENSE", "LICENSE-Libron.txt", "NOTICE.md", "THIRD-PARTY-NOTICES.txt"];

pub struct Release {
    pub version: String,
    zip: String,
    sha256: String,
}

pub fn newer(candidate: &str, current: &str) -> bool {
    catalog::version_key(candidate) > catalog::version_key(current)
}

fn get(url: &str) -> Result<String> {
    if !url.starts_with("https://") {
        bail!("refusing a download that is not HTTPS: {url}");
    }
    let mut response = ureq::get(url).header("User-Agent", "Liberty").call().context("could not reach GitHub")?;
    Ok(response.body_mut().read_to_string()?)
}

pub fn latest() -> Result<Release> {
    let release: Value = serde_json::from_str(&get(LATEST)?)?;
    let sums = get(asset(&release, "SHA256SUMS.txt")?)?;
    parse(&release, &sums)
}

fn asset<'a>(release: &'a Value, name: &str) -> Result<&'a str> {
    release["assets"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|a| a["name"] == name)
        .and_then(|a| a["browser_download_url"].as_str())
        .with_context(|| format!("the latest release has no {name}"))
}

fn parse(release: &Value, sums: &str) -> Result<Release> {
    let version = release["tag_name"].as_str().context("the latest release has no version")?.trim_start_matches('v');
    // The version becomes part of file names.
    if version.is_empty() || !version.chars().all(|c| c.is_ascii_digit() || c == '.') {
        bail!("the latest release has an unexpected version: {version}");
    }
    let name = format!("Liberty-{version}-windows-x64.zip");
    let sha256 = sums
        .lines()
        .filter_map(|line| line.split_once(char::is_whitespace))
        .find(|(_, file)| file.trim().trim_start_matches('*') == name)
        .map(|(sum, _)| sum.to_ascii_lowercase())
        .with_context(|| format!("SHA256SUMS.txt has no line for {name}"))?;
    Ok(Release { version: version.into(), zip: asset(release, &name)?.into(), sha256 })
}

/// Download, verify and swap the programs in `app`. The running ones keep running until restart.
pub fn install(root: &Root, release: &Release, app: &Path, progress: &dyn Fn(u64, u64)) -> Result<()> {
    let zip = catalog::fetch(root, &release.zip, &release.sha256, progress)?;
    let staged = root.downloads().join(format!("update-{}", release.version));
    let _ = fs::remove_dir_all(&staged);
    catalog::extract(&zip, &staged)?;
    swap(&staged, app, &release.version)?;
    let _ = fs::remove_dir_all(&staged);
    Ok(())
}

/// Windows lets a running program be moved but not overwritten, so the old ones move to backups.
fn swap(staged: &Path, app: &Path, version: &str) -> Result<()> {
    if let Some(missing) = PROGRAMS.iter().find(|f| !staged.join(f).is_file()) {
        bail!("the update has no {missing}; nothing was changed");
    }
    let backups = app.join("backups");
    let backup = (1..)
        .map(|n| {
            backups.join(format!("programs-before-{version}{}", if n == 1 { String::new() } else { format!("-{n}") }))
        })
        .find(|dir| !dir.exists())
        .context("no free backup folder")?;
    fs::create_dir_all(&backup)?;
    let mut done = Vec::new();
    let result = PROGRAMS.iter().try_for_each(|file| -> Result<()> {
        if app.join(file).exists() {
            fs::rename(app.join(file), backup.join(file))?;
        }
        done.push(file);
        fs::copy(staged.join(file), app.join(file))?;
        Ok(())
    });
    if let Err(e) = result {
        for file in done {
            let _ = fs::remove_file(app.join(file));
            let _ = fs::rename(backup.join(file), app.join(file));
        }
        return Err(e.context("the update could not be installed; the old programs are back"));
    }
    for file in TEXTS {
        let _ = fs::copy(staged.join(file), app.join(file));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn reads_a_release_and_its_checksum() {
        let release = json!({ "tag_name": "v0.10.0", "assets": [
            { "name": "Liberty-0.10.0-windows-x64.zip", "browser_download_url": "https://example/zip" },
        ]});
        let r = parse(&release, "ABC123  Liberty-0.10.0-windows-x64.zip\n").unwrap();
        assert_eq!(
            (r.version.as_str(), r.zip.as_str(), r.sha256.as_str()),
            ("0.10.0", "https://example/zip", "abc123")
        );
        assert!(parse(&release, "abc  other.zip\n").is_err());
        assert!(parse(&json!({ "tag_name": "v1/../2" }), "").is_err());
        assert!(newer("0.10.0", "0.9.3") && !newer("0.2.0", "0.2.0") && !newer("0.1.2", "0.2.0"));
    }

    #[test]
    fn swaps_programs_and_keeps_the_old_ones() {
        let base = std::env::temp_dir().join(format!("liberty-update-{}", std::process::id()));
        let (staged, app) = (base.join("staged"), base.join("app"));
        fs::create_dir_all(&staged).unwrap();
        fs::create_dir_all(&app).unwrap();
        fs::write(app.join("liberty.exe"), "old").unwrap();
        fs::write(staged.join("liberty.exe"), "new").unwrap();
        // An incomplete download changes nothing.
        assert!(swap(&staged, &app, "9.0.0").is_err());
        assert_eq!(fs::read_to_string(app.join("liberty.exe")).unwrap(), "old");
        for file in PROGRAMS {
            fs::write(staged.join(file), "new").unwrap();
        }
        swap(&staged, &app, "9.0.0").unwrap();
        assert_eq!(fs::read_to_string(app.join("liberty.exe")).unwrap(), "new");
        assert_eq!(fs::read_to_string(app.join("backups/programs-before-9.0.0/liberty.exe")).unwrap(), "old");
        let _ = fs::remove_dir_all(&base);
    }

    /// Reads the real latest release; run by hand.
    #[test]
    #[ignore]
    fn installs_the_published_release() {
        let base = std::env::temp_dir().join(format!("liberty-update-live-{}", std::process::id()));
        let release = latest().unwrap();
        install(&Root(base.clone()), &release, &base.join("app"), &|_, _| {}).unwrap();
        assert!(base.join("app/liberty.exe").is_file());
        println!("installed {}", release.version);
        let _ = fs::remove_dir_all(&base);
    }
}
