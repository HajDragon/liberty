//! Row editing: parameterised statements, one row each, all or nothing.

use crate::{pg_error, Column, Conn, Dialect, Index};
use anyhow::{bail, Context, Result};
use mysql::prelude::Queryable;
use serde::Deserialize;
use std::collections::BTreeMap;

type Cells = BTreeMap<String, Option<String>>;

#[derive(Deserialize, Debug, Default)]
pub struct Change {
    /// "update", "insert" or "delete".
    pub op: String,
    /// Key columns of the row being changed.
    #[serde(default)]
    pub key: Cells,
    #[serde(default)]
    pub values: Cells,
}

impl Change {
    pub fn insert(values: impl Iterator<Item = (String, Option<String>)>) -> Change {
        Change {
            op: "insert".into(),
            key: Cells::new(),
            values: values.collect(),
        }
    }
}

/// Primary key, else a unique index with no nullable column. Binary keys cannot be matched.
pub fn row_key(columns: &[Column], indexes: &[Index]) -> Vec<String> {
    let usable = |i: &&Index| {
        i.unique
            && i.columns.iter().all(|name| {
                columns
                    .iter()
                    .any(|c| &c.name == name && !c.nullable && !c.binary)
            })
    };
    indexes
        .iter()
        .filter(usable)
        .find(|i| i.primary)
        .or_else(|| indexes.iter().find(usable))
        .map(|i| i.columns.clone())
        .unwrap_or_default()
}

struct Statement {
    sql: String,
    params: Vec<String>,
}

/// Renders one value either as a placeholder (collecting the parameter) or, for preview, inline.
fn value(
    d: Dialect,
    column: &Column,
    v: &Option<String>,
    params: &mut Vec<String>,
    preview: bool,
) -> String {
    let Some(v) = v else { return "NULL".into() };
    if preview {
        return d.literal(v);
    }
    params.push(v.clone());
    match d {
        // SQLite converts text to the column's type by itself.
        Dialect::MySql | Dialect::Sqlite => "?".into(),
        // Sent as text and converted by the server to the column's own type.
        Dialect::Postgres => format!("${}::text::{}", params.len(), column.kind),
    }
}

fn build(
    d: Dialect,
    table: &str,
    columns: &[Column],
    key: &[String],
    change: &Change,
    preview: bool,
) -> Result<Statement> {
    let column = |name: &str| -> Result<&Column> {
        let c = columns
            .iter()
            .find(|c| c.name == name)
            .with_context(|| format!("the table has no column called {name}"))?;
        if c.binary {
            bail!("{name} holds binary data and cannot be edited here");
        }
        Ok(c)
    };
    let mut params = Vec::new();
    let condition = |params: &mut Vec<String>| -> Result<String> {
        if key.is_empty() {
            bail!("this table has no primary or unique key, so rows cannot be changed safely");
        }
        let mut parts = Vec::new();
        for name in key {
            let v = change.key.get(name).with_context(|| format!("missing key value for {name}"))?;
            if v.is_none() {
                bail!("the key {name} cannot be NULL");
            }
            parts.push(format!("{} = {}", d.ident(name), value(d, column(name)?, v, params, preview)));
        }
        Ok(parts.join(" AND "))
    };
    let sql = match change.op.as_str() {
        "update" => {
            if change.values.is_empty() {
                bail!("nothing to update");
            }
            let mut sets = Vec::new();
            for (name, v) in &change.values {
                sets.push(format!("{} = {}", d.ident(name), value(d, column(name)?, v, &mut params, preview)));
            }
            let condition = condition(&mut params)?;
            format!("UPDATE {table} SET {} WHERE {condition}", sets.join(", "))
        }
        "delete" => format!("DELETE FROM {table} WHERE {}", condition(&mut params)?),
        "insert" => {
            let mut names = Vec::new();
            let mut values = Vec::new();
            for (name, v) in &change.values {
                values.push(value(d, column(name)?, v, &mut params, preview));
                names.push(d.ident(name));
            }
            if names.is_empty() {
                match d {
                    Dialect::MySql => format!("INSERT INTO {table} () VALUES ()"),
                    Dialect::Postgres | Dialect::Sqlite => format!("INSERT INTO {table} DEFAULT VALUES"),
                }
            } else {
                format!("INSERT INTO {table} ({}) VALUES ({})", names.join(", "), values.join(", "))
            }
        }
        other => bail!("unknown change {other}"),
    };
    Ok(Statement { sql, params })
}

impl Conn {
    /// The SQL that `apply` would run, for review.
    pub fn preview(&mut self, schema: &str, name: &str, changes: &[Change]) -> Result<Vec<String>> {
        let d = self.dialect();
        let meta = self.table(schema, name)?;
        changes
            .iter()
            .map(|c| Ok(build(d, &d.table(schema, name), &meta.columns, &meta.key, c, true)?.sql + ";"))
            .collect()
    }

    /// Every change must touch exactly one row, otherwise nothing is kept.
    pub fn apply(&mut self, schema: &str, name: &str, changes: &[Change]) -> Result<()> {
        let d = self.dialect();
        let meta = self.table(schema, name)?;
        let statements = changes
            .iter()
            .map(|c| build(d, &d.table(schema, name), &meta.columns, &meta.key, c, false))
            .collect::<Result<Vec<_>>>()?;
        let wrong = |n: u64, sql: &str| {
            anyhow::anyhow!("a change matched {n} rows instead of 1, so nothing was saved.\n{sql}")
        };
        match self {
            Conn::My(conn, _) => {
                let mut tx = conn.start_transaction(mysql::TxOpts::default())?;
                for s in &statements {
                    let affected = {
                        let params = if s.params.is_empty() {
                            mysql::Params::Empty
                        } else {
                            mysql::Params::Positional(s.params.iter().map(|p| p.as_str().into()).collect())
                        };
                        tx.exec_iter(&s.sql, params)?.affected_rows()
                    };
                    if affected != 1 {
                        return Err(wrong(affected, &s.sql)); // dropping tx rolls back
                    }
                }
                tx.commit()?;
            }
            Conn::Pg(client) => {
                let mut tx = client.transaction().map_err(pg_error)?;
                for s in &statements {
                    let params: Vec<&(dyn postgres::types::ToSql + Sync)> = s
                        .params
                        .iter()
                        .map(|p| p as &(dyn postgres::types::ToSql + Sync))
                        .collect();
                    let affected = tx.execute(s.sql.as_str(), &params).map_err(pg_error)?;
                    if affected != 1 {
                        return Err(wrong(affected, &s.sql));
                    }
                }
                tx.commit().map_err(pg_error)?;
            }
            Conn::Lite(conn) => {
                // Take the write lock up front instead of failing halfway while the app writes.
                let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
                for s in &statements {
                    let affected = tx.execute(&s.sql, rusqlite::params_from_iter(&s.params))? as u64;
                    if affected != 1 {
                        return Err(wrong(affected, &s.sql));
                    }
                }
                tx.commit()?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn column(name: &str, nullable: bool) -> Column {
        Column {
            name: name.into(),
            kind: "integer".into(),
            nullable,
            default: None,
            extra: String::new(),
            comment: String::new(),
            binary: false,
        }
    }

    fn index(name: &str, columns: &[&str], primary: bool) -> Index {
        Index {
            name: name.into(),
            columns: columns.iter().map(|s| s.to_string()).collect(),
            unique: true,
            primary,
        }
    }

    #[test]
    fn nullable_unique_index_is_not_a_key() {
        let columns = [column("a", true), column("b", false)];
        assert!(row_key(&columns, &[index("u", &["a"], false)]).is_empty());
        assert_eq!(row_key(&columns, &[index("u", &["a"], false), index("v", &["b"], false)]), ["b"]);
    }

    #[test]
    fn values_are_parameters_and_keyless_updates_are_refused() {
        let columns = [column("id", false), column("na\"me", true)];
        let mut change = Change {
            op: "update".into(),
            ..Change::default()
        };
        change.key.insert("id".into(), Some("1".into()));
        change.values.insert("na\"me".into(), Some("x'; DROP TABLE t; --".into()));
        let key = vec!["id".to_string()];
        let s = build(Dialect::Postgres, "t", &columns, &key, &change, false).unwrap();
        assert_eq!(s.sql, "UPDATE t SET \"na\"\"me\" = $1::text::integer WHERE \"id\" = $2::text::integer");
        assert_eq!(s.params.len(), 2);
        assert!(build(Dialect::MySql, "t", &columns, &[], &change, false).is_err());
        let shown = build(Dialect::MySql, "t", &columns, &key, &change, true).unwrap();
        assert!(shown.sql.contains(r"'x\'; DROP TABLE t; --'"));
    }
}
