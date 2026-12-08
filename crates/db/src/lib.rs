//! Database editor backend for MySQL, MariaDB, PostgreSQL and SQLite on this PC.

mod ddl;
mod edit;
mod lite;

pub use ddl::{statements, Action, ColumnDef};
pub use edit::Change;

use anyhow::{anyhow, bail, Context, Result};
use futures_util::TryStreamExt;
use mysql::prelude::Queryable;
use serde::{Deserialize, Serialize};
use std::time::{Duration, Instant};
use tokio_postgres::SimpleQueryMessage;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Dialect {
    MySql,
    Postgres,
    Sqlite,
}

impl Dialect {
    pub fn of(engine: &str) -> Dialect {
        match engine {
            "postgres" => Dialect::Postgres,
            "sqlite" => Dialect::Sqlite,
            _ => Dialect::MySql,
        }
    }

    pub fn ident(self, name: &str) -> String {
        match self {
            Dialect::MySql => format!("`{}`", name.replace('`', "``")),
            Dialect::Postgres | Dialect::Sqlite => format!("\"{}\"", name.replace('"', "\"\"")),
        }
    }

    /// `schema.table`; for MySQL the schema is the database.
    pub fn table(self, schema: &str, name: &str) -> String {
        if schema.is_empty() {
            self.ident(name)
        } else {
            format!("{}.{}", self.ident(schema), self.ident(name))
        }
    }

    pub fn literal(self, value: &str) -> String {
        let escaped = match self {
            Dialect::MySql => value.replace('\\', "\\\\").replace('\'', "\\'").replace('\0', "\\0"),
            Dialect::Postgres | Dialect::Sqlite => value.replace('\0', "").replace('\'', "''"),
        };
        format!("'{escaped}'")
    }
}

#[derive(Deserialize, Clone, Debug)]
pub struct Target {
    pub engine: String,
    pub port: u16,
    pub user: String,
    pub password: String,
    #[serde(default)]
    pub database: String,
}

#[derive(Serialize, Default, Debug)]
pub struct Grid {
    pub columns: Vec<String>,
    pub rows: Vec<Vec<Option<String>>>,
    pub affected: u64,
    /// More rows existed than were kept.
    pub truncated: bool,
    pub ms: u64,
}

#[derive(Serialize, Debug)]
pub struct TableInfo {
    pub schema: String,
    pub name: String,
    pub view: bool,
    pub rows: i64,
    pub bytes: i64,
}

#[derive(Serialize, Clone, Debug)]
pub struct Column {
    pub name: String,
    pub kind: String,
    pub nullable: bool,
    pub default: Option<String>,
    pub extra: String,
    pub comment: String,
    /// MySQL and MariaDB text columns only.
    pub collation: String,
    /// Shown but not editable (binary data).
    pub binary: bool,
}

#[derive(Serialize, Debug)]
pub struct Index {
    pub name: String,
    pub columns: Vec<String>,
    pub unique: bool,
    pub primary: bool,
}

#[derive(Serialize, Debug)]
pub struct ForeignKey {
    pub name: String,
    pub columns: Vec<String>,
    pub ref_schema: String,
    pub ref_table: String,
    pub ref_columns: Vec<String>,
    pub on_delete: String,
    pub on_update: String,
}

#[derive(Serialize, Debug)]
pub struct TableMeta {
    pub columns: Vec<Column>,
    pub indexes: Vec<Index>,
    pub foreign_keys: Vec<ForeignKey>,
    /// Columns that identify one row; empty means the table is read-only.
    pub key: Vec<String>,
    /// False when changes cannot be rolled back (for example MyISAM).
    pub transactional: bool,
}

#[derive(Deserialize, Debug)]
pub struct Filter {
    pub column: String,
    pub op: String,
    #[serde(default)]
    pub value: String,
}

#[derive(Deserialize, Debug, Default)]
#[serde(default)]
pub struct Page {
    pub offset: u64,
    pub limit: u64,
    pub sort: String,
    pub desc: bool,
    pub filters: Vec<Filter>,
}

#[derive(Serialize, Debug)]
pub struct Variable {
    pub name: String,
    pub value: String,
    pub category: String,
    pub help: String,
}

pub enum Conn {
    My(mysql::Conn, Target),
    Pg(Box<Pg>),
    Lite(rusqlite::Connection),
}

/// tokio-postgres with its own runtime: the blocking `postgres` crate cannot stream a simple query.
pub struct Pg {
    pub(crate) runtime: tokio::runtime::Runtime,
    pub(crate) client: tokio_postgres::Client,
}

fn pg_runtime() -> Result<tokio::runtime::Runtime> {
    Ok(tokio::runtime::Builder::new_current_thread().enable_all().build()?)
}

/// Interrupts a running statement from another thread.
pub enum Canceller {
    My(Target, u32),
    Pg(tokio_postgres::CancelToken),
    Lite(rusqlite::InterruptHandle),
}

impl Canceller {
    pub fn cancel(&self) -> Result<()> {
        match self {
            Canceller::My(target, id) => {
                let mut other = Conn::open(target)?;
                other.query(&format!("KILL QUERY {id}"), 1)?;
            }
            Canceller::Pg(token) => pg_runtime()?.block_on(token.cancel_query(tokio_postgres::NoTls))?,
            Canceller::Lite(handle) => handle.interrupt(),
        }
        Ok(())
    }
}

fn pg_error(e: tokio_postgres::Error) -> anyhow::Error {
    match e.as_db_error() {
        Some(db) => {
            let mut text = db.message().to_string();
            for extra in [db.detail(), db.hint()].into_iter().flatten() {
                text.push('\n');
                text.push_str(extra);
            }
            anyhow!(text)
        }
        None => e.into(),
    }
}

fn mysql_text(value: mysql::Value) -> Option<String> {
    match value {
        mysql::Value::NULL => None,
        mysql::Value::Bytes(bytes) => Some(match String::from_utf8(bytes) {
            Ok(s) => s,
            Err(e) => hex(e.as_bytes()),
        }),
        other => Some(other.as_sql(true).trim_matches('\'').to_string()),
    }
}

fn hex(bytes: &[u8]) -> String {
    let mut out = String::from("0x");
    for b in bytes.iter().take(256) {
        out.push_str(&format!("{b:02X}"));
    }
    if bytes.len() > 256 {
        out.push('…');
    }
    out
}

fn is_binary(kind: &str) -> bool {
    let k = kind.to_ascii_lowercase();
    ["blob", "binary", "bytea", "bit(", "geometry", "point", "polygon", "linestring"].iter().any(|t| k.contains(t))
}

fn is_text(kind: &str) -> bool {
    let k = kind.to_ascii_lowercase();
    k.contains("char") || k.contains("text")
}

/// `\N` after any extra backslashes: the CSV spelling of NULL and of text that looks like it.
fn null_like(v: &str) -> bool {
    v.strip_suffix('N').is_some_and(|s| !s.is_empty() && s.bytes().all(|b| b == b'\\'))
}

fn csv_field(v: Option<&str>) -> std::borrow::Cow<'_, str> {
    match v {
        None => r"\N".into(),
        Some(s) if null_like(s) => format!("\\{s}").into(),
        Some(s) => s.into(),
    }
}

fn csv_value(field: &str) -> Option<String> {
    match field {
        r"\N" => None,
        s if null_like(s) => Some(s[1..].to_string()),
        s => Some(s.to_string()),
    }
}

fn text(row: &[Option<String>], i: usize) -> String {
    row.get(i).cloned().flatten().unwrap_or_default()
}

impl Conn {
    pub fn open(target: &Target) -> Result<Conn> {
        // For SQLite the "database" is the file.
        if Dialect::of(&target.engine) == Dialect::Sqlite {
            return Ok(Conn::Lite(lite::open(&target.database)?));
        }
        if Dialect::of(&target.engine) == Dialect::Postgres {
            let database = if target.database.is_empty() { "postgres" } else { &target.database };
            let mut config = tokio_postgres::Config::new();
            config
                .host("127.0.0.1")
                .port(target.port)
                .user(&target.user)
                .dbname(database)
                .application_name("Liberty")
                .connect_timeout(Duration::from_secs(5));
            if !target.password.is_empty() {
                config.password(&target.password);
            }
            let runtime = pg_runtime()?;
            let (client, connection) = runtime.block_on(config.connect(tokio_postgres::NoTls)).map_err(pg_error)?;
            // Runs whenever a request below is waiting; its errors reach that request.
            runtime.spawn(connection);
            runtime.block_on(client.batch_execute("SET standard_conforming_strings = on")).map_err(pg_error)?;
            return Ok(Conn::Pg(Box::new(Pg { runtime, client })));
        }
        let mut options = mysql::OptsBuilder::new()
            .ip_or_hostname(Some("127.0.0.1"))
            .tcp_port(target.port)
            .user(Some(&target.user))
            .prefer_socket(false)
            .tcp_connect_timeout(Some(Duration::from_secs(5)))
            // UPDATE then reports matched rows, even when a value did not change.
            .additional_capabilities(mysql::consts::CapabilityFlags::CLIENT_FOUND_ROWS);
        if !target.password.is_empty() {
            options = options.pass(Some(&target.password));
        }
        if !target.database.is_empty() {
            options = options.db_name(Some(&target.database));
        }
        let mut conn = mysql::Conn::new(options)?;
        conn.query_drop("SET NAMES utf8mb4")?;
        conn.query_drop("SET SESSION sql_mode = REPLACE(@@sql_mode, 'NO_BACKSLASH_ESCAPES', '')")?;
        Ok(Conn::My(conn, target.clone()))
    }

    pub fn dialect(&self) -> Dialect {
        match self {
            Conn::My(..) => Dialect::MySql,
            Conn::Pg(_) => Dialect::Postgres,
            Conn::Lite(_) => Dialect::Sqlite,
        }
    }

    pub fn canceller(&self) -> Canceller {
        match self {
            Conn::My(c, target) => Canceller::My(target.clone(), c.connection_id()),
            Conn::Pg(c) => Canceller::Pg(c.client.cancel_token()),
            Conn::Lite(c) => Canceller::Lite(c.get_interrupt_handle()),
        }
    }

    /// Run SQL as typed; several statements give several grids.
    pub fn query(&mut self, sql: &str, cap: usize) -> Result<Vec<Grid>> {
        let started = Instant::now();
        let mut grids = Vec::new();
        match self {
            Conn::My(conn, _) => {
                let mut result = conn.query_iter(sql)?;
                while let Some(mut set) = result.iter() {
                    let mut grid = Grid {
                        columns: set.columns().as_ref().iter().map(|c| c.name_str().into_owned()).collect(),
                        affected: set.affected_rows(),
                        ..Grid::default()
                    };
                    for row in set.by_ref() {
                        let row = row?;
                        if grid.rows.len() < cap {
                            grid.rows.push(row.unwrap().into_iter().map(mysql_text).collect());
                        } else {
                            grid.truncated = true;
                        }
                    }
                    grids.push(grid);
                }
            }
            Conn::Pg(pg) => pg.runtime.block_on(async {
                // Streamed, so rows past the cap are read and dropped instead of held.
                let mut messages = std::pin::pin!(pg.client.simple_query_raw(sql).await.map_err(pg_error)?);
                let mut grid = Grid::default();
                while let Some(message) = messages.try_next().await.map_err(pg_error)? {
                    match message {
                        SimpleQueryMessage::RowDescription(cols) => {
                            grid.columns = cols.iter().map(|c| c.name().to_string()).collect();
                        }
                        SimpleQueryMessage::Row(row) => {
                            if grid.rows.len() < cap {
                                grid.rows.push((0..row.len()).map(|i| row.get(i).map(str::to_string)).collect());
                            } else {
                                grid.truncated = true;
                            }
                        }
                        SimpleQueryMessage::CommandComplete(n) => {
                            grid.affected = n;
                            grids.push(std::mem::take(&mut grid));
                        }
                        _ => {}
                    }
                }
                anyhow::Ok(())
            })?,
            Conn::Lite(_) => {}
        }
        if let Conn::Lite(conn) = self {
            grids = lite::query(conn, sql, cap)?;
        }
        let ms = started.elapsed().as_millis() as u64;
        for grid in &mut grids {
            grid.ms = ms;
        }
        Ok(grids)
    }

    fn select(&mut self, sql: &str) -> Result<Vec<Vec<Option<String>>>> {
        Ok(self.query(sql, usize::MAX)?.into_iter().next().map(|g| g.rows).unwrap_or_default())
    }

    pub fn databases(&mut self) -> Result<Vec<String>> {
        let sql = match self.dialect() {
            Dialect::MySql => "SHOW DATABASES",
            Dialect::Postgres => "SELECT datname FROM pg_database WHERE NOT datistemplate ORDER BY datname",
            Dialect::Sqlite => "SELECT name FROM pragma_database_list",
        };
        Ok(self.select(sql)?.iter().map(|r| text(r, 0)).collect())
    }

    /// Tables and views of the database (MySQL) or of the connected database (PostgreSQL).
    pub fn tables(&mut self, database: &str) -> Result<Vec<TableInfo>> {
        let sql = match self.dialect() {
            Dialect::MySql => format!(
                "SELECT TABLE_SCHEMA, TABLE_NAME, TABLE_TYPE LIKE '%VIEW%', COALESCE(TABLE_ROWS,0), \
                 COALESCE(DATA_LENGTH+INDEX_LENGTH,0) FROM information_schema.TABLES WHERE TABLE_SCHEMA = {} \
                 ORDER BY TABLE_NAME",
                Dialect::MySql.literal(database)
            ),
            Dialect::Postgres => "SELECT n.nspname, c.relname, (c.relkind IN ('v','m'))::int, \
                 GREATEST(c.reltuples,0)::bigint, pg_total_relation_size(c.oid) FROM pg_class c \
                 JOIN pg_namespace n ON n.oid = c.relnamespace WHERE c.relkind IN ('r','p','v','m','f') \
                 AND n.nspname NOT IN ('pg_catalog','information_schema') AND n.nspname NOT LIKE 'pg\\_toast%' \
                 ORDER BY 1, 2"
                .to_string(),
            // SQLite keeps no row estimate or table size.
            Dialect::Sqlite => {
                "SELECT '', name, type = 'view', 0, 0 FROM sqlite_master WHERE type IN ('table', 'view') \
                 AND name NOT LIKE 'sqlite!_%' ESCAPE '!' ORDER BY name"
                    .to_string()
            }
        };
        Ok(self
            .select(&sql)?
            .iter()
            .map(|r| TableInfo {
                schema: text(r, 0),
                name: text(r, 1),
                view: text(r, 2) == "1",
                rows: text(r, 3).parse().unwrap_or(0),
                bytes: text(r, 4).parse().unwrap_or(0),
            })
            .collect())
    }

    pub fn table(&mut self, schema: &str, name: &str) -> Result<TableMeta> {
        let d = self.dialect();
        let (s, n) = (d.literal(schema), d.literal(name));
        let reg = format!("{}::regclass", d.literal(&d.table(schema, name)));
        let columns_sql = match d {
            Dialect::MySql => format!(
                "SELECT COLUMN_NAME, COLUMN_TYPE, IS_NULLABLE = 'YES', COLUMN_DEFAULT, EXTRA, COLUMN_COMMENT, COLLATION_NAME \
                 FROM information_schema.COLUMNS WHERE TABLE_SCHEMA = {s} AND TABLE_NAME = {n} ORDER BY ORDINAL_POSITION"
            ),
            Dialect::Postgres => format!(
                "SELECT a.attname, format_type(a.atttypid, a.atttypmod), (NOT a.attnotnull)::int, \
                 pg_get_expr(d.adbin, d.adrelid), CASE WHEN a.attidentity <> '' THEN 'identity' ELSE '' END, \
                 col_description(a.attrelid, a.attnum) FROM pg_attribute a \
                 LEFT JOIN pg_attrdef d ON d.adrelid = a.attrelid AND d.adnum = a.attnum \
                 WHERE a.attrelid = {reg} AND a.attnum > 0 AND NOT a.attisdropped ORDER BY a.attnum"
            ),
            Dialect::Sqlite => format!("SELECT name, type, \"notnull\" = 0 AND pk = 0, dflt_value, '', '' FROM pragma_table_info({n})"),
        };
        let columns: Vec<Column> = self
            .select(&columns_sql)?
            .iter()
            .map(|r| Column {
                name: text(r, 0),
                binary: is_binary(&text(r, 1)),
                kind: text(r, 1),
                nullable: text(r, 2) == "1",
                default: r.get(3).cloned().flatten(),
                extra: text(r, 4),
                comment: text(r, 5),
                collation: text(r, 6),
            })
            .collect();
        if columns.is_empty() {
            bail!("the table no longer exists");
        }

        let index_sql = match d {
            Dialect::MySql => format!(
                "SELECT INDEX_NAME, COLUMN_NAME, NON_UNIQUE = 0, INDEX_NAME = 'PRIMARY' FROM information_schema.STATISTICS \
                 WHERE TABLE_SCHEMA = {s} AND TABLE_NAME = {n} ORDER BY INDEX_NAME, SEQ_IN_INDEX"
            ),
            // Partial and expression indexes cannot identify a row.
            Dialect::Postgres => format!(
                "SELECT i.relname, a.attname, ix.indisunique::int, ix.indisprimary::int FROM pg_index ix \
                 JOIN pg_class i ON i.oid = ix.indexrelid \
                 JOIN LATERAL unnest(ix.indkey) WITH ORDINALITY k(attnum, ord) ON true \
                 JOIN pg_attribute a ON a.attrelid = ix.indrelid AND a.attnum = k.attnum \
                 WHERE ix.indrelid = {reg} AND ix.indpred IS NULL AND ix.indexprs IS NULL ORDER BY i.relname, k.ord"
            ),
            // An integer primary key has no index of its own, so the key comes from the columns.
            Dialect::Sqlite => format!(
                "SELECT 'PRIMARY' AS i, name, 1, 1, pk AS ord FROM pragma_table_info({n}) WHERE pk > 0 UNION ALL \
                 SELECT l.name, c.name, l.\"unique\", 0, c.seqno FROM pragma_index_list({n}) l JOIN pragma_index_info(l.name) c \
                 WHERE l.origin <> 'pk' AND l.partial = 0 ORDER BY i, ord"
            ),
        };
        let mut indexes: Vec<Index> = Vec::new();
        let mut broken: Vec<String> = Vec::new();
        for r in self.select(&index_sql)? {
            let index = text(&r, 0);
            let Some(column) = r[1].clone() else {
                broken.push(index);
                continue;
            };
            match indexes.iter_mut().find(|i| i.name == index) {
                Some(i) => i.columns.push(column),
                None => indexes.push(Index {
                    name: index,
                    columns: vec![column],
                    unique: text(&r, 2) == "1",
                    primary: text(&r, 3) == "1",
                }),
            }
        }
        indexes.retain(|i| !broken.contains(&i.name));

        let fk_sql = match d {
            Dialect::MySql => format!(
                "SELECT k.CONSTRAINT_NAME, k.COLUMN_NAME, k.REFERENCED_TABLE_SCHEMA, k.REFERENCED_TABLE_NAME, \
                 k.REFERENCED_COLUMN_NAME, r.DELETE_RULE, r.UPDATE_RULE FROM information_schema.KEY_COLUMN_USAGE k \
                 JOIN information_schema.REFERENTIAL_CONSTRAINTS r ON r.CONSTRAINT_SCHEMA = k.CONSTRAINT_SCHEMA \
                 AND r.CONSTRAINT_NAME = k.CONSTRAINT_NAME AND r.TABLE_NAME = k.TABLE_NAME \
                 WHERE k.TABLE_SCHEMA = {s} AND k.TABLE_NAME = {n} AND k.REFERENCED_TABLE_NAME IS NOT NULL \
                 ORDER BY k.CONSTRAINT_NAME, k.ORDINAL_POSITION"
            ),
            Dialect::Postgres => {
                let rule = |c: &str| {
                    format!("CASE {c} WHEN 'c' THEN 'CASCADE' WHEN 'n' THEN 'SET NULL' WHEN 'r' THEN 'RESTRICT' WHEN 'd' THEN 'SET DEFAULT' ELSE 'NO ACTION' END")
                };
                format!(
                    "SELECT con.conname, a.attname, fn.nspname, fc.relname, fa.attname, {}, {} FROM pg_constraint con \
                     JOIN LATERAL unnest(con.conkey, con.confkey) WITH ORDINALITY k(src, dst, ord) ON true \
                     JOIN pg_attribute a ON a.attrelid = con.conrelid AND a.attnum = k.src \
                     JOIN pg_class fc ON fc.oid = con.confrelid JOIN pg_namespace fn ON fn.oid = fc.relnamespace \
                     JOIN pg_attribute fa ON fa.attrelid = con.confrelid AND fa.attnum = k.dst \
                     WHERE con.contype = 'f' AND con.conrelid = {reg} ORDER BY con.conname, k.ord",
                    rule("con.confdeltype"),
                    rule("con.confupdtype")
                )
            }
            Dialect::Sqlite => format!(
                "SELECT 'fk' || id, \"from\", '', \"table\", COALESCE(\"to\", ''), on_delete, on_update FROM pragma_foreign_key_list({n}) ORDER BY id, seq"
            ),
        };
        let mut foreign_keys: Vec<ForeignKey> = Vec::new();
        for r in self.select(&fk_sql)? {
            let name = text(&r, 0);
            match foreign_keys.iter_mut().find(|f| f.name == name) {
                Some(f) => {
                    f.columns.push(text(&r, 1));
                    f.ref_columns.push(text(&r, 4));
                }
                None => foreign_keys.push(ForeignKey {
                    name,
                    columns: vec![text(&r, 1)],
                    ref_schema: text(&r, 2),
                    ref_table: text(&r, 3),
                    ref_columns: vec![text(&r, 4)],
                    on_delete: text(&r, 5),
                    on_update: text(&r, 6),
                }),
            }
        }

        let transactional = match d {
            Dialect::MySql => {
                let rows = self.select(&format!(
                    "SELECT ENGINE FROM information_schema.TABLES WHERE TABLE_SCHEMA = {s} AND TABLE_NAME = {n}"
                ))?;
                rows.first().is_none_or(|r| matches!(text(r, 0).to_ascii_lowercase().as_str(), "innodb" | ""))
            }
            Dialect::Postgres | Dialect::Sqlite => true,
        };
        let key = edit::row_key(&columns, &indexes);
        Ok(TableMeta { columns, indexes, foreign_keys, key, transactional })
    }

    fn where_clause(&self, filters: &[Filter]) -> Result<String> {
        let d = self.dialect();
        let mut parts = Vec::new();
        for f in filters {
            let col = d.ident(&f.column);
            let like = |before: &str, after: &str| {
                let escaped = f.value.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_");
                let pattern = d.literal(&format!("{before}{escaped}{after}"));
                match d {
                    Dialect::MySql => format!("{col} LIKE {pattern}"),
                    Dialect::Postgres => format!("{col}::text ILIKE {pattern}"),
                    Dialect::Sqlite => format!("{col} LIKE {pattern} ESCAPE '\\'"),
                }
            };
            let compare = |op: &str| format!("{col} {op} {}", d.literal(&f.value));
            parts.push(match f.op.as_str() {
                "eq" => compare("="),
                "ne" => compare("<>"),
                "lt" => compare("<"),
                "le" => compare("<="),
                "gt" => compare(">"),
                "ge" => compare(">="),
                "contains" => like("%", "%"),
                "starts" => like("", "%"),
                "null" => format!("{col} IS NULL"),
                "notnull" => format!("{col} IS NOT NULL"),
                other => bail!("unknown filter {other}"),
            });
        }
        Ok(if parts.is_empty() { String::new() } else { format!(" WHERE {}", parts.join(" AND ")) })
    }

    pub fn rows(&mut self, schema: &str, name: &str, page: &Page) -> Result<Grid> {
        let d = self.dialect();
        let meta = self.table(schema, name)?;
        let mut sql = format!("SELECT * FROM {}{}", d.table(schema, name), self.where_clause(&page.filters)?);
        let direction = if page.desc { " DESC" } else { "" };
        if !page.sort.is_empty() {
            sql += &format!(" ORDER BY {}{direction}", d.ident(&page.sort));
        } else if !meta.key.is_empty() {
            // A stable order, so paging neither repeats nor skips rows.
            let key: Vec<String> = meta.key.iter().map(|k| d.ident(k)).collect();
            sql += &format!(" ORDER BY {}", key.join(", "));
        }
        let limit = page.limit.clamp(1, 5000);
        sql += &format!(" LIMIT {limit} OFFSET {}", page.offset);
        let mut grid = self.query(&sql, limit as usize)?.into_iter().next().unwrap_or_default();
        if grid.columns.is_empty() {
            grid.columns = meta.columns.iter().map(|c| c.name.clone()).collect();
        }
        Ok(grid)
    }

    pub fn count(&mut self, schema: &str, name: &str, filters: &[Filter]) -> Result<u64> {
        let sql = format!("SELECT COUNT(*) FROM {}{}", self.dialect().table(schema, name), self.where_clause(filters)?);
        let rows = self.select(&sql)?;
        text(rows.first().context("no count")?, 0).parse().context("no count")
    }

    /// A database file has no server behind it.
    fn server_only(&self) -> Result<()> {
        if self.dialect() == Dialect::Sqlite {
            bail!("SQLite has no server settings, users or processes");
        }
        Ok(())
    }

    pub fn variables(&mut self) -> Result<Vec<Variable>> {
        self.server_only()?;
        let sql = match self.dialect() {
            Dialect::MySql => "SHOW GLOBAL VARIABLES",
            Dialect::Postgres => {
                "SELECT name, COALESCE(setting,'') || COALESCE(' ' || unit, ''), category, short_desc FROM pg_settings ORDER BY name"
            }
            Dialect::Sqlite => unreachable!(),
        };
        Ok(self
            .select(sql)?
            .iter()
            .map(|r| Variable { name: text(r, 0), value: text(r, 1), category: text(r, 2), help: text(r, 3) })
            .collect())
    }

    pub fn processes(&mut self) -> Result<Grid> {
        self.server_only()?;
        let sql = match self.dialect() {
            Dialect::MySql => "SHOW FULL PROCESSLIST",
            Dialect::Postgres => {
                "SELECT pid, usename, datname, state, query_start, left(query, 400) AS query FROM pg_stat_activity WHERE datname IS NOT NULL ORDER BY pid"
            }
            Dialect::Sqlite => unreachable!(),
        };
        Ok(self.query(sql, 500)?.into_iter().next().unwrap_or_default())
    }

    pub fn users(&mut self) -> Result<Grid> {
        self.server_only()?;
        let sql = match self.dialect() {
            Dialect::MySql => "SELECT User AS user, Host AS host, plugin FROM mysql.user ORDER BY User, Host",
            Dialect::Postgres => {
                "SELECT rolname AS user, rolsuper AS superuser, rolcreatedb AS create_db, rolcanlogin AS login FROM pg_roles WHERE rolname NOT LIKE 'pg\\_%' ORDER BY rolname"
            }
            Dialect::Sqlite => unreachable!(),
        };
        Ok(self.query(sql, 1000)?.into_iter().next().unwrap_or_default())
    }

    pub fn grants(&mut self, user: &str, host: &str) -> Result<Vec<String>> {
        self.server_only()?;
        let d = self.dialect();
        let sql = match d {
            Dialect::MySql => format!("SHOW GRANTS FOR {}@{}", d.literal(user), d.literal(host)),
            Dialect::Postgres => format!(
                "SELECT DISTINCT privilege_type || ' on ' || table_schema || '.' || table_name FROM information_schema.role_table_grants WHERE grantee = {} ORDER BY 1 LIMIT 500",
                d.literal(user)
            ),
            Dialect::Sqlite => unreachable!(),
        };
        Ok(self.select(&sql)?.iter().map(|r| text(r, 0)).collect())
    }

    /// The statement that recreates a table (MySQL) or view.
    pub fn definition(&mut self, schema: &str, name: &str) -> Result<String> {
        let d = self.dialect();
        match d {
            Dialect::Sqlite => {
                let rows = self.select(&format!("SELECT sql FROM sqlite_master WHERE name = {}", d.literal(name)))?;
                Ok(text(rows.first().context("not found")?, 0) + ";")
            }
            Dialect::MySql => {
                let rows = self.select(&format!("SHOW CREATE TABLE {}", d.table(schema, name)))?;
                Ok(text(rows.first().context("not found")?, 1) + ";")
            }
            Dialect::Postgres => {
                let meta = self.table(schema, name)?;
                let kind = self.select(&format!(
                    "SELECT pg_get_viewdef(oid, true) FROM pg_class WHERE oid = {}::regclass AND relkind IN ('v','m')",
                    d.literal(&d.table(schema, name))
                ))?;
                if let Some(view) = kind.first() {
                    return Ok(format!("CREATE VIEW {} AS\n{}", d.table(schema, name), text(view, 0)));
                }
                let mut lines: Vec<String> = meta
                    .columns
                    .iter()
                    .map(|c| {
                        let mut line = format!("  {} {}", d.ident(&c.name), c.kind);
                        if !c.nullable {
                            line += " NOT NULL";
                        }
                        if c.extra == "identity" {
                            line += " GENERATED BY DEFAULT AS IDENTITY";
                        } else if let Some(def) = &c.default {
                            line += &format!(" DEFAULT {def}");
                        }
                        line
                    })
                    .collect();
                let constraints = self.select(&format!(
                    "SELECT conname, pg_get_constraintdef(oid) FROM pg_constraint WHERE conrelid = {}::regclass AND contype IN ('p','u','f','c') ORDER BY contype DESC, conname",
                    d.literal(&d.table(schema, name))
                ))?;
                lines.extend(
                    constraints.iter().map(|r| format!("  CONSTRAINT {} {}", d.ident(&text(r, 0)), text(r, 1))),
                );
                Ok(format!("CREATE TABLE {} (\n{}\n);", d.table(schema, name), lines.join(",\n")))
            }
        }
    }

    pub fn export_csv(&mut self, sql: &str, path: &std::path::Path) -> Result<usize> {
        let grid = self.query(sql, usize::MAX)?.into_iter().next().context("the query returned no rows")?;
        let mut writer = csv::Writer::from_path(path)?;
        writer.write_record(&grid.columns)?;
        for row in &grid.rows {
            writer.write_record(row.iter().map(|v| csv_field(v.as_deref()).into_owned()))?;
        }
        writer.flush()?;
        Ok(grid.rows.len())
    }

    /// Insert every CSV row in one transaction; the header names the columns.
    pub fn import_csv(&mut self, schema: &str, name: &str, path: &std::path::Path) -> Result<usize> {
        let meta = self.table(schema, name)?;
        let mut reader = csv::Reader::from_path(path)?;
        let headers: Vec<String> = reader.headers()?.iter().map(str::to_string).collect();
        if let Some(unknown) = headers.iter().find(|h| !meta.columns.iter().any(|c| &c.name == *h)) {
            bail!("the table has no column called {unknown}");
        }
        let mut changes = Vec::new();
        for record in reader.records() {
            let record = record?;
            changes.push(Change::insert(headers.iter().zip(record.iter()).filter_map(|(h, v)| {
                let column = meta.columns.iter().find(|c| &c.name == h)?;
                // An empty field is empty text in a text column; elsewhere NULL where allowed, else the default.
                if v.is_empty() && !is_text(&column.kind) {
                    return column.nullable.then(|| (h.clone(), None));
                }
                Some((h.clone(), csv_value(v)))
            })));
        }
        let count = changes.len();
        self.apply(schema, name, &changes)?;
        Ok(count)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn csv_keeps_null_empty_and_a_literal_backslash_n_apart() {
        for value in [None, Some(""), Some("N"), Some(r"\N"), Some(r"\\N"), Some(r"a\N")] {
            assert_eq!(csv_value(&csv_field(value)).as_deref(), value, "{value:?}");
        }
        assert_eq!(csv_field(None), r"\N");
    }
}
