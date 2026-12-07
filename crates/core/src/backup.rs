//! SQL backup and restore through each server's own tools.

use crate::{util::{command, run, stamp}, Stack};
use anyhow::{bail, Context, Result};
use std::{fs, path::{Path, PathBuf}, process::Command};

#[derive(serde::Serialize)]
pub struct Backup {
    pub name: String,
    pub path: PathBuf,
    pub bytes: u64,
}

impl Stack {
    /// A client program already pointed at the local server with its password.
    fn client(&self, engine: &str, program: &str) -> Result<Command> {
        let port = self.settings().port(engine).to_string();
        let password = self.password(engine)?;
        let mut cmd = command(self.tool(engine, &format!("bin/{program}.exe"))?);
        if engine == "postgres" {
            cmd.args(["-h", "127.0.0.1", "-p", &port, "-U", "postgres", "-w"]);
            if !password.is_empty() {
                cmd.env("PGPASSWORD", password);
            }
        } else {
            cmd.args(["--no-defaults", "--protocol=tcp", "-h127.0.0.1", "-uroot", &format!("-P{port}")]);
            cmd.arg("--default-character-set=utf8mb4");
            if !password.is_empty() {
                cmd.env("MYSQL_PWD", password);
            }
        }
        Ok(cmd)
    }

    pub fn dump(&self, engine: &str, database: &str, file: &Path) -> Result<()> {
        check_database(database)?;
        let mut cmd = match engine {
            "postgres" => {
                let mut c = self.client(engine, "pg_dump")?;
                c.arg("-f").arg(file);
                c
            }
            "mysql" | "mariadb" => {
                let program = if engine == "mysql" { "mysqldump" } else { "mariadb-dump" };
                let mut c = self.client(engine, program)?;
                c.args(["--single-transaction", "--routines", "--triggers", "--events", "--hex-blob"]);
                c.arg(format!("--result-file={}", file.display()));
                c
            }
            _ => bail!("unknown database engine"),
        };
        run(cmd.arg(database)).context("the backup failed")?;
        Ok(())
    }

    pub fn restore(&self, engine: &str, database: &str, file: &Path) -> Result<()> {
        check_database(database)?;
        if engine == "postgres" {
            let mut c = self.client(engine, "psql")?;
            c.args(["-v", "ON_ERROR_STOP=1", "--single-transaction", "-q", "-d", database, "-f"]).arg(file);
            run(&mut c).context("the import failed and was rolled back")?;
        } else {
            let program = if engine == "mysql" { "mysql" } else { "mariadb" };
            let mut c = self.client(engine, program)?;
            c.arg(database).stdin(fs::File::open(file)?);
            run(&mut c).context("the import stopped with an error; earlier statements were applied")?;
        }
        Ok(())
    }

    /// SQL files in backups/, newest first.
    pub fn backups(&self) -> Vec<Backup> {
        let mut list: Vec<(std::time::SystemTime, Backup)> = fs::read_dir(self.root.backups())
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|entry| {
                let name = entry.file_name().to_string_lossy().into_owned();
                let meta = entry.metadata().ok()?;
                (meta.is_file() && name.ends_with(".sql")).then(|| {
                    let backup = Backup { name, path: entry.path(), bytes: meta.len() };
                    (meta.modified().unwrap_or(std::time::UNIX_EPOCH), backup)
                })
            })
            .collect();
        list.sort_by(|a, b| b.0.cmp(&a.0));
        list.into_iter().map(|(_, b)| b).collect()
    }

    /// Delete a file from the backup list; any other name is refused.
    pub fn delete_backup(&self, name: &str) -> Result<()> {
        let found = self.backups().into_iter().find(|b| b.name == name).context("no such backup")?;
        fs::remove_file(found.path)?;
        Ok(())
    }

    /// Timestamped copy in backups/.
    pub fn backup(&self, engine: &str, database: &str) -> Result<PathBuf> {
        check_database(database)?;
        let safe: String = database.chars().map(|c| if c.is_alphanumeric() { c } else { '_' }).collect();
        let file = self.root.backups().join(format!("{engine}-{safe}-{}.sql", stamp()));
        self.dump(engine, database, &file)?;
        Ok(file)
    }
}

/// A name starting with a dash would be read as an option by the client tools.
fn check_database(database: &str) -> Result<()> {
    if database.is_empty() || database.starts_with('-') || database.chars().any(char::is_control) {
        bail!("choose a database");
    }
    Ok(())
}
