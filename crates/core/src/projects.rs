//! "New project": folders that become sites straight away.

use crate::{
    catalog,
    sites::{valid_name, Lang},
    util::{run, write_atomic},
    Stack,
};
use anyhow::{bail, Context, Result};
use std::fs;

/// A Laravel project always names its language.
pub const KINDS: [&str; 7] = ["php", "static", "laravel-php", "laravel-rust", "laravel-go", "symfony", "wordpress"];

impl Stack {
    pub fn create_project(&self, name: &str, kind: &str) -> Result<()> {
        if !valid_name(name) {
            bail!("use lower-case letters, digits and dashes for the project name");
        }
        let dir = self.root.www().join(name);
        if dir.exists() {
            bail!("a folder called {name} already exists in www");
        }
        match kind {
            "php" => write_atomic(&dir.join("index.php"), format!("<?php\n\necho 'Hello from {name}.test';\n"))?,
            "static" => write_atomic(
                &dir.join("index.html"),
                format!("<!doctype html>\n<meta charset=\"utf-8\">\n<title>{name}</title>\n<h1>{name}.test</h1>\n"),
            )?,
            // "laravel" is what 0.1 called it.
            "laravel" | "laravel-php" => self.composer_create(name, "laravel/laravel")?,
            // These write their own .env and reload Nginx.
            "laravel-rust" => return self.create_native(name, Lang::Rust),
            "laravel-go" => return self.create_native(name, Lang::Go),
            "symfony" => self.composer_create(name, "symfony/skeleton")?,
            "wordpress" => {
                let package = catalog::packages()
                    .into_iter()
                    .find(|p| p.service == "wordpress")
                    .context("WordPress is not in the download list")?;
                let zip = catalog::fetch(&self.root, &package.url, &package.sha256, &|_, _| {})?;
                catalog::extract(&zip, &dir)?;
            }
            _ => bail!("unknown project type {kind}"),
        }
        self.refresh_sites()?;
        if kind.starts_with("laravel") {
            self.set_app_url(name)?;
        }
        Ok(())
    }

    fn composer_create(&self, name: &str, package: &str) -> Result<()> {
        let series = self.php_list().into_iter().find(|p| p.default).context("install PHP first")?.series;
        self.install_composer()?;
        // Laravel starts on SQLite and migrates while being created.
        for extension in ["pdo_sqlite", "sqlite3"] {
            self.set_extension(&series, extension, true)?;
        }
        let result = run(self.composer_in(&series, &self.root.www())?.args([
            "create-project",
            "--no-interaction",
            "--prefer-dist",
            package,
            name,
        ]));
        if let Err(e) = result {
            // Composer created this folder in this call, so removing it is safe.
            let _ = fs::remove_dir_all(self.root.www().join(name));
            return Err(e);
        }
        Ok(())
    }
}
