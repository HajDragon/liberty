//! SQL backup and restore through each server's own tools.

use crate::{
    util::{command, run, stamp},
    Stack,
};
use anyhow::{bail, Context, Result};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

#[derive(serde::Serialize)]
pub struct Backup {
    pub name: String,
    pub path: PathBuf,
    pub bytes: u64,
}

impl Stack {
    /// A client program already pointed at the local server with its password.
    pub(crate) fn client(&self, engine: &str, program: &str) -> Result<Command> {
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

    /// Restore a dump taken on the other of MySQL and MariaDB.
    pub fn restore_across(&self, to: &str, database: &str, file: &Path) -> Result<()> {
        if to != "mysql" {
            return self.restore(to, database, file);
        }
        // In the temp folder: the dump may sit in a read-only folder.
        let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_nanos();
        let adapted = std::env::temp_dir().join(format!("liberty-{}-{stamp}.for-mysql.sql", std::process::id()));
        fs::write(&adapted, mysql_collations(&fs::read_to_string(file).context("the dump is not UTF-8")?))?;
        let result = self.restore(to, database, &adapted);
        let _ = fs::remove_file(&adapted);
        result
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
        list.sort_by_key(|entry| std::cmp::Reverse(entry.0));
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
        if !matches!(engine, "mysql" | "mariadb" | "postgres") {
            bail!("unknown database engine");
        }
        let stem = format!("{engine}-{safe}-{}", stamp());
        save_backup(&self.root.backups(), &stem, |file| self.dump(engine, database, file))
    }
}

/// Reserve a unique staging file, and expose the SQL backup only after the dump succeeds.
fn save_backup(folder: &Path, stem: &str, dump: impl FnOnce(&Path) -> Result<()>) -> Result<PathBuf> {
    use std::io::ErrorKind;

    fs::create_dir_all(folder)?;
    for n in 1.. {
        let name = if n == 1 { stem.to_string() } else { format!("{stem}-{n}") };
        let file = folder.join(format!("{name}.sql"));
        let partial = folder.join(format!("{name}.sql.partial"));
        // The reservation also prevents concurrent backups from using the same name.
        match fs::OpenOptions::new().write(true).create_new(true).open(&partial) {
            Ok(reservation) => drop(reservation),
            Err(e) if e.kind() == ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e.into()),
        }
        match file.try_exists() {
            Ok(true) => {
                fs::remove_file(&partial)?;
                continue;
            }
            Ok(false) => {}
            Err(e) => {
                let _ = fs::remove_file(&partial);
                return Err(e.into());
            }
        }
        if let Err(e) = dump(&partial).and_then(|_| Ok(fs::rename(&partial, &file)?)) {
            let _ = fs::remove_file(&partial);
            return Err(e);
        }
        return Ok(file);
    }
    unreachable!()
}

/// MariaDB's uca1400 collations do not exist in MySQL. Row data is left alone.
fn mysql_collations(dump: &str) -> String {
    dump.split_inclusive('\n')
        .map(|line| {
            if line.starts_with('(') || line.starts_with("INSERT ") {
                return line.to_string();
            }
            line.replace("uca1400_nopad_", "uca1400_")
                .replace("uca1400_ai_ci", "0900_ai_ci")
                .replace("uca1400_as_ci", "0900_as_ci")
                .replace("uca1400_as_cs", "0900_as_cs")
                .replace("uca1400_ai_cs", "0900_as_cs")
        })
        .collect()
}

/// A name starting with a dash would be read as an option by the client tools.
fn check_database(database: &str) -> Result<()> {
    if database.is_empty() || database.starts_with('-') || database.chars().any(char::is_control) {
        bail!("choose a database");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backups_are_unique_and_failed_dumps_are_not_published() {
        let nonce = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let folder = std::env::temp_dir().join(format!("liberty-sql-backup-{}-{nonce}", std::process::id()));
        let stem = "mysql-shop-123";
        let first = save_backup(&folder, stem, |file| Ok(fs::write(file, "first")?)).unwrap();
        let second = save_backup(&folder, stem, |file| Ok(fs::write(file, "second")?)).unwrap();
        assert_ne!(first, second);
        assert_eq!(fs::read_to_string(&first).unwrap(), "first");
        assert_eq!(fs::read_to_string(&second).unwrap(), "second");

        let pending = folder.join(format!("{stem}-3.sql.partial"));
        fs::write(&pending, "in progress").unwrap();
        let third = save_backup(&folder, stem, |file| Ok(fs::write(file, "third")?)).unwrap();
        assert_eq!(third, folder.join(format!("{stem}-4.sql")));
        assert_eq!(fs::read_to_string(&pending).unwrap(), "in progress");

        let result = save_backup(&folder, stem, |file| {
            fs::write(file, "incomplete")?;
            bail!("simulated dump failure");
        });
        assert!(result.is_err());
        assert!(!folder.join(format!("{stem}-5.sql")).exists());
        assert!(!folder.join(format!("{stem}-5.sql.partial")).exists());
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn collations_change_in_definitions_but_not_in_data() {
        let dump = ") COLLATE=utf8mb4_uca1400_ai_ci;\nINSERT INTO `t` VALUES\n('uca1400_ai_ci');\n";
        let out = super::mysql_collations(dump);
        assert_eq!(out, ") COLLATE=utf8mb4_0900_ai_ci;\nINSERT INTO `t` VALUES\n('uca1400_ai_ci');\n");
    }
}
