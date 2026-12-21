//! "New project": folders that become sites straight away.

use crate::{
    catalog,
    sites::{valid_name, Lang},
    util::{command, run, write_atomic},
    Stack,
};
use anyhow::{bail, Context, Result};
use serde::Deserialize;
use std::fs;

/// A Laravel project always names its language.
pub const KINDS: [&str; 7] = ["php", "static", "laravel-php", "laravel-rust", "laravel-go", "symfony", "wordpress"];

/// The answers to the questions `laravel new` asks for PHP. The default is what pressing
/// Enter through them gives: Blade, no starter kit, Pest and Boost.
#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Starter {
    pub frontend: Frontend,
    pub starter_kit: bool,
    pub workos: bool,
    pub teams: bool,
    pub class_components: bool,
    pub phpunit: bool,
    pub no_boost: bool,
}

#[derive(Default, Deserialize, Clone, Copy, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Frontend {
    #[default]
    Blade,
    React,
    Svelte,
    Vue,
    Livewire,
}

impl Starter {
    /// The `laravel new` flags for these answers. An answer to a question that would not
    /// have been asked is left out.
    fn flags(&self) -> Result<Vec<&'static str>> {
        let mut flags = vec!["--php"];
        flags.extend(match self.frontend {
            Frontend::Blade => None,
            Frontend::React => Some("--react"),
            Frontend::Svelte => Some("--svelte"),
            Frontend::Vue => Some("--vue"),
            Frontend::Livewire => Some("--livewire"),
        });
        if self.starter_kit {
            if self.frontend == Frontend::Blade {
                bail!("a starter kit needs React, Svelte, Vue or Livewire");
            }
            let class_components = self.class_components && self.frontend == Frontend::Livewire && !self.workos;
            if self.workos {
                flags.push("--workos");
            }
            if class_components {
                flags.push("--livewire-class-components");
            }
            if self.teams && !self.workos && !class_components {
                flags.push("--teams");
            }
        } else if self.frontend != Frontend::Blade {
            flags.push("--no-authentication");
        }
        flags.push(if self.phpunit { "--phpunit" } else { "--pest" });
        flags.push(if self.no_boost { "--no-boost" } else { "--boost" });
        Ok(flags)
    }
}

impl Stack {
    pub fn create_project(&self, name: &str, kind: &str) -> Result<()> {
        self.create_project_with(name, kind, &Starter::default())
    }

    /// `starter` only matters for `laravel-php`.
    pub fn create_project_with(&self, name: &str, kind: &str, starter: &Starter) -> Result<()> {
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
            "laravel" | "laravel-php" => self.laravel_new(name, starter)?,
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

    /// The default PHP, ready to create a project with Composer.
    fn php_for_new_project(&self) -> Result<String> {
        let series = self.php_list().into_iter().find(|p| p.default).context("install PHP first")?.series;
        self.install_composer()?;
        // Laravel starts on SQLite and migrates while being created.
        for extension in ["pdo_sqlite", "sqlite3"] {
            self.set_extension(&series, extension, true)?;
        }
        Ok(series)
    }

    /// PHP projects come from Laravel's own `laravel new`, so they match what it makes.
    fn laravel_new(&self, name: &str, starter: &Starter) -> Result<()> {
        let flags = starter.flags()?;
        let series = self.php_for_new_project()?;
        if self.node().is_none() {
            self.install_listed("node")?;
        }
        self.install_listed("laravel")?;
        let cli = self.installed_exe("laravel").context("the Laravel CLI is not installed")?;
        let env = self.php_env(&series)?;
        let node = self.node().and_then(|exe| exe.parent().map(|p| p.to_path_buf()));
        let path = std::env::join_paths(node.into_iter().chain(std::env::split_paths(&env.path)))?;
        let www = self.root.www();
        let mut cmd = command(cli);
        cmd.args(["new", name])
            .args(flags)
            .current_dir(&www)
            .env("PATH", path)
            .envs(env.vars)
            .env("COMPOSER_HOME", self.root.data().join("composer"))
            // Starter kits ask which sign-in features to keep; nobody can answer, so without
            // this their setup waits forever. It takes the kit's defaults: all of them.
            .env("SHELL_VERBOSITY", "-1");
        if let Err(e) = run(&mut cmd) {
            // The CLI created this folder in this call, so removing it is safe.
            let _ = fs::remove_dir_all(www.join(name));
            return Err(e);
        }
        Ok(())
    }

    fn composer_create(&self, name: &str, package: &str) -> Result<()> {
        let series = self.php_for_new_project()?;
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

#[cfg(test)]
mod tests {
    use super::*;

    fn flags(json: &str) -> Vec<&'static str> {
        serde_json::from_str::<Starter>(json).unwrap().flags().unwrap()
    }

    #[test]
    fn answers_become_the_installers_flags() {
        assert_eq!(flags("{}"), ["--php", "--pest", "--boost"]);
        assert_eq!(
            flags(r#"{"frontend":"vue","phpunit":true,"noBoost":true}"#),
            ["--php", "--vue", "--no-authentication", "--phpunit", "--no-boost"]
        );
        assert_eq!(
            flags(r#"{"frontend":"react","starterKit":true,"teams":true}"#),
            ["--php", "--react", "--teams", "--pest", "--boost"]
        );
        // Teams and class components are not offered with WorkOS.
        assert_eq!(
            flags(r#"{"frontend":"livewire","starterKit":true,"workos":true,"teams":true,"classComponents":true}"#),
            ["--php", "--livewire", "--workos", "--pest", "--boost"]
        );
        assert_eq!(
            flags(r#"{"frontend":"livewire","starterKit":true,"classComponents":true,"teams":true}"#),
            ["--php", "--livewire", "--livewire-class-components", "--pest", "--boost"]
        );
        assert!(Starter { starter_kit: true, ..Default::default() }.flags().is_err());
    }
}
