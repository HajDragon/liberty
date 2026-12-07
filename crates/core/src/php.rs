//! PHP version manager and extension editor.

use crate::{
    catalog,
    settings::Php,
    util::{command, run, write_atomic},
    Stack,
};
use anyhow::{bail, Context, Result};
use serde::Serialize;
use std::{collections::BTreeMap, fs, io::Read, path::Path};

#[derive(Serialize)]
pub struct Extension {
    pub name: String,
    pub enabled: bool,
    /// Compiled into PHP: always on.
    pub builtin: bool,
}

#[derive(Serialize)]
pub struct PhpVersion {
    pub series: String,
    pub version: String,
    pub default: bool,
    pub sites: Vec<String>,
    pub workers: u16,
}

impl Stack {
    pub fn php_list(&self) -> Vec<PhpVersion> {
        let s = self.settings();
        let installed = self.php_versions();
        let default = crate::sites::default_php(&s, &installed);
        let sites = self.sites();
        installed
            .iter()
            .map(|v| {
                let series = catalog::series("php", v);
                PhpVersion {
                    default: default.as_deref() == Some(&series),
                    sites: sites
                        .iter()
                        .filter(|x| x.php.as_deref() == Some(&series))
                        .map(|x| x.name.clone())
                        .collect(),
                    workers: s.php.get(&series).map(|p| p.workers).unwrap_or(4),
                    version: self.version(&format!("php:{series}")).unwrap_or_else(|| v.clone()),
                    series,
                }
            })
            .collect()
    }

    pub fn php_set_default(&self, series: &str) -> Result<()> {
        let id = format!("php:{series}");
        self.version(&id).context("that PHP version is not installed")?;
        let series = series.to_string();
        self.update(|s| s.php_default = series)?;
        if self.settings().php_in_path {
            self.link_current_php()?;
        }
        self.refresh_sites()
    }

    /// A patch version may be removed once another covers its series.
    pub fn php_remove(&self, version: &str) -> Result<()> {
        let series = catalog::series("php", version);
        let siblings = catalog::installed(&self.root, "php")
            .iter()
            .filter(|v| catalog::series("php", v) == series)
            .count();
        if siblings <= 1 {
            if let Some(info) = self.php_list().into_iter().find(|p| p.series == series) {
                if info.default && self.php_list().len() > 1 {
                    bail!("PHP {series} is the default; pick another default first");
                }
                let explicit: Vec<String> = self
                    .settings()
                    .sites
                    .iter()
                    .filter(|(_, s)| s.php == series)
                    .map(|(n, _)| n.clone())
                    .collect();
                if !explicit.is_empty() {
                    bail!("PHP {series} is used by: {}", explicit.join(", "));
                }
            }
            self.stop(&format!("php:{series}"), false)?;
        } else {
            self.stop(&format!("php:{series}"), false)?;
        }
        catalog::uninstall(&self.root, "php", version)?;
        self.refresh_sites()
    }

    pub fn php_set_workers(&self, series: &str, workers: u16) -> Result<()> {
        let id = format!("php:{series}");
        let series = series.to_string();
        self.apply(&id, move |s| s.php.entry(series).or_default().workers = workers.clamp(1, 16))?;
        self.refresh_sites()
    }

    fn php_exe(&self, series: &str) -> Result<std::path::PathBuf> {
        self.tool(&format!("php:{series}"), "php.exe")
    }

    pub fn extensions(&self, series: &str) -> Result<Vec<Extension>> {
        let exe = self.php_exe(series)?;
        let enabled = self
            .settings()
            .php
            .get(series)
            .cloned()
            .unwrap_or_default()
            .extensions;
        let mut all: BTreeMap<String, Extension> = BTreeMap::new();
        // -n: no ini file, so only what is compiled in is listed.
        for line in run(command(&exe).args(["-n", "-m"]))?.lines() {
            let name = line.trim();
            if name.is_empty() || name.starts_with('[') {
                continue;
            }
            let name = name.to_ascii_lowercase();
            all.insert(name.clone(), Extension { name, enabled: true, builtin: true });
        }
        let ext = exe.parent().context("PHP folder")?.join("ext");
        for entry in fs::read_dir(ext)?.flatten() {
            let file = entry.file_name().to_string_lossy().into_owned();
            if let Some(name) = file.strip_prefix("php_").and_then(|f| f.strip_suffix(".dll")) {
                all.insert(
                    name.to_string(),
                    Extension {
                        enabled: enabled.contains(name),
                        name: name.to_string(),
                        builtin: false,
                    },
                );
            }
        }
        Ok(all.into_values().collect())
    }

    /// Turning one on starts PHP once to check it loads; a warning undoes the change.
    pub fn set_extension(&self, series: &str, name: &str, on: bool) -> Result<()> {
        if !self.extensions(series)?.iter().any(|e| e.name == name && !e.builtin) {
            bail!("{name} is not a switchable extension of PHP {series}");
        }
        let id = format!("php:{series}");
        let (series, name) = (series.to_string(), name.to_string());
        self.apply(&id, move |s| {
            let php = s.php.entry(series).or_insert_with(Php::default);
            if on {
                php.extensions.insert(name);
            } else {
                php.extensions.remove(&name);
            }
        })
    }

    /// Copy a user-supplied DLL into this version. It stays off until switched on.
    pub fn add_extension(&self, series: &str, file: &Path) -> Result<String> {
        let file_name = file.file_name().context("not a file")?.to_string_lossy().into_owned();
        let stem = file_name
            .strip_suffix(".dll")
            .context("choose a .dll file")?
            .trim_start_matches("php_");
        // Downloaded builds are often named php_xdebug-3.4.0-8.5-nts-vs17-x86_64.dll.
        let name = stem.split('-').next().unwrap_or(stem).to_ascii_lowercase();
        if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
            bail!("the file name is not an extension name");
        }
        if !is_x64_dll(file)? {
            bail!("this is not a 64-bit Windows DLL");
        }
        let target = self.php_exe(series)?.parent().context("PHP folder")?.join("ext").join(format!("php_{name}.dll"));
        if target.exists() {
            bail!("{name} is already present for PHP {series}");
        }
        fs::copy(file, target)?;
        Ok(name)
    }

    pub fn extension_info(&self, series: &str, name: &str) -> Result<String> {
        let ini = self.root.run().join(format!("info-{series}.ini"));
        let s = self.settings();
        let version = self.version(&format!("php:{series}")).context("not installed")?;
        write_atomic(&ini, crate::config::php_ini(&self.root, &s, series, &version))?;
        run(command(self.php_exe(series)?).arg("-c").arg(&ini).arg("--ri").arg(name))
            .context("PHP has no details for this extension (switch it on first)")
    }

    /// Every ini directive with its current value, for the "all settings" list.
    pub fn php_directives(&self, series: &str) -> Result<BTreeMap<String, String>> {
        let ini = self.root.run().join(format!("info-{series}.ini"));
        let s = self.settings();
        let version = self.version(&format!("php:{series}")).context("not installed")?;
        write_atomic(&ini, crate::config::php_ini(&self.root, &s, series, &version))?;
        let json = run(command(self.php_exe(series)?).arg("-c").arg(&ini).args([
            "-d",
            "display_errors=0",
            "-r",
            "$o=[]; foreach (ini_get_all(null,false) as $k=>$v) $o[$k]=(string)$v; echo json_encode($o);",
        ]))?;
        let start = json.find('{').context("PHP returned nothing")?;
        let end = json.rfind('}').context("PHP returned nothing")?;
        Ok(serde_json::from_str(&json[start..=end])?)
    }

    // ---------- terminal PHP ----------

    fn link_current_php(&self) -> Result<std::path::PathBuf> {
        let s = self.settings();
        let installed = self.php_versions();
        let series = crate::sites::default_php(&s, &installed).context("no PHP installed")?;
        let id = format!("php:{series}");
        let version = self.version(&id).context("not installed")?;
        let target = self.root.version_dir("php", &version);
        let link = self.root.bin().join("php").join("current");
        // remove_dir on a junction removes only the link.
        if fs::symlink_metadata(&link).is_ok() {
            fs::remove_dir(&link)?;
        }
        run(command("cmd").args(["/C", "mklink", "/J"]).arg(&link).arg(&target))?;
        let ini = target.join("php.ini");
        write_atomic(&ini, crate::config::php_ini(&self.root, &s, &series, &version))?;
        Ok(link)
    }

    /// Add or remove the default PHP on the user's PATH.
    pub fn php_in_terminal(&self, on: bool) -> Result<()> {
        let link = if on {
            self.link_current_php()?
        } else {
            self.root.bin().join("php").join("current")
        };
        let dir = link.to_string_lossy().replace('\'', "''");
        let script = format!(
            "$p = @([Environment]::GetEnvironmentVariable('Path','User') -split ';' | Where-Object {{ $_ -and $_ -ne '{dir}' }}); \
             {} [Environment]::SetEnvironmentVariable('Path', ($p -join ';'), 'User')",
            if on { format!("$p = @('{dir}') + $p;") } else { String::new() }
        );
        run(command("powershell").args(["-NoProfile", "-NonInteractive", "-Command", &script]))?;
        self.update(|s| s.php_in_path = on)
    }
}

fn is_x64_dll(path: &Path) -> Result<bool> {
    let mut data = Vec::new();
    fs::File::open(path)?.take(4096).read_to_end(&mut data)?;
    if data.len() < 0x40 || &data[..2] != b"MZ" {
        return Ok(false);
    }
    let pe = u32::from_le_bytes([data[0x3c], data[0x3d], data[0x3e], data[0x3f]]) as usize;
    Ok(data.get(pe..pe + 4) == Some(b"PE\0\0") && data.get(pe + 4..pe + 6) == Some(&0x8664u16.to_le_bytes()[..]))
}
