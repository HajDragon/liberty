//! "New project": folders that become sites straight away.

use crate::{catalog, sites::valid_name, util::{command, run, write_atomic}, Stack};
use anyhow::{bail, Context, Result};
use std::fs;

pub const KINDS: [&str; 5] = ["php", "static", "laravel", "symfony", "wordpress"];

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
            "laravel" => self.composer_create(name, "laravel/laravel")?,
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
        self.refresh_sites()
    }

    fn composer_create(&self, name: &str, package: &str) -> Result<()> {
        let version = catalog::installed(&self.root, "composer")
            .into_iter()
            .next()
            .context("install Composer first (Packages screen)")?;
        let phar = self.root.version_dir("composer", &version).join("composer.phar");
        let series = self.php_list().into_iter().find(|p| p.default).context("install PHP first")?.series;
        let id = format!("php:{series}");
        let ini = self.root.run().join("composer.ini");
        let php_version = self.version(&id).context("install PHP first")?;
        write_atomic(&ini, crate::config::php_ini(&self.root, &self.settings(), &series, &php_version))?;
        let result = run(command(self.tool(&id, "php.exe")?)
            .arg("-c")
            .arg(&ini)
            .arg(&phar)
            .args(["create-project", "--no-interaction", "--prefer-dist", package, name])
            .current_dir(self.root.www())
            .env("COMPOSER_HOME", self.root.data().join("composer")));
        if let Err(e) = result {
            // Composer created this folder in this call, so removing it is safe.
            let _ = fs::remove_dir_all(self.root.www().join(name));
            return Err(e);
        }
        Ok(())
    }
}
