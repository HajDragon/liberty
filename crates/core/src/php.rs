//! PHP version manager and extension editor.

use crate::{
    catalog,
    settings::Php,
    util::{command, run, write_atomic},
    Stack,
};
use anyhow::{bail, Context, Result};
use serde::Serialize;
use std::{collections::BTreeMap, fs, io::Read, os::windows::process::CommandExt, path::Path};

#[derive(Serialize)]
pub struct Extension {
    pub name: String,
    pub enabled: bool,
    /// Compiled into PHP: always on.
    pub builtin: bool,
    /// Switched on by the user's own ini file, so the toggle has no say.
    pub custom: bool,
    /// Not on disk yet, but in the verified download list.
    pub download: bool,
}

const XDEBUG_VERSION: &str = "3.5.3";
/// PHP series, compiler and the SHA-256 published on xdebug.org/download.
const XDEBUG: [(&str, &str, &str); 6] = [
    ("8.0", "vs16", "a3ffd4d5b1f9ca0766b1f3ed321246808a51ce4ba49dc32ae195bfafc4d4d9a2"),
    ("8.1", "vs16", "15bb3abcd0755af8378550793bcf7603636add31dc4a04d24bfd2a1f764399b4"),
    ("8.2", "vs16", "b449eda7eeefc80c651fac334582c5f0877cd72cfe55fc1c5f0f98bf6a4edb94"),
    ("8.3", "vs16", "4c80487592484c36d21a7006a53738dfc07884fc6867720ddc5c11559371cdce"),
    ("8.4", "vs17", "a94d4fcfe4086a300b2decaf7c04e59f4981aa5e56992d48b55c5e49dfd9b9ee"),
    ("8.5", "vs17", "0a0d52bf276dad7e5f90ac30a5110b3119d291b20c118be0cb7f5752064f1811"),
];

const PHPREDIS_VERSION: &str = "6.3.0";
/// PHP series, compiler and SHA-256 recorded by Liberty; php.net publishes none.
const PHPREDIS: [(&str, &str, &str); 7] = [
    ("7.4", "vc15", "c74f1fb5500b493050839330b4cbfb84dafc07da99b898939ac4b690fe74de1a"),
    ("8.0", "vs16", "9d3143049d3c27e715ea92a023dfab92389df985aec224d6ed9d092b4ba5ea9a"),
    ("8.1", "vs16", "952ec845408e343f273eab109e62a9c7732178d93985120736da4a171d41b9b0"),
    ("8.2", "vs16", "b2b730b99b97352212b338c01f7dde577857e31c5f8e1d011ec2871e63f8f87c"),
    ("8.3", "vs16", "519fc1bdf54323d3ab08443c66f77e783d314c13b532e27cc8b390def7f81b60"),
    ("8.4", "vs17", "6db881ed172703962002d7e02dacc8ddb3f789904c648fee3e6ceec1319679cd"),
    ("8.5", "vs17", "481d6d1af45060ab41af6abe250faa270276fc47a493badc2e178024cdf6e255"),
];

/// Extension names switched on by `extension=` lines in an ini file.
fn ini_extensions(text: &str) -> Vec<String> {
    text.lines()
        .filter_map(|line| {
            let (key, value) = line.split(';').next()?.split_once('=')?;
            if !matches!(key.trim(), "extension" | "zend_extension") {
                return None;
            }
            let file = value.trim().trim_matches('"').rsplit(['/', '\\']).next()?;
            let name = file.trim_start_matches("php_").trim_end_matches(".dll");
            (!name.is_empty()).then(|| name.to_ascii_lowercase())
        })
        .collect()
}

/// The first folder of a PATH value that has its own php.exe.
fn first_php(path: &str) -> Option<&str> {
    path.split(';').map(str::trim).find(|dir| !dir.is_empty() && Path::new(dir).join("php.exe").is_file())
}

/// Put `dir` first on, or take it off, the Path value under this key of the current user.
/// Read and written unexpanded, so entries such as %USERPROFILE%\bin stay as they are.
fn path_script(key: &str, dir: &str, on: bool) -> String {
    let dir = dir.replace('\'', "''");
    format!(
        "$k = [Microsoft.Win32.Registry]::CurrentUser.CreateSubKey('{key}'); \
         $p = @($k.GetValue('Path', '', 'DoNotExpandEnvironmentNames') -split ';' | Where-Object {{ $_ -and $_ -ne '{dir}' }}); \
         {} $k.SetValue('Path', ($p -join ';'), 'ExpandString'); $k.Close()",
        if on { format!("$p = @('{dir}') + $p;") } else { String::new() }
    )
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
                    sites: sites.iter().filter(|x| x.php.as_deref() == Some(&series)).map(|x| x.name.clone()).collect(),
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
        self.sync_terminal_php()?;
        self.refresh_sites()
    }

    /// A patch version may be removed once another covers its series.
    pub fn php_remove(&self, version: &str) -> Result<()> {
        let series = catalog::series("php", version);
        let siblings =
            catalog::installed(&self.root, "php").iter().filter(|v| catalog::series("php", v) == series).count();
        if siblings <= 1 {
            if let Some(info) = self.php_list().into_iter().find(|p| p.series == series) {
                if info.default && self.php_list().len() > 1 {
                    bail!("PHP {series} is the default; pick another default first");
                }
                let explicit: Vec<String> =
                    self.settings().sites.iter().filter(|(_, s)| s.php == series).map(|(n, _)| n.clone()).collect();
                if !explicit.is_empty() {
                    bail!("PHP {series} is used by: {}", explicit.join(", "));
                }
            }
        }
        self.stop(&format!("php:{series}"), false)?;
        catalog::uninstall(&self.root, "php", version)?;
        self.sync_terminal_php()?;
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
        let enabled = self.settings().php.get(series).cloned().unwrap_or_default().extensions;
        let mut all: BTreeMap<String, Extension> = BTreeMap::new();
        // -n: no ini file, so only what is compiled in is listed.
        for line in run(command(&exe).args(["-n", "-m"]))?.lines() {
            let name = line.trim();
            if name.is_empty() || name.starts_with('[') {
                continue;
            }
            let name = name.to_ascii_lowercase();
            all.insert(name.clone(), Extension { name, enabled: true, builtin: true, custom: false, download: false });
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
                        custom: false,
                        download: false,
                    },
                );
            }
        }
        for (name, builds) in [("xdebug", &XDEBUG[..]), ("redis", &PHPREDIS[..])] {
            if !all.contains_key(name) && builds.iter().any(|x| x.0 == series) {
                let name = name.to_string();
                all.insert(
                    name.clone(),
                    Extension { name, enabled: false, builtin: false, custom: false, download: true },
                );
            }
        }
        let custom = crate::config::custom_files(&self.root, &format!("php:{series}"));
        for file in custom {
            for name in ini_extensions(&fs::read_to_string(file).unwrap_or_default()) {
                if let Some(extension) = all.get_mut(&name) {
                    extension.enabled = true;
                    extension.custom = true;
                }
            }
        }
        Ok(all.into_values().collect())
    }

    /// Download Xdebug for one PHP series from xdebug.org and check it.
    pub fn get_xdebug(&self, series: &str) -> Result<()> {
        let (_, compiler, sha256) = *XDEBUG.iter().find(|x| x.0 == series).context("no Xdebug build for this PHP")?;
        let url = format!("https://xdebug.org/files/php_xdebug-{XDEBUG_VERSION}-{series}-nts-{compiler}-x86_64.dll");
        let target = self.php_exe(series)?.parent().context("PHP folder")?.join("ext").join("php_xdebug.dll");
        let file = catalog::fetch(&self.root, &url, sha256, &|_, _| {})?;
        fs::copy(file, target)?;
        Ok(())
    }

    /// Download phpredis for one PHP series from php.net and check it.
    pub fn get_phpredis(&self, series: &str) -> Result<()> {
        let (_, compiler, sha256) =
            *PHPREDIS.iter().find(|x| x.0 == series).context("no Redis extension for this PHP yet")?;
        let url = format!("https://downloads.php.net/~windows/pecl/releases/redis/{PHPREDIS_VERSION}/php_redis-{PHPREDIS_VERSION}-{series}-nts-{compiler}-x64.zip");
        let target = self.php_exe(series)?.parent().context("PHP folder")?.join("ext").join("php_redis.dll");
        let file = catalog::fetch(&self.root, &url, sha256, &|_, _| {})?;
        let mut archive = zip::ZipArchive::new(fs::File::open(file)?)?;
        let mut dll = Vec::new();
        archive.by_name("php_redis.dll")?.read_to_end(&mut dll)?;
        write_atomic(&target, dll)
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
        let stem = file_name.strip_suffix(".dll").context("choose a .dll file")?.trim_start_matches("php_");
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

    /// Bring terminal PHP in line after a change; does nothing while the switch is off.
    pub(crate) fn sync_terminal_php(&self) -> Result<()> {
        if self.settings().php_in_path && !self.php_versions().is_empty() {
            self.link_current_php()?;
        }
        Ok(())
    }

    fn link_current_php(&self) -> Result<std::path::PathBuf> {
        let s = self.settings();
        let installed = self.php_versions();
        let series = crate::sites::default_php(&s, &installed).context("no PHP installed")?;
        let id = format!("php:{series}");
        let version = self.version(&id).context("not installed")?;
        let target = self.root.version_dir("php", &version);
        let link = self.root.bin().join("php").join("current");
        // Leave a correct link alone, so a `php` starting right now still finds it.
        if fs::canonicalize(&link).ok() != Some(fs::canonicalize(&target)?) {
            // remove_dir on a junction removes only the link.
            if fs::symlink_metadata(&link).is_ok() {
                fs::remove_dir(&link)?;
            }
            // cmd expands %NAME% even inside quotes, so such a path cannot be passed safely.
            if [&link, &target].iter().any(|p| p.to_string_lossy().contains('%')) {
                bail!("terminal PHP does not work when Liberty's folder path contains %");
            }
            // Quoted by hand: Rust quotes only for spaces, and cmd would split at & or ^.
            run(command("cmd").raw_arg(format!("/C mklink /J \"{}\" \"{}\"", link.display(), target.display())))?;
        }
        // Terminals get no PHP_INI_SCAN_DIR, so the user's own lines are copied to the end.
        let custom = crate::config::custom_files(&self.root, &id);
        let custom: String = custom.iter().filter_map(|f| fs::read_to_string(f).ok()).collect();
        write_atomic(&target.join("php.ini"), crate::config::php_ini(&self.root, &s, &series, &version) + &custom)?;
        Ok(link)
    }

    /// Add or remove the default PHP on the user's PATH.
    /// Returns a warning when another PHP would still be found first.
    pub fn php_in_terminal(&self, on: bool) -> Result<Option<String>> {
        let link = if on { self.link_current_php()? } else { self.root.bin().join("php").join("current") };
        // Clearing a variable that does not exist tells open programs to re-read the environment.
        let script = path_script("Environment", &link.to_string_lossy(), on)
            + "; [Environment]::SetEnvironmentVariable('LIBERTY_PATH_CHANGED', $null, 'User')";
        run(command("powershell").args(["-NoProfile", "-NonInteractive", "-Command", &script]))?;
        self.update(|s| s.php_in_path = on)?;
        if !on {
            return Ok(None);
        }
        // Windows searches the system PATH before the user PATH.
        let machine = run(command("powershell").args([
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            "[Environment]::GetEnvironmentVariable('Path','Machine')",
        ]))?;
        Ok(first_php(&machine).map(|dir| {
            format!("The PHP in {dir} is on the system PATH and still wins. Remove it there to use Liberty's PHP.")
        }))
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_extension_lines_but_not_comments() {
        let ini = "; extension=off\nextension = curl\nzend_extension=\"C:/x/php_xdebug.dll\"\nmemory_limit=1G\n";
        assert_eq!(ini_extensions(ini), ["curl", "xdebug"]);
    }

    #[test]
    fn path_edits_keep_unexpanded_entries() {
        // A key of its own: the real user PATH is never touched by the tests.
        let key = format!(r"Software\LibertyTest-{}", std::process::id());
        let powershell = |script: &str| {
            run(command("powershell").args(["-NoProfile", "-NonInteractive", "-Command", script])).unwrap()
        };
        let read = || {
            powershell(&format!(
                "$k = [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey('{key}'); \
                 $k.GetValue('Path', '', 'DoNotExpandEnvironmentNames'); $k.GetValueKind('Path')"
            ))
        };
        let lines = || read().lines().map(|l| l.trim().to_string()).collect::<Vec<_>>();
        let original = r"%USERPROFILE%\bin;C:\tools";
        powershell(&format!(
            "$k = [Microsoft.Win32.Registry]::CurrentUser.CreateSubKey('{key}'); \
             $k.SetValue('Path', '{original}', 'ExpandString')"
        ));
        let dir = r"C:\it's here\php";
        powershell(&path_script(&key, dir, true));
        powershell(&path_script(&key, dir, true));
        let added = lines();
        powershell(&path_script(&key, dir, false));
        let removed = lines();
        powershell(&format!("[Microsoft.Win32.Registry]::CurrentUser.DeleteSubKey('{key}')"));
        assert_eq!(added, [format!("{dir};{original}"), "ExpandString".to_string()]);
        assert_eq!(removed, [original, "ExpandString"]);
    }

    #[test]
    fn finds_the_php_that_shadows_ours() {
        let dir = std::env::temp_dir().join(format!("liberty-php-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("php.exe"), "").unwrap();
        let path = format!(r"C:\nowhere;{}", dir.display());
        assert_eq!(first_php(&path), dir.to_str());
        assert_eq!(first_php(r"C:\nowhere;"), None);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn terminal_php_follows_the_active_version_and_custom_lines() {
        // The & checks that cmd does not split the folder name.
        let dir = std::env::temp_dir().join(format!("liberty-term&{}", std::process::id()));
        let stack = Stack::open(dir.clone()).unwrap();
        for version in ["8.5.1", "8.5.2"] {
            let bin = stack.root.version_dir("php", version);
            fs::create_dir_all(&bin).unwrap();
            for exe in ["php.exe", "php-cgi.exe"] {
                fs::write(bin.join(exe), version).unwrap();
            }
        }
        // Only the saved switch: the real PATH is never touched.
        stack.update(|s| s.php_in_path = true).unwrap();
        let current = stack.root.bin().join("php").join("current");
        let linked = || fs::read_to_string(current.join("php.exe")).unwrap();

        stack.refresh_sites().unwrap();
        assert_eq!(linked(), "8.5.2");

        crate::config::ensure_custom(&stack.root, "php:8.5").unwrap();
        fs::write(&crate::config::custom_files(&stack.root, "php:8.5")[0], "memory_limit=77M\n").unwrap();
        stack.update(|s| s.php.entry("8.5".into()).or_default().version = "8.5.1".into()).unwrap();
        stack.refresh_sites().unwrap();
        assert_eq!(linked(), "8.5.1");
        assert!(fs::read_to_string(current.join("php.ini")).unwrap().ends_with("memory_limit=77M\n"));

        fs::remove_dir(&current).unwrap();
        fs::remove_dir_all(&dir).unwrap();
    }
}
