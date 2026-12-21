//! The project's database as a data source in PhpStorm and the other JetBrains IDEs.

use crate::{
    envfile,
    native::{effective_env, is_production},
    util::{stamp, write_atomic},
    Stack,
};
use anyhow::{bail, Context, Result};
use sha2::{Digest, Sha256};
use std::fs;

const FILE: &str = ".idea/dataSources.xml";

fn escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

fn url_part(text: &str) -> String {
    let plain = |b: u8| b.is_ascii_alphanumeric() || b"-._".contains(&b);
    text.bytes().map(|b| if plain(b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

/// The same for every run, so adding again replaces the entry instead of making another.
fn id(project: &str) -> String {
    let hash = Sha256::digest(format!("liberty:{project}"));
    let hex: String = hash.iter().take(16).map(|b| format!("{b:02x}")).collect();
    format!("{}-{}-{}-{}-{}", &hex[..8], &hex[8..12], &hex[12..16], &hex[16..20], &hex[20..])
}

fn entry(uuid: &str, name: &str, engine: &str, url: &str) -> String {
    let (driver, class) = match engine {
        "mysql" => ("mysql.8", "com.mysql.cj.jdbc.Driver"),
        "mariadb" => ("mariadb", "org.mariadb.jdbc.Driver"),
        "postgres" => ("postgresql", "org.postgresql.Driver"),
        _ => ("sqlite.xerial", "org.sqlite.JDBC"),
    };
    format!(
        "    <data-source source=\"LOCAL\" name=\"{}\" uuid=\"{uuid}\">\n      <driver-ref>{driver}</driver-ref>\n      \
         <synchronize>true</synchronize>\n      <jdbc-driver>{class}</jdbc-driver>\n      \
         <jdbc-url>{}</jdbc-url>\n      <working-dir>$ProjectFileDir$</working-dir>\n    </data-source>\n",
        escape(name),
        escape(url),
    )
}

/// Whether a data source here already opens this database, whatever its user or host spelling.
fn has_database(file: &str, url: &str) -> bool {
    let plain = |u: &str| u.split(['?', '<']).next().unwrap_or_default().replace("//localhost:", "//127.0.0.1:");
    file.split("<jdbc-url>").skip(1).any(|rest| plain(rest) == plain(&escape(url)))
}

/// The file with `entry` in it. Every other data source stays as it was.
fn merge(existing: Option<&str>, uuid: &str, entry: &str) -> Result<String> {
    let Some(old) = existing else {
        return Ok(format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<project version=\"4\">\n  \
             <component name=\"DataSourceManagerImpl\" format=\"xml\" multifile-model=\"true\">\n{entry}  \
             </component>\n</project>\n"
        ));
    };
    let unreadable = || format!("{FILE} is not as the IDE writes it, so it was left alone");
    let component = old.find("<component name=\"DataSourceManagerImpl\"").with_context(unreadable)?;
    let close = component + old[component..].find("</component>").with_context(unreadable)?;
    let line = |at: usize| old[..at].rfind('\n').map_or(0, |n| n + 1);
    let (start, end) = match old.find(&format!("uuid=\"{uuid}\"")) {
        Some(at) => {
            let start = line(old[..at].rfind("<data-source ").with_context(unreadable)?);
            let tail = "</data-source>";
            let after = at + old[at..].find(tail).with_context(unreadable)? + tail.len();
            (start, old[after..].find('\n').map_or(after, |n| after + n + 1))
        }
        None => (line(close), line(close)),
    };
    Ok(format!("{}{entry}{}", &old[..start], &old[end..]))
}

impl Stack {
    /// Add or update this project's database in `.idea/dataSources.xml`. No password is written.
    pub fn jetbrains_datasource(&self, name: &str) -> Result<()> {
        let site = self.site(name)?;
        let env = fs::read_to_string(site.dir.join(".env")).context("this project has no .env")?;
        let env = effective_env(site.lang, &env);
        if is_production(site.lang, &env) {
            bail!("APP_ENV is production, so Liberty does not open its database");
        }
        let found = self.project_databases().into_iter().find(|d| d.project == name).context("no such project")?;
        if let Some(note) = found.note {
            bail!(note);
        }
        let url = if found.engine == "sqlite" {
            let file = self.project_sqlite(name)?;
            let inside = file.strip_prefix(site.dir.canonicalize()?)?.to_string_lossy().replace('\\', "/");
            format!("jdbc:sqlite:$PROJECT_DIR$/{inside}")
        } else {
            let scheme = if found.engine == "postgres" { "postgresql" } else { &found.engine };
            let port = self.settings().port(&found.engine);
            let user = envfile::get(&env, "DB_USERNAME").filter(|u| !u.is_empty());
            let user = user.map(|u| format!("?user={}", url_part(&u))).unwrap_or_default();
            format!("jdbc:{scheme}://127.0.0.1:{port}/{}{user}", url_part(&found.database))
        };
        // A .idea holding only this file would pass for a set-up project and skip the IDE's own first run.
        if !site.dir.join(".idea").is_dir() {
            bail!("open the project in the IDE once, then add the data source");
        }
        let file = site.dir.join(FILE);
        let existing = match fs::read_to_string(&file) {
            Ok(text) => Some(text),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => return Err(e).context(FILE),
        };
        let uuid = id(name);
        // Ours is updated in place; one the user made for the same database is enough.
        if existing.as_deref().is_some_and(|old| !old.contains(&uuid) && has_database(old, &url)) {
            bail!("the IDE already has a data source for this database, so nothing was added");
        }
        let label = format!("{name} (Liberty)");
        let next = merge(existing.as_deref(), &uuid, &entry(&uuid, &label, &found.engine, &url))?;
        if let Some(old) = existing {
            let folder = self.root.backups().join("jetbrains").join(format!("{name}-{}", stamp()));
            write_atomic(&folder.join("dataSources.xml"), old)?;
        }
        write_atomic(&file, next)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn other_data_sources_stay_and_ours_is_not_doubled() {
        let uuid = id("shop");
        assert_eq!(uuid.len(), 36);
        let ours = |url: &str| entry(&uuid, "shop (Liberty)", "mysql", url);
        let fresh = merge(None, &uuid, &ours("jdbc:mysql://127.0.0.1:3306/a?x=1&y=2")).unwrap();
        assert!(fresh.contains("mysql.8") && fresh.contains("&amp;y=2"));
        let other = "    <data-source source=\"LOCAL\" name=\"prod\" uuid=\"other\">\n    </data-source>\n";
        let theirs = merge(None, "other", other).unwrap();
        let both = merge(Some(&theirs), &uuid, &ours("jdbc:old")).unwrap();
        let again = merge(Some(&both), &uuid, &ours("jdbc:new")).unwrap();
        assert_eq!(again, both.replace("jdbc:old", "jdbc:new"));
        assert!(again.contains(other) && again.matches("<data-source ").count() == 2);
        assert!(merge(Some("<project/>"), &uuid, "x").is_err());
        assert_eq!(url_part("a b&c"), "a%20b%26c");
        let theirs = "<jdbc-url>jdbc:mysql://localhost:3306/a</jdbc-url>";
        assert!(has_database(theirs, "jdbc:mysql://127.0.0.1:3306/a?user=root"));
        assert!(!has_database(theirs, "jdbc:mysql://127.0.0.1:3306/ab"));
    }
}
