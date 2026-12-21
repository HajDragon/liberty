//! Connecting coding agents to a project: Laravel Boost and Liberty's own MCP server.

use crate::{
    envfile,
    laravel::requires,
    util::{command, run, stamp, write_atomic},
    Stack,
};
use anyhow::{bail, Context, Result};
use serde::Serialize;
use serde_json::{json, Map, Value};
use std::{
    fs,
    path::{Path, PathBuf},
};

const BOOST: &str = "laravel/boost";

#[derive(Serialize)]
pub struct Agents {
    pub boost: bool,
    /// .mcp.json starts Liberty's server, and Boost if installed, through this copy of Liberty.
    pub connected: bool,
    /// .mcp.json is in git, so teammates would get paths from this PC.
    pub shared: bool,
    pub snippet: String,
}

/// liberty-cli sits next to the running program.
pub fn cli_path() -> Result<PathBuf> {
    Ok(std::env::current_exe()?.with_file_name("liberty-cli.exe"))
}

/// For a project that was connected before: is it still, after Liberty moved or Boost rewrote the file?
pub(crate) fn still_connected(dir: &Path) -> Option<bool> {
    let file: Value = serde_json::from_str(&fs::read_to_string(dir.join(".mcp.json")).ok()?).ok()?;
    let command = file["mcpServers"]["liberty"]["command"].as_str()?;
    Some(
        Path::new(command).is_file()
            && (!requires(dir, BOOST) || file["mcpServers"]["laravel-boost"]["command"] == command),
    )
}

/// The entries Liberty keeps in .mcp.json.
fn servers(cli: &Path, boost: bool) -> Vec<(&'static str, Value)> {
    let command = cli.to_string_lossy();
    let mut list = vec![("liberty", json!({ "command": command, "args": ["mcp"] }))];
    if boost {
        list.push(("laravel-boost", json!({ "command": command, "args": ["artisan", "boost:mcp"] })));
    }
    list
}

/// Add Liberty's entries, keeping everything else in the file.
pub fn merge_mcp(existing: Option<&str>, entries: &[(&str, Value)]) -> Result<String> {
    let mut file: Value = match existing.map(str::trim).filter(|t| !t.is_empty()) {
        Some(text) => serde_json::from_str(text).context(".mcp.json is not valid JSON; fix it first")?,
        None => json!({}),
    };
    let object = file.as_object_mut().context(".mcp.json is not a JSON object")?;
    let list = object.entry("mcpServers").or_insert_with(|| Value::Object(Map::new()));
    let list = list.as_object_mut().context("mcpServers in .mcp.json is not an object")?;
    for (name, entry) in entries {
        list.insert(name.to_string(), entry.clone());
    }
    Ok(format!("{}\n", serde_json::to_string_pretty(&file)?))
}

fn connected(dir: &Path, entries: &[(&str, Value)]) -> bool {
    let file: Value =
        fs::read_to_string(dir.join(".mcp.json")).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
    entries.iter().all(|(name, entry)| file["mcpServers"][name] == *entry)
}

impl Stack {
    pub fn agents(&self, name: &str, cli: &Path) -> Result<Agents> {
        let dir = self.site(name)?.dir;
        let boost = requires(&dir, BOOST);
        let entries = servers(cli, boost);
        Ok(Agents {
            boost,
            connected: connected(&dir, &entries),
            shared: command("git")
                .args(["ls-files", "--error-unmatch", ".mcp.json"])
                .current_dir(&dir)
                .output()
                .is_ok_and(|o| o.status.success()),
            snippet: merge_mcp(None, &entries)?,
        })
    }

    /// Copy files that are about to change to backups/agents.
    fn keep(&self, name: &str, dir: &Path) -> Result<PathBuf> {
        let folder = self.root.backups().join("agents").join(format!("{name}-{}", stamp()));
        for file in [".mcp.json", "CLAUDE.md", "AGENTS.md", "boost.json", "opencode.json", ".junie/mcp/mcp.json"] {
            let source = dir.join(file);
            if source.is_file() {
                write_atomic(&folder.join(file), fs::read(source)?)?;
            }
        }
        Ok(folder)
    }

    /// Install Boost if wanted, then point the project's agents at this PC's PHP and at Liberty.
    pub fn connect_agents(&self, name: &str, boost: bool, cli: &Path) -> Result<()> {
        let site = self.site(name)?;
        let dir = &site.dir;
        let env = fs::read_to_string(dir.join(".env")).unwrap_or_default();
        if envfile::get(&env, "APP_ENV").as_deref() == Some("production") {
            bail!("APP_ENV is production; Liberty does not change this project");
        }
        if !cli.is_file() {
            bail!("{} is missing", cli.display());
        }
        self.keep(name, dir)?;
        if boost && site.lang != crate::sites::Lang::Php {
            bail!("Boost is for PHP projects");
        }
        if boost && !requires(dir, BOOST) {
            let series = site.php.as_deref().context("install PHP first")?;
            self.install_composer()?;
            run(self.composer_in(series, dir)?.args(["require", BOOST, "--dev", "--no-interaction", "--no-ansi"]))?;
        }
        if requires(dir, BOOST) {
            let series = site.php.as_deref().context("install PHP first")?;
            let artisan = ["artisan", "boost:install", "--no-interaction", "--no-ansi"];
            if !dir.join("boost.json").is_file() {
                run(self.php_in(series, dir)?.args(artisan).args(["--guidelines", "--skills", "--mcp"]))?;
            }
            // Only this step gets the path: Boost would otherwise write it into the guidelines too.
            run(self.php_in(series, dir)?.args(artisan).arg("--mcp").env("BOOST_PHP_EXECUTABLE_PATH", cli))?;
        }
        let file = dir.join(".mcp.json");
        let existing = fs::read_to_string(&file).ok();
        write_atomic(&file, merge_mcp(existing.as_deref(), &servers(cli, requires(dir, BOOST)))?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn other_servers_and_settings_stay_in_the_file() {
        let before = r#"{ "mcpServers": { "other": { "command": "x" }, "liberty": { "command": "old" } }, "note": 1 }"#;
        let after: Value = serde_json::from_str(
            &merge_mcp(Some(before), &servers(Path::new("C:\\a b\\liberty-cli.exe"), true)).unwrap(),
        )
        .unwrap();
        assert_eq!(after["mcpServers"]["other"]["command"], "x");
        assert_eq!(after["mcpServers"]["liberty"]["command"], "C:\\a b\\liberty-cli.exe");
        assert_eq!(after["mcpServers"]["laravel-boost"]["args"][1], "boost:mcp");
        assert_eq!(after["note"], 1);
        assert!(merge_mcp(Some("{ broken"), &[]).is_err());
        assert!(merge_mcp(Some("[1]"), &[]).is_err());
    }
}
