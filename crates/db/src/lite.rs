//! SQLite: a project's database file, opened the way Laravel opens it.

use crate::{hex, Grid};
use anyhow::{Context, Result};
use rusqlite::{fallible_iterator::FallibleIterator, types::ValueRef, Batch, Connection, OpenFlags};
use std::time::Duration;

pub(crate) fn open(file: &str) -> Result<Connection> {
    // No CREATE: a wrong path must fail, not leave an empty database behind.
    let conn = Connection::open_with_flags(file, OpenFlags::SQLITE_OPEN_READ_WRITE)
        .with_context(|| format!("cannot open {file}"))?;
    // The project may be writing at the same time. The journal mode is left alone: it is stored in the file.
    conn.busy_timeout(Duration::from_secs(5))?;
    // Per connection, and on in Laravel by default, so deletes cascade as they do in the app.
    conn.pragma_update(None, "foreign_keys", true)?;
    Ok(conn)
}

fn cell(value: ValueRef) -> Option<String> {
    match value {
        ValueRef::Null => None,
        ValueRef::Integer(i) => Some(i.to_string()),
        ValueRef::Real(f) => Some(f.to_string()),
        ValueRef::Text(t) => Some(String::from_utf8_lossy(t).into_owned()),
        ValueRef::Blob(b) => Some(hex(b)),
    }
}

pub(crate) fn query(conn: &Connection, sql: &str, cap: usize) -> Result<Vec<Grid>> {
    let mut grids = Vec::new();
    let mut batch = Batch::new(conn, sql);
    while let Some(mut statement) = batch.next()? {
        let mut grid = Grid { columns: statement.column_names().map(|c| c.to_string()).collect(), ..Grid::default() };
        if grid.columns.is_empty() {
            grid.affected = statement.execute([])? as u64;
        } else {
            let mut rows = statement.query([])?;
            while let Some(row) = rows.next()? {
                if grid.rows.len() == cap {
                    grid.truncated = true;
                    break;
                }
                grid.rows.push((0..grid.columns.len()).map(|i| row.get_ref(i).map(cell)).collect::<Result<_, _>>()?);
            }
        }
        grids.push(grid);
    }
    Ok(grids)
}

#[cfg(test)]
mod tests {
    use crate::{statements, Action, Change, Conn, Dialect, Filter, Page, Target};

    fn target(file: &std::path::Path) -> Target {
        Target {
            engine: "sqlite".into(),
            port: 0,
            user: String::new(),
            password: String::new(),
            database: file.to_string_lossy().into_owned(),
        }
    }

    fn change(op: &str, key: &[(&str, &str)], values: &[(&str, &str)]) -> Change {
        let cells = |list: &[(&str, &str)]| list.iter().map(|(k, v)| (k.to_string(), Some(v.to_string()))).collect();
        Change { op: op.into(), key: cells(key), values: cells(values) }
    }

    #[test]
    fn a_database_file_is_browsed_and_edited() {
        let file = std::env::temp_dir().join(format!("liberty-lite-{}.sqlite", std::process::id()));
        let _ = std::fs::remove_file(&file);
        assert!(Conn::open(&target(&file)).is_err());
        assert!(!file.exists(), "opening must not create");
        rusqlite::Connection::open(&file).unwrap().execute_batch(
            "CREATE TABLE users (id INTEGER PRIMARY KEY AUTOINCREMENT, email TEXT NOT NULL UNIQUE, score INTEGER, photo BLOB);
             CREATE TABLE posts (id INTEGER PRIMARY KEY, user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE);
             CREATE TABLE loose (note TEXT);
             INSERT INTO users (email, score) VALUES ('a_b@x.test', 5), ('axb@x.test', 7);
             INSERT INTO posts (user_id) VALUES (1);",
        ).unwrap();
        let mut conn = Conn::open(&target(&file)).unwrap();
        let tables: Vec<String> = conn.tables("").unwrap().into_iter().map(|t| t.name).collect();
        assert_eq!(tables, ["loose", "posts", "users"]);
        let meta = conn.table("", "users").unwrap();
        assert_eq!(meta.key, ["id"]);
        assert!(meta.columns[3].binary && meta.indexes.len() == 2);
        assert_eq!(conn.table("", "posts").unwrap().foreign_keys[0].ref_table, "users");
        assert!(conn.table("", "loose").unwrap().key.is_empty());
        assert!(conn.table("", "nothing").is_err());
        // The underscore is searched for as text, not as "any character".
        let page = Page {
            limit: 10,
            filters: vec![Filter { column: "email".into(), op: "contains".into(), value: "a_b".into() }],
            ..Page::default()
        };
        assert_eq!(conn.rows("", "users", &page).unwrap().rows.len(), 1);
        assert_eq!(
            conn.count("", "users", &[Filter { column: "score".into(), op: "gt".into(), value: "5".into() }]).unwrap(),
            1
        );

        conn.apply(
            "",
            "users",
            &[change("update", &[("id", "2")], &[("score", "9")]), change("insert", &[], &[("email", "c@x.test")])],
        )
        .unwrap();
        // One change that matches nothing undoes the whole set.
        assert!(conn
            .apply(
                "",
                "users",
                &[change("update", &[("id", "2")], &[("score", "1")]), change("delete", &[("id", "99")], &[])]
            )
            .is_err());
        assert_eq!(
            conn.query("SELECT score FROM users WHERE id = 2; SELECT COUNT(*) FROM users", 10)
                .unwrap()
                .iter()
                .map(|g| g.rows[0][0].clone().unwrap())
                .collect::<Vec<_>>(),
            ["9", "3"]
        );
        conn.apply("", "users", &[change("delete", &[("id", "1")], &[])]).unwrap();
        assert_eq!(conn.count("", "posts", &[]).unwrap(), 0, "the post goes with its user");
        assert!(conn.definition("", "users").unwrap().starts_with("CREATE TABLE users"));
        assert!(statements(Dialect::Sqlite, &Action::CreateDatabase { name: "x".into() }).is_err());
        drop(conn);
        let _ = std::fs::remove_file(&file);
    }
}
