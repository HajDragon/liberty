//! Composer, Cargo and Go packages: search the registry, list what a project has, change it.

use crate::{
    sites::{Lang, SiteInfo},
    tools::Ran,
    Stack,
};
use anyhow::{bail, Context, Result};
use serde::Serialize;
use serde_json::Value;
use std::{fs, path::Path, time::Duration};

/// crates.io refuses requests that do not say who is asking.
const AGENT: &str = "Liberty (https://github.com/HajDragon/liberty)";

#[derive(Serialize, Debug, PartialEq)]
pub struct Found {
    pub name: String,
    pub description: String,
    /// Newest version, when the registry says.
    pub version: String,
    /// "1.2M downloads" and the like.
    pub note: String,
}

#[derive(Serialize, Debug, PartialEq)]
pub struct Installed {
    pub name: String,
    pub version: String,
    /// Only used while developing, or for Go only needed indirectly.
    pub dev: bool,
}

#[derive(Serialize)]
pub struct Recommended {
    pub name: &'static str,
    pub purpose: &'static str,
    pub dev: bool,
}

const fn pick(name: &'static str, purpose: &'static str, dev: bool) -> Recommended {
    Recommended { name, purpose, dev }
}

pub fn recommended(lang: Lang) -> &'static [Recommended] {
    const PHP: &[Recommended] = &[
        pick("laravel/sanctum", "API tokens and SPA sign-in", false),
        pick("laravel/reverb", "WebSocket server", false),
        pick("laravel/scout", "Full-text search", false),
        pick("laravel/socialite", "Sign in with other accounts", false),
        pick("laravel/pulse", "Performance dashboard", false),
        pick("spatie/laravel-permission", "Roles and permissions", false),
        pick("league/flysystem-aws-s3-v3", "S3 file storage", false),
        pick("predis/predis", "Redis without the PHP extension", false),
        pick("laravel/boost", "Context for coding agents", true),
        pick("laravel/telescope", "Debug what the application does", true),
        pick("barryvdh/laravel-debugbar", "Toolbar with queries and timings", true),
        pick("larastan/larastan", "Static analysis", true),
        pick("pestphp/pest", "Testing", true),
    ];
    const RUST: &[Recommended] = &[
        pick("laravel-rust/reverb", "Framework feature: WebSocket server", false),
        pick("laravel-rust/s3", "Framework feature: S3 file storage", false),
        pick("laravel-rust/search", "Framework feature: full-text search", false),
        pick("laravel-rust/database-sqlite", "Framework feature: SQLite", false),
        pick("laravel-rust/database-mysql", "Framework feature: MySQL and MariaDB", false),
        pick("reqwest", "HTTP client", false),
        pick("chrono", "Dates and times", false),
        pick("uuid", "UUIDs", false),
        pick("anyhow", "Simple error handling", false),
        pick("validator", "Validate input", false),
        pick("rust_decimal", "Exact decimal numbers, for money", false),
        pick("sentry", "Error reporting", false),
        pick("insta", "Snapshot tests", true),
        pick("rstest", "Table-driven tests", true),
    ];
    const GO: &[Recommended] = &[
        pick("go.laravel.com/db/sqlite", "Database driver: SQLite", false),
        pick("go.laravel.com/db/mysql", "Database driver: MySQL and MariaDB", false),
        pick("github.com/google/uuid", "UUIDs", false),
        pick("github.com/shopspring/decimal", "Exact decimal numbers, for money", false),
        pick("github.com/getsentry/sentry-go", "Error reporting", false),
        pick("golang.org/x/sync", "Error groups and other concurrency helpers", false),
        pick("github.com/stretchr/testify", "Test assertions", false),
    ];
    match lang {
        Lang::Php => PHP,
        Lang::Rust => RUST,
        Lang::Go => GO,
    }
}

/// The name goes on a command line: only what the registry itself allows, never an option.
pub fn valid_name(lang: Lang, name: &str) -> bool {
    let word = |s: &str, extra: &str| {
        s.starts_with(|c: char| c.is_ascii_alphanumeric())
            && s.chars().all(|c| c.is_ascii_alphanumeric() || extra.contains(c))
    };
    match lang {
        Lang::Php => name.split_once('/').is_some_and(|(vendor, package)| word(vendor, "_.-") && word(package, "_.-")),
        Lang::Rust => name.len() <= 64 && word(name, "_-"),
        // A module path starts with a host name.
        Lang::Go => {
            name.split('/').next().is_some_and(|host| host.contains('.'))
                && name.split('/').all(|part| word(part, "_.-~") && !part.contains(".."))
        }
    }
}

fn valid_version(version: &str) -> bool {
    !version.starts_with('-') && version.chars().all(|c| c.is_ascii_alphanumeric() || "^~*.+_-".contains(c))
}

/// The arguments after `composer`, `cargo` or `go`.
pub fn arguments(lang: Lang, action: &str, name: &str, version: &str, dev: bool) -> Result<Vec<String>> {
    // "crate/feature" switches a feature of a crate on.
    let (name, feature) = match name.split_once('/') {
        Some((name, feature)) if lang == Lang::Rust && action == "add" => (name, Some(feature)),
        _ => (name, None),
    };
    if !valid_name(lang, name) || feature.is_some_and(|f| !valid_name(Lang::Rust, f)) {
        bail!("{name} is not a package name");
    }
    if !valid_version(version) {
        bail!("{version} is not a version");
    }
    let at = |sep: char| if version.is_empty() { name.to_string() } else { format!("{name}{sep}{version}") };
    let mut args: Vec<String> = match (lang, action) {
        (Lang::Php, "add") => vec!["require".into(), at(':')],
        (Lang::Php, "remove") => vec!["remove".into(), name.into()],
        (Lang::Php, "update") => vec!["update".into(), name.into(), "--with-dependencies".into()],
        (Lang::Rust, "add") => vec!["add".into(), at('@')],
        (Lang::Rust, "remove") => vec!["remove".into(), name.into()],
        (Lang::Rust, "update") => vec!["update".into(), "-p".into(), name.into()],
        (Lang::Go, "add") => vec!["get".into(), at('@')],
        (Lang::Go, "remove") => vec!["get".into(), format!("{name}@none")],
        (Lang::Go, "update") => vec!["get".into(), format!("{name}@latest")],
        _ => bail!("unknown package action"),
    };
    let takes_dev = match lang {
        Lang::Php => action != "update",
        Lang::Rust => action != "update",
        Lang::Go => false,
    };
    if let Some(feature) = feature {
        args.extend(["--features".into(), feature.into()]);
    }
    if dev && takes_dev {
        args.push("--dev".into());
    }
    Ok(args)
}

fn encode(text: &str) -> String {
    text.bytes()
        .map(|b| match b {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'_' | b'.' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

fn count(n: u64) -> String {
    match n {
        1_000_000.. => format!("{:.1}M downloads", n as f64 / 1e6),
        1_000.. => format!("{}k downloads", n / 1000),
        _ => format!("{n} downloads"),
    }
}

fn parse(lang: Lang, body: &Value) -> Vec<Found> {
    let list = match lang {
        Lang::Php => &body["results"],
        Lang::Rust => &body["crates"],
        Lang::Go => &body["items"],
    };
    let text = |v: &Value| v.as_str().unwrap_or_default().to_string();
    list.as_array()
        .into_iter()
        .flatten()
        .map(|item| match lang {
            Lang::Php => Found {
                name: text(&item["name"]),
                description: text(&item["description"]),
                version: String::new(),
                note: item["downloads"].as_u64().map(count).unwrap_or_default(),
            },
            Lang::Rust => Found {
                name: text(&item["name"]),
                description: text(&item["description"]).trim().to_string(),
                version: text(item.get("max_stable_version").filter(|v| !v.is_null()).unwrap_or(&item["max_version"])),
                note: item["downloads"].as_u64().map(count).unwrap_or_default(),
            },
            Lang::Go => Found {
                name: text(&item["packagePath"]),
                description: text(&item["synopsis"]),
                version: text(&item["version"]),
                // `go get` takes a package path; say when it lives in a bigger module.
                note: Some(text(&item["modulePath"]))
                    .filter(|m| *m != text(&item["packagePath"]))
                    .map(|m| format!("in {m}"))
                    .unwrap_or_default(),
            },
        })
        // A result that could not be added is not worth showing.
        .filter(|found| valid_name(lang, &found.name))
        .collect()
}

pub fn search(lang: Lang, query: &str) -> Result<Vec<Found>> {
    let query = query.trim();
    if query.is_empty() {
        return Ok(Vec::new());
    }
    let q = encode(query);
    let url = match lang {
        Lang::Php => format!("https://packagist.org/search.json?per_page=25&q={q}"),
        Lang::Rust => format!("https://crates.io/api/v1/crates?per_page=25&q={q}"),
        Lang::Go => format!("https://pkg.go.dev/v1/search?limit=25&q={q}"),
    };
    let text = ureq::get(&url)
        .header("User-Agent", AGENT)
        .call()
        .context("the package registry did not answer")?
        .into_body()
        .read_to_string()?;
    Ok(parse(lang, &serde_json::from_str(&text).context("the package registry sent something unexpected")?))
}

fn read(dir: &Path, file: &str) -> String {
    fs::read_to_string(dir.join(file)).unwrap_or_default()
}

/// Module path, version and whether it is only indirect, from the require lines of go.mod.
fn go_requires(text: &str) -> Vec<Installed> {
    let mut block = false;
    let mut found = Vec::new();
    for line in text.lines().map(str::trim) {
        let entry = if line == "require (" {
            block = true;
            continue;
        } else if block && line == ")" {
            block = false;
            continue;
        } else if block {
            line
        } else if let Some(rest) = line.strip_prefix("require ") {
            rest
        } else {
            continue;
        };
        let mut words = entry.split_whitespace();
        if let (Some(name), Some(version)) = (words.next(), words.next()) {
            found.push(Installed { name: name.into(), version: version.into(), dev: entry.ends_with("// indirect") });
        }
    }
    found
}

/// What the project asks for, with the locked version where there is one.
pub fn installed(lang: Lang, dir: &Path) -> Vec<Installed> {
    let mut found = match lang {
        Lang::Php => {
            let json = |file| serde_json::from_str::<Value>(&read(dir, file)).unwrap_or_default();
            let (manifest, lock) = (json("composer.json"), json("composer.lock"));
            let mut out = Vec::new();
            for (key, locked, dev) in [("require", "packages", false), ("require-dev", "packages-dev", true)] {
                for (name, wanted) in manifest[key].as_object().into_iter().flatten() {
                    // "php" and "ext-*" are the platform, not packages.
                    if !name.contains('/') {
                        continue;
                    }
                    let version = lock[locked]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .find(|p| p["name"] == name.as_str())
                        .and_then(|p| p["version"].as_str())
                        .or(wanted.as_str());
                    out.push(Installed { name: name.clone(), version: version.unwrap_or_default().into(), dev });
                }
            }
            out
        }
        Lang::Rust => {
            let table = |file| read(dir, file).parse::<toml::Table>().unwrap_or_default();
            let (manifest, lock) = (table("Cargo.toml"), table("Cargo.lock"));
            let locked = |name: &str| {
                lock.get("package")?
                    .as_array()?
                    .iter()
                    .find(|p| p.get("name").and_then(|n| n.as_str()) == Some(name))?
                    .get("version")?
                    .as_str()
                    .map(str::to_string)
            };
            let mut out = Vec::new();
            for (key, dev) in [("dependencies", false), ("dev-dependencies", true)] {
                for (name, spec) in manifest.get(key).and_then(|t| t.as_table()).into_iter().flatten() {
                    let wanted = spec.as_str().or_else(|| spec.get("version")?.as_str());
                    let version = locked(name).or(wanted.map(str::to_string)).unwrap_or_default();
                    out.push(Installed { name: name.clone(), version, dev });
                }
            }
            out
        }
        Lang::Go => go_requires(&read(dir, "go.mod")),
    };
    found.sort_by(|a, b| (a.dev, &a.name).cmp(&(b.dev, &b.name)));
    found
}

#[derive(Serialize)]
pub struct Packages {
    pub lang: Lang,
    pub installed: Vec<Installed>,
    pub recommended: &'static [Recommended],
}

/// The program a package command starts with, as the interface shows it.
fn tool_name(lang: Lang) -> &'static str {
    match lang {
        Lang::Php => "composer",
        Lang::Rust => "cargo",
        Lang::Go => "go",
    }
}

impl Stack {
    pub fn packages_of(&self, name: &str) -> Result<Packages> {
        let site = self.site(name)?;
        Ok(Packages {
            lang: site.lang,
            installed: installed(site.lang, &site.dir),
            recommended: recommended(site.lang),
        })
    }

    pub fn package_search(&self, name: &str, query: &str) -> Result<Vec<Found>> {
        search(self.site(name)?.lang, query)
    }

    fn package_arguments(
        &self,
        name: &str,
        action: &str,
        package: &str,
        version: &str,
        dev: bool,
    ) -> Result<(SiteInfo, Vec<String>)> {
        let site = self.site(name)?;
        let args = arguments(site.lang, action, package, version, dev)?;
        Ok((site, args))
    }

    /// The command a change would run, to show before it runs.
    pub fn package_command(&self, name: &str, action: &str, package: &str, version: &str, dev: bool) -> Result<String> {
        let (site, args) = self.package_arguments(name, action, package, version, dev)?;
        Ok(format!("{} {}", tool_name(site.lang), args.join(" ")))
    }

    pub fn package_change(
        &self,
        name: &str,
        (action, package, version, dev): (&str, &str, &str, bool),
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Ran> {
        let (site, args) = self.package_arguments(name, action, package, version, dev)?;
        self.refuse_production(&site)?;
        let mut cmd = match site.lang {
            Lang::Php => {
                self.install_composer()?;
                let series = site.php.as_deref().context("install PHP first")?;
                let mut cmd = self.composer_in(series, &site.dir)?;
                cmd.args(&args).args(["--no-interaction", "--no-ansi"]);
                cmd
            }
            lang => {
                let mut cmd = self.tool_in(lang, &site.dir)?;
                cmd.args(&args);
                cmd
            }
        };
        let (ok, output) = self.watched(&mut cmd, Duration::from_secs(900), cancelled)?;
        Ok(Ran { ok, output, snapshot: None })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn names_cannot_become_options_or_paths() {
        for (lang, good) in [
            (Lang::Php, "laravel/sanctum"),
            (Lang::Rust, "serde_json"),
            (Lang::Go, "github.com/google/uuid"),
            (Lang::Go, "golang.org/x/sync"),
        ] {
            assert!(valid_name(lang, good), "{good}");
        }
        for (lang, bad) in [
            (Lang::Php, "--no-scripts"),
            (Lang::Php, "sanctum"),
            (Lang::Rust, "--git"),
            (Lang::Rust, "a b"),
            (Lang::Go, "-u"),
            (Lang::Go, "./local"),
            (Lang::Go, "github.com/../x"),
            (Lang::Go, "uuid"),
        ] {
            assert!(!valid_name(lang, bad), "{bad}");
        }
        assert!(arguments(Lang::Rust, "add", "serde", "--path", false).is_err());
    }

    #[test]
    fn builds_the_command_of_each_tool() {
        let line = |lang, action, name, version, dev| arguments(lang, action, name, version, dev).unwrap().join(" ");
        assert_eq!(line(Lang::Php, "add", "pestphp/pest", "^3.0", true), "require pestphp/pest:^3.0 --dev");
        assert_eq!(line(Lang::Rust, "add", "insta", "", true), "add insta --dev");
        assert_eq!(line(Lang::Rust, "add", "laravel-rust/reverb", "", false), "add laravel-rust --features reverb");
        assert_eq!(line(Lang::Rust, "update", "insta", "", true), "update -p insta");
        assert_eq!(
            line(Lang::Go, "add", "github.com/google/uuid", "v1.6.0", false),
            "get github.com/google/uuid@v1.6.0"
        );
        assert_eq!(line(Lang::Go, "remove", "github.com/google/uuid", "", false), "get github.com/google/uuid@none");
    }

    #[test]
    fn reads_each_registry() {
        let php =
            json!({ "results": [{ "name": "laravel/sanctum", "description": "Tokens", "downloads": 2_500_000 }] });
        assert_eq!(parse(Lang::Php, &php)[0].note, "2.5M downloads");
        let rust = json!({ "crates": [{ "name": "uuid", "description": "Ids\n", "max_stable_version": "1.0.0", "downloads": 12_000 }] });
        let found = &parse(Lang::Rust, &rust)[0];
        assert_eq!((found.version.as_str(), found.description.as_str()), ("1.0.0", "Ids"));
        let go = json!({ "items": [{ "packagePath": "golang.org/x/sync/errgroup", "modulePath": "golang.org/x/sync", "version": "v0.1.0", "synopsis": "Groups" }] });
        assert_eq!(parse(Lang::Go, &go)[0].note, "in golang.org/x/sync");
        assert_eq!(encode("a b&c"), "a%20b%26c");
    }

    #[test]
    fn lists_what_a_project_asks_for() {
        let go = "module app\nrequire go.laravel.com v0.4.0\nrequire (\n\tgolang.org/x/net v0.62.0 // indirect\n)\n";
        let found = go_requires(go);
        assert_eq!((found[0].name.as_str(), found[0].dev, found[1].dev), ("go.laravel.com", false, true));
    }
}
