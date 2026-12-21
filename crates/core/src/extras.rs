//! Redis, Meilisearch and RustFS: their keys, switching them on, and what a project uses of them.

use crate::{
    catalog, certs, envfile,
    laravel::requires,
    services::State,
    sites::{Lang, SiteInfo},
    util::{run, write_atomic},
    Stack,
};
use anyhow::{bail, Context, Result};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::{fs, path::Path};

/// RustFS access key; the secret differs per install.
pub const S3_ACCESS_KEY: &str = "liberty";
pub const S3_PACKAGE: &str = "league/flysystem-aws-s3-v3";

pub fn uses_redis(env: &str) -> bool {
    ["CACHE_STORE", "CACHE_DRIVER", "SESSION_DRIVER", "QUEUE_CONNECTION", "BROADCAST_CONNECTION"]
        .iter()
        .any(|key| envfile::get(env, key).as_deref() == Some("redis"))
}

pub fn uses_meilisearch(env: &str) -> bool {
    envfile::get(env, "SCOUT_DRIVER").as_deref() == Some("meilisearch")
}

pub fn uses_s3(dir: &Path, env: &str) -> bool {
    envfile::get(env, "FILESYSTEM_DISK").as_deref() == Some("s3") || requires(dir, S3_PACKAGE)
}

/// S3 allows 3 to 63 lower-case letters, digits, dots and dashes.
pub fn bucket_name(site: &str) -> String {
    if site.len() < 3 {
        format!("{site}-files")
    } else {
        site.chars().take(63).collect()
    }
}

#[derive(Serialize)]
pub struct ProjectService {
    pub id: &'static str,
    pub label: &'static str,
    pub purpose: &'static str,
    pub installed: bool,
    pub running: bool,
    /// .env points a driver at it.
    pub used: bool,
    /// Composer packages the project still lacks to use it.
    pub missing: Vec<&'static str>,
}

fn packages_for(id: &str) -> &'static [&'static str] {
    match id {
        "meilisearch" => &["laravel/scout", "meilisearch/meilisearch-php"],
        "rustfs" => &[S3_PACKAGE],
        _ => &[],
    }
}

const BUCKET_SCRIPT: &str = r#"<?php
require getcwd().'/vendor/autoload.php';
$s3 = new Aws\S3\S3Client(['version' => 'latest', 'region' => 'us-east-1', 'endpoint' => getenv('LIBERTY_ENDPOINT'),
    'use_path_style_endpoint' => true, 'http' => ['connect_timeout' => 3, 'timeout' => 10],
    'credentials' => ['key' => getenv('LIBERTY_KEY'), 'secret' => getenv('LIBERTY_SECRET')]]);
$bucket = getenv('LIBERTY_BUCKET');
try {
    $s3->headBucket(['Bucket' => $bucket]);
    echo 'liberty:exists';
} catch (Aws\S3\Exception\S3Exception $e) {
    if ($e->getStatusCode() !== 404) {
        throw $e;
    }
    if (getenv('LIBERTY_CREATE')) {
        $s3->createBucket(['Bucket' => $bucket]);
        echo 'liberty:exists';
    } else {
        echo 'liberty:missing';
    }
}
"#;

impl Stack {
    /// A secret that is the same every time for this install.
    pub(crate) fn derived(&self, label: &str) -> Result<String> {
        certs::ensure_authority(&self.root)?;
        let seed = fs::read(self.root.certs().join("liberty-ca.key.dpapi"))?;
        let hash = Sha256::digest([seed.as_slice(), label.as_bytes()].concat());
        Ok(hash.iter().take(10).map(|b| format!("{b:02x}")).collect())
    }

    pub fn meilisearch_key(&self) -> Result<String> {
        self.derived("meilisearch")
    }

    pub fn s3_secret(&self) -> Result<String> {
        self.derived("rustfs")
    }

    pub fn local_url(&self, id: &str) -> String {
        format!("http://127.0.0.1:{}", self.settings().port(id))
    }

    pub(crate) fn has_service(&self, id: &str) -> bool {
        self.settings().server(id).is_some_and(|s| s.enabled) && self.version(id).is_some()
    }

    /// Download a service if needed, switch it on and start it.
    pub fn service_setup(&self, id: &str) -> Result<()> {
        if !["mailpit", "redis", "meilisearch", "rustfs"].contains(&id) {
            bail!("unknown service");
        }
        if self.version(id).is_none() {
            let package =
                catalog::packages().into_iter().find(|p| p.service == id).context("not in the download list")?;
            catalog::install(&self.root, &package, &|_, _| {})?;
        }
        self.update(|s| {
            if let Some(server) = s.server_mut(id) {
                server.enabled = true;
            }
        })?;
        if id == "redis" {
            self.enable_phpredis()?;
        }
        self.start(id)
    }

    /// Every PHP that has a build gets the extension, so any site can use Redis.
    fn enable_phpredis(&self) -> Result<()> {
        for version in self.php_versions() {
            let series = catalog::series("php", &version);
            let Some(extension) = self.extensions(&series)?.into_iter().find(|e| e.name == "redis") else { continue };
            if extension.download {
                self.get_phpredis(&series)?;
            }
            if !extension.enabled {
                self.set_extension(&series, "redis", true)?;
            }
        }
        Ok(())
    }

    pub(crate) fn has_phpredis(&self, series: &str) -> bool {
        self.extensions(series).is_ok_and(|list| list.iter().any(|e| e.name == "redis" && e.enabled))
    }

    pub fn project_services(&self, name: &str) -> Result<Vec<ProjectService>> {
        let site = self.site(name)?;
        let env = fs::read_to_string(site.dir.join(".env")).unwrap_or_default();
        let services = [
            ("redis", "Redis", "Cache, sessions and queues", uses_redis(&env)),
            ("meilisearch", "Meilisearch", "Full-text search", uses_meilisearch(&env)),
            (
                "rustfs",
                "RustFS",
                "S3-compatible file storage",
                envfile::get(&env, "FILESYSTEM_DISK").as_deref() == Some("s3"),
            ),
        ];
        Ok(services
            .into_iter()
            .map(|(id, label, purpose, used)| ProjectService {
                id,
                label,
                purpose,
                used,
                installed: self.version(id).is_some(),
                running: self.services.state(id).0 == State::Running,
                // Only Composer packages are added this way.
                missing: packages_for(id)
                    .iter()
                    .copied()
                    .filter(|p| site.lang == Lang::Php && !requires(&site.dir, p))
                    .collect(),
            })
            .collect())
    }

    /// `composer require` what the project needs to talk to a service.
    pub fn service_require(&self, name: &str, id: &str) -> Result<()> {
        let site = self.site(name)?;
        if envfile::get(&fs::read_to_string(site.dir.join(".env")).unwrap_or_default(), "APP_ENV").as_deref()
            == Some("production")
        {
            bail!("APP_ENV is production; Liberty does not change this project");
        }
        let missing: Vec<&str> = packages_for(id).iter().copied().filter(|p| !requires(&site.dir, p)).collect();
        if missing.is_empty() || site.lang != Lang::Php {
            return Ok(());
        }
        self.install_composer()?;
        let series = site.php.as_deref().context("install PHP first")?;
        run(self.composer_in(series, &site.dir)?.arg("require").args(missing).args(["--no-interaction", "--no-ansi"]))?;
        Ok(())
    }

    /// Whether the project's bucket exists, creating it when asked. Only ever on Liberty's own storage.
    pub(crate) fn bucket(&self, site: &SiteInfo, env: &str, create: bool) -> Result<bool> {
        let endpoint = self.local_url("rustfs");
        if envfile::get(env, "AWS_ENDPOINT").as_deref() != Some(&endpoint) {
            bail!("AWS_ENDPOINT does not point at Liberty's storage");
        }
        let bucket = envfile::get(env, "AWS_BUCKET").filter(|b| !b.is_empty()).context("AWS_BUCKET is empty")?;
        if !requires(&site.dir, S3_PACKAGE) {
            bail!("add {S3_PACKAGE} to the project first");
        }
        let script = self.root.run().join("scripts").join("bucket.php");
        write_atomic(&script, BUCKET_SCRIPT)?;
        let series = site.php.as_deref().context("install PHP first")?;
        let mut cmd = self.php_in(series, &site.dir)?;
        cmd.arg(&script)
            .env("LIBERTY_ENDPOINT", endpoint)
            .env("LIBERTY_KEY", S3_ACCESS_KEY)
            .env("LIBERTY_SECRET", self.s3_secret()?)
            .env("LIBERTY_BUCKET", bucket)
            .env("LIBERTY_CREATE", if create { "1" } else { "" });
        let output = run(&mut cmd)?;
        Ok(output.contains("liberty:exists"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stock_env_uses_none_of_them() {
        let stock = "REDIS_HOST=127.0.0.1\nCACHE_STORE=database\nQUEUE_CONNECTION=database\nFILESYSTEM_DISK=local\n";
        assert!(!uses_redis(stock) && !uses_meilisearch(stock));
        assert!(uses_redis("CACHE_STORE=redis\n"));
        assert_eq!(bucket_name("ab"), "ab-files");
        assert_eq!(bucket_name("shop"), "shop");
    }
}
