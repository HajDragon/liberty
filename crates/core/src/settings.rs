//! What the menus save: config/settings.toml.

use crate::util::{write_atomic, Root};
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

pub type Values = BTreeMap<String, String>;

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct Server {
    pub enabled: bool,
    /// Installed version folder to use; empty means newest installed.
    pub version: String,
    pub port: u16,
    /// DPAPI-encrypted admin password; empty means none.
    pub password: String,
    /// The user manages the generated file themselves (Nginx).
    pub takeover: bool,
    pub values: Values,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct Php {
    pub version: String,
    pub workers: u16,
    pub extensions: BTreeSet<String>,
    pub values: Values,
}

pub const DEFAULT_EXTENSIONS: [&str; 12] = [
    "curl",
    "fileinfo",
    "gd",
    "intl",
    "mbstring",
    "mysqli",
    "openssl",
    "pdo_mysql",
    "pdo_pgsql",
    "pdo_sqlite",
    "sqlite3",
    "zip",
];

impl Default for Php {
    fn default() -> Self {
        Php {
            version: String::new(),
            workers: 4,
            extensions: DEFAULT_EXTENSIONS.iter().map(|s| s.to_string()).collect(),
            values: Values::new(),
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct Site {
    /// Folder outside www/; empty for folders inside it.
    pub path: String,
    /// Web root override, relative to the folder.
    pub root: String,
    /// PHP series, empty for the default.
    pub php: String,
    pub https: bool,
    /// Extra Nginx lines inside this site's server block.
    pub extra: String,
    pub takeover: bool,
    /// Pass requests to a server of the project's own on this port instead of serving files; 0 for none.
    pub port: u16,
    /// Starts that server, run in the site folder; empty if it is started some other way.
    pub command: String,
}

impl Default for Site {
    fn default() -> Self {
        Site {
            path: String::new(),
            root: String::new(),
            php: String::new(),
            https: true,
            extra: String::new(),
            takeover: false,
            port: 0,
            command: String::new(),
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct Settings {
    /// white, black, or the colourful light, dark and system (follows Windows).
    pub appearance: String,
    /// Background photo: empty for none, a bundled wallpaper's id, or "custom".
    pub background: String,
    /// Start enabled services when the app opens.
    pub autostart: bool,
    pub php_in_path: bool,
    /// Record how long each request takes, for the Timing tab.
    pub timing: bool,
    /// Record dump() and dd() calls, for the Dumps tab.
    pub dumps: bool,
    /// Windows notifications for failed programs and caught mail.
    pub notifications: bool,
    pub https_port: u16,
    pub php_default: String,
    pub nginx: Server,
    pub mysql: Server,
    pub mariadb: Server,
    pub postgres: Server,
    pub mailpit: Server,
    pub redis: Server,
    pub meilisearch: Server,
    pub rustfs: Server,
    pub php: BTreeMap<String, Php>,
    pub sites: BTreeMap<String, Site>,
}

fn server(enabled: bool, port: u16) -> Server {
    Server { enabled, port, ..Default::default() }
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            appearance: "white".into(),
            background: String::new(),
            autostart: false,
            php_in_path: false,
            timing: true,
            dumps: false,
            notifications: true,
            https_port: 443,
            php_default: String::new(),
            nginx: server(true, 80),
            mysql: server(true, 3306),
            mariadb: server(false, 3306),
            postgres: server(false, 5432),
            mailpit: server(false, 8025),
            redis: server(false, 6379),
            meilisearch: server(false, 7700),
            // The web console takes the next port.
            rustfs: server(false, 9000),
            php: BTreeMap::new(),
            sites: BTreeMap::new(),
        }
    }
}

impl Settings {
    pub fn load(root: &Root) -> Result<Settings> {
        let path = root.config().join("settings.toml");
        match std::fs::read_to_string(&path) {
            // A damaged file is reported, never silently replaced with defaults.
            Ok(s) => toml::from_str(&s).with_context(|| format!("{} is damaged", path.display())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Settings::default()),
            Err(e) => Err(e.into()),
        }
    }

    pub fn save(&self, root: &Root) -> Result<()> {
        write_atomic(&root.config().join("settings.toml"), toml::to_string_pretty(self)?)
    }

    pub fn server(&self, id: &str) -> Option<&Server> {
        match id {
            "nginx" => Some(&self.nginx),
            "mysql" => Some(&self.mysql),
            "mariadb" => Some(&self.mariadb),
            "postgres" => Some(&self.postgres),
            "mailpit" => Some(&self.mailpit),
            "redis" => Some(&self.redis),
            "meilisearch" => Some(&self.meilisearch),
            "rustfs" => Some(&self.rustfs),
            _ => None,
        }
    }

    pub fn server_mut(&mut self, id: &str) -> Option<&mut Server> {
        match id {
            "nginx" => Some(&mut self.nginx),
            "mysql" => Some(&mut self.mysql),
            "mariadb" => Some(&mut self.mariadb),
            "postgres" => Some(&mut self.postgres),
            "mailpit" => Some(&mut self.mailpit),
            "redis" => Some(&mut self.redis),
            "meilisearch" => Some(&mut self.meilisearch),
            "rustfs" => Some(&mut self.rustfs),
            _ => None,
        }
    }

    /// MariaDB steps aside to 3307 when it runs beside MySQL.
    pub fn port(&self, id: &str) -> u16 {
        let port = self.server(id).map(|s| s.port).unwrap_or(0);
        if id == "mariadb" && self.mysql.enabled && self.mariadb.enabled && port == self.mysql.port {
            return port + 1;
        }
        port
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mariadb_moves_aside_only_when_both_run() {
        let mut s = Settings::default();
        s.mariadb.enabled = true;
        assert_eq!(s.port("mariadb"), 3307);
        s.mysql.enabled = false;
        assert_eq!(s.port("mariadb"), 3306);
    }

    #[test]
    fn round_trips_through_toml() {
        let mut s = Settings::default();
        s.php.insert("8.5".into(), Php::default());
        s.sites.insert("shop".into(), Site::default());
        let back: Settings = toml::from_str(&toml::to_string_pretty(&s).unwrap()).unwrap();
        assert_eq!(back.php["8.5"].workers, 4);
        assert!(back.sites["shop"].https);
    }
}
