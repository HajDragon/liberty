//! The database editor against real servers. Run with:
//! LIBERTY_TEST_ROOT=<folder> cargo test -p liberty-db --test real -- --ignored --test-threads=1

use liberty_core::{catalog, Stack};
use liberty_db::{statements, Action, Change, Conn, Page, Target};
use serde_json::{json, Value};
use std::{fs, path::PathBuf, thread, time::Duration};

const TRICKY: &str = "O'Brien \\ \"q\" ; -- ünï 漢字 😀\nsecond line";

fn from<T: serde::de::DeserializeOwned>(v: Value) -> T {
    serde_json::from_value(v).unwrap()
}

fn run(conn: &mut Conn, engine: &str, change: Value) {
    let dialect = liberty_db::Dialect::of(engine);
    for sql in statements(dialect, &from::<Action>(change)).unwrap() {
        conn.query(&sql, 1).unwrap_or_else(|e| panic!("{engine}: {e:#}\n{sql}"));
    }
}

fn target(engine: &str, port: u16, password: &str, database: &str) -> Target {
    Target {
        engine: engine.into(),
        port,
        user: if engine == "postgres" { "postgres" } else { "root" }.into(),
        password: password.into(),
        database: database.into(),
    }
}

fn editor(engine: &str, version: &str) {
    let root = PathBuf::from(std::env::var("LIBERTY_TEST_ROOT").expect("set LIBERTY_TEST_ROOT"));
    let stack = Stack::open(root.clone()).unwrap();
    let package = catalog::packages().into_iter().find(|p| p.service == engine && p.version == version).unwrap();
    catalog::install(&stack.root, &package, &|_, _| {}).unwrap();
    let port = if engine == "postgres" { 15432 } else { 13306 };
    stack
        .update(|s| {
            let server = s.server_mut(engine).unwrap();
            server.port = port;
            server.enabled = true;
            server.password = String::new();
        })
        .unwrap();
    stack.start(engine).unwrap();
    // MariaDB steps up one port when MySQL is enabled with the same number.
    let port = stack.settings().port(engine);
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| exercise(&stack, engine, port)));
    stack.stop(engine, false).unwrap();
    result.unwrap();
}

fn exercise(stack: &Stack, engine: &str, port: u16) {
    let pg = engine == "postgres";
    let database = "editor_test";
    let schema = if pg { "public" } else { database };
    let mut admin = Conn::open(&target(engine, port, "", "")).unwrap();
    if admin.databases().unwrap().iter().any(|d| d == database) {
        run(&mut admin, engine, json!({"action":"drop_database","name":database}));
    }
    run(&mut admin, engine, json!({"action":"create_database","name":database}));
    assert!(admin.databases().unwrap().iter().any(|d| d == database));
    let mut db = Conn::open(&target(engine, port, "", database)).unwrap();

    // ---------- structure ----------
    let id = json!({"name":"id","kind":if pg {"bigint"} else {"bigint unsigned"},"nullable":false,"default":"","auto":true,"primary":true});
    let col = |name: &str, kind: &str, nullable: bool, default: &str| json!({"name":name,"kind":kind,"nullable":nullable,"default":default,"auto":false,"primary":false});
    run(
        &mut db,
        engine,
        json!({"action":"create_table","schema":schema,"name":"people","columns":[id, col("name","varchar(200)",false,""), col("note","text",true,""), col("active",if pg {"boolean"} else {"tinyint(1)"},false,if pg {"true"} else {"1"})]}),
    );
    run(
        &mut db,
        engine,
        json!({"action":"create_table","schema":schema,"name":"pets","columns":[id, col("owner_id",if pg {"bigint"} else {"bigint unsigned"},false,""), col("pet","varchar(50)",true,"")]}),
    );
    run(
        &mut db,
        engine,
        json!({"action":"add_column","schema":schema,"name":"people","column":col("born","date",true,"")}),
    );
    run(
        &mut db,
        engine,
        json!({"action":"add_column","schema":schema,"name":"people","column":col("scratch","int",true,"")}),
    );
    run(
        &mut db,
        engine,
        json!({"action":"change_column","schema":schema,"name":"people","from":col("scratch","integer",true,""),"column":col("score","bigint",false,"7")}),
    );
    run(
        &mut db,
        engine,
        json!({"action":"add_index","schema":schema,"name":"people","index":"people_name","columns":["name"],"unique":true}),
    );
    run(
        &mut db,
        engine,
        json!({"action":"add_foreign_key","schema":schema,"name":"pets","constraint":"fk_pet_owner","columns":["owner_id"],"ref_schema":schema,"ref_table":"people","ref_columns":["id"],"on_delete":"CASCADE","on_update":"NO ACTION"}),
    );

    let tables = db.tables(database).unwrap();
    assert_eq!(tables.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(), ["people", "pets"], "{engine}");
    let meta = db.table(schema, "people").unwrap();
    assert_eq!(meta.key, ["id"]);
    assert!(meta.columns.iter().any(|c| c.name == "score" && !c.nullable));
    assert!(meta.indexes.iter().any(|i| i.name == "people_name" && i.unique));
    let fk = &db.table(schema, "pets").unwrap().foreign_keys[0];
    assert_eq!((fk.ref_table.as_str(), fk.on_delete.as_str()), ("people", "CASCADE"));
    assert!(db.definition(schema, "people").unwrap().contains("CREATE TABLE"));

    // ---------- rows ----------
    let insert = |name: &str, note: Value| {
        from::<Change>(json!({"op":"insert","values":{"name":name,"note":note,"born":"2001-02-03"}}))
    };
    let inserts = [insert("alice", json!(TRICKY)), insert("bob", Value::Null), insert("100%_x", json!(""))];
    assert!(db.preview(schema, "people", &inserts).unwrap()[0].starts_with("INSERT INTO"));
    db.apply(schema, "people", &inserts).unwrap();
    let all = db.rows(schema, "people", &from::<Page>(json!({"limit":50}))).unwrap();
    assert_eq!(all.rows.len(), 3);
    let at = |name: &str| all.columns.iter().position(|c| c == name).unwrap();
    assert_eq!(all.rows[0][at("note")].as_deref(), Some(TRICKY), "{engine} text round trip");
    assert_eq!(all.rows[1][at("note")], None);
    assert_eq!(all.rows[2][at("note")].as_deref(), Some(""));
    assert_eq!(all.rows[0][at("born")].as_deref(), Some("2001-02-03"));
    let alice = all.rows[0][at("id")].clone().unwrap();

    // Filters treat % and _ as ordinary characters.
    let filtered = |db: &mut Conn, op: &str, value: &str| {
        db.count(schema, "people", &from::<Vec<liberty_db::Filter>>(json!([{"column":"name","op":op,"value":value}])))
            .unwrap()
    };
    assert_eq!(filtered(&mut db, "contains", "%_"), 1);
    assert_eq!(filtered(&mut db, "eq", "bob"), 1);
    assert_eq!(filtered(&mut db, "starts", "ali"), 1);
    let sorted = db.rows(schema, "people", &from::<Page>(json!({"limit":1,"sort":"name","desc":true}))).unwrap();
    assert_eq!(sorted.rows[0][at("name")].as_deref(), Some("bob"));

    // Saving the same value again still counts as one matched row.
    let same = from::<Change>(json!({"op":"update","key":{"id":alice},"values":{"name":"alice"}}));
    db.apply(schema, "people", &[same]).unwrap();

    // One change that matches nothing rolls back the whole batch.
    let good = from::<Change>(json!({"op":"update","key":{"id":alice},"values":{"name":"changed"}}));
    let ghost = from::<Change>(json!({"op":"delete","key":{"id":"999999"}}));
    assert!(db.apply(schema, "people", &[good, ghost]).is_err());
    assert_eq!(filtered(&mut db, "eq", "changed"), 0, "{engine} did not roll back");

    let update = from::<Change>(
        json!({"op":"update","key":{"id":alice},"values":{"note":null,"active":if pg {"false"} else {"0"},"score":"12"}}),
    );
    let bob = all.rows[1][at("id")].clone().unwrap();
    db.apply(schema, "people", &[update, from::<Change>(json!({"op":"delete","key":{"id":bob}}))]).unwrap();
    assert_eq!(db.count(schema, "people", &[]).unwrap(), 2);

    // ---------- SQL, CSV, backup ----------
    let grids = db.query("SELECT 1 AS a; SELECT 2 AS b", 10).unwrap();
    assert_eq!(grids.len(), 2, "{engine}");
    assert!(db.query("SELECT * FROM nowhere", 10).is_err());
    assert!(db.query("SELECT name FROM people", 1).unwrap()[0].truncated);

    let csv = stack.root.backups().join(format!("{engine}-test.csv"));
    assert_eq!(db.export_csv("SELECT name, note FROM people", &csv).unwrap(), 2);
    db.query("DELETE FROM people", 1).unwrap();
    assert_eq!(db.import_csv(schema, "people", &csv).unwrap(), 2);
    assert_eq!(db.count(schema, "people", &[]).unwrap(), 2);
    // alice's note is NULL and the other is empty text; both survive the round trip.
    let notes = db.query("SELECT note FROM people ORDER BY name", 10).unwrap().remove(0).rows;
    assert_eq!(notes, [[Some(String::new())], [None]], "{engine} CSV");
    fs::remove_file(&csv).unwrap();

    let backup = stack.backup(engine, database).unwrap_or_else(|e| panic!("{e:#}"));
    db.query("DROP TABLE pets", 1).unwrap();
    db.query("DROP TABLE people", 1).unwrap();
    stack.restore(engine, database, &backup).unwrap_or_else(|e| panic!("{e:#}"));
    assert_eq!(db.count(schema, "people", &[]).unwrap(), 2, "{engine} restore");
    fs::remove_file(&backup).unwrap();

    // Rows past the cap are dropped as they arrive.
    if pg {
        let big = db.query("SELECT generate_series(1, 2000000)", 5).unwrap().remove(0);
        assert_eq!((big.rows.len(), big.truncated, big.affected), (5, true, 2_000_000));
    } else {
        // CHANGE rewrites the column; what the form does not show must survive it.
        db.query(
            "CREATE TABLE stamps (id int primary key, code varchar(9) CHARACTER SET utf8mb4 COLLATE utf8mb4_bin              COMMENT 'it''s a code', at timestamp(3) NOT NULL DEFAULT CURRENT_TIMESTAMP(3) ON UPDATE CURRENT_TIMESTAMP(3))",
            1,
        )
        .unwrap();
        for old in db.table(schema, "stamps").unwrap().columns.into_iter().filter(|c| c.name != "id") {
            let default = old.default.clone().unwrap_or_default();
            let form =
                json!({"name":format!("{}2", old.name),"kind":old.kind,"nullable":old.nullable,"default":default});
            let mut from = form.clone();
            from["name"] = json!(old.name);
            from["comment"] = json!(old.comment);
            from["collation"] = json!(old.collation);
            from["extra"] = json!(old.extra);
            run(
                &mut db,
                engine,
                json!({"action":"change_column","schema":schema,"name":"stamps","from":from,"column":form}),
            );
        }
        let after = db.table(schema, "stamps").unwrap().columns;
        assert_eq!(
            (after[1].comment.as_str(), after[1].collation.as_str()),
            ("it's a code", "utf8mb4_bin"),
            "{engine}"
        );
        assert!(
            after[2].extra.to_lowercase().contains("on update current_timestamp(3)"),
            "{engine}: {}",
            after[2].extra
        );
        db.query("DROP TABLE stamps", 1).unwrap();
    }

    // A long statement can be cancelled from another thread.
    let canceller = db.canceller();
    let killer = thread::spawn(move || {
        thread::sleep(Duration::from_millis(500));
        canceller.cancel().unwrap();
    });
    let started = std::time::Instant::now();
    let _ = db.query(if pg { "SELECT pg_sleep(20)" } else { "SELECT SLEEP(20)" }, 1);
    killer.join().unwrap();
    assert!(started.elapsed() < Duration::from_secs(10), "{engine} cancel");

    // ---------- server ----------
    assert!(admin.variables().unwrap().iter().any(|v| v.name == "max_connections"));
    assert!(!admin.processes().unwrap().rows.is_empty());
    let user = "editor_user";
    let _ = admin.query(if pg { "DROP ROLE editor_user" } else { "DROP USER 'editor_user'@'localhost'" }, 1);
    run(&mut admin, engine, json!({"action":"create_user","user":user,"host":"localhost","password":"p'w\\d"}));
    assert!(admin.users().unwrap().rows.iter().any(|r| r[0].as_deref() == Some(user)));
    run(&mut admin, engine, json!({"action":"grant","user":user,"host":"localhost","database":database}));
    admin.grants(user, "localhost").unwrap();
    run(&mut admin, engine, json!({"action":"revoke","user":user,"host":"localhost","database":database}));
    run(&mut admin, engine, json!({"action":"set_password","user":user,"host":"localhost","password":"next"}));
    run(&mut admin, engine, json!({"action":"drop_user","user":user,"host":"localhost"}));

    // The administrator password is enforced once set, and can be cleared again.
    let root_user = if pg { "postgres" } else { "root" };
    run(&mut admin, engine, json!({"action":"set_password","user":root_user,"host":"localhost","password":"s3cret"}));
    if pg {
        stack.set_postgres_auth(true).unwrap();
        thread::sleep(Duration::from_millis(500));
    }
    assert!(Conn::open(&target(engine, port, "wrong", "")).is_err(), "{engine} accepted a wrong password");
    let mut again = Conn::open(&target(engine, port, "s3cret", "")).unwrap();
    run(&mut again, engine, json!({"action":"set_password","user":root_user,"host":"localhost","password":""}));
    if pg {
        stack.set_postgres_auth(false).unwrap();
        thread::sleep(Duration::from_millis(500));
    }
    drop(Conn::open(&target(engine, port, "", "")).unwrap());

    // A password set while the server runs must not stop Liberty from stopping it.
    drop((admin, db));
    let mut admin = Conn::open(&target(engine, port, "", "")).unwrap();
    run(&mut admin, engine, json!({"action":"set_password","user":root_user,"host":"localhost","password":"s3cret"}));
    drop(admin);
    let stored = liberty_core::util::protect("s3cret").unwrap();
    stack.update(|s| s.server_mut(engine).unwrap().password = stored).unwrap();
    if pg {
        stack.set_postgres_auth(true).unwrap();
    }
    stack.restart(engine).unwrap_or_else(|e| panic!("{engine} restart with a password: {e:#}"));
    stack
        .apply(engine, |s| {
            s.server_mut(engine).unwrap().values.insert("max_connections".into(), "88".into());
        })
        .unwrap_or_else(|e| panic!("{engine} config save with a password: {e:#}"));
    let mut admin = Conn::open(&target(engine, port, "s3cret", "")).unwrap();
    run(&mut admin, engine, json!({"action":"set_password","user":root_user,"host":"localhost","password":""}));
    if pg {
        stack.set_postgres_auth(false).unwrap();
    }
    stack.update(|s| s.server_mut(engine).unwrap().password = String::new()).unwrap();
    stack.restart(engine).unwrap_or_else(|e| panic!("{engine} restart without a password: {e:#}"));
    let mut admin = Conn::open(&target(engine, port, "", "")).unwrap();
    let mut db = Conn::open(&target(engine, port, "", database)).unwrap();

    // ---------- cleanup ----------
    run(
        &mut db,
        engine,
        json!({"action":"drop_foreign_key","schema":schema,"name":"pets","constraint":"fk_pet_owner"}),
    );
    run(
        &mut db,
        engine,
        json!({"action":"drop_index","schema":schema,"name":"people","index":"people_name","primary":false}),
    );
    run(&mut db, engine, json!({"action":"drop_column","schema":schema,"name":"people","column":"born"}));
    run(&mut db, engine, json!({"action":"rename_table","schema":schema,"name":"pets","to":"animals"}));
    run(&mut db, engine, json!({"action":"truncate_table","schema":schema,"name":"animals"}));
    run(&mut db, engine, json!({"action":"drop_table","schema":schema,"name":"animals","view":false}));
    drop(db);
    run(&mut admin, engine, json!({"action":"drop_database","name":database}));
}

#[test]
#[ignore]
fn mysql_editor() {
    editor("mysql", "8.4.13");
}

#[test]
#[ignore]
fn mariadb_editor() {
    editor("mariadb", "11.8.10");
}

#[test]
#[ignore]
fn postgres_editor() {
    editor("postgres", "18.7-3");
}

/// The calls behind "Copy to…": back up on one server, create and restore on the other.
#[test]
#[ignore]
fn copy_between_mysql_and_mariadb() {
    let root = PathBuf::from(std::env::var("LIBERTY_TEST_ROOT").expect("set LIBERTY_TEST_ROOT"));
    let stack = Stack::open(root).unwrap();
    stack
        .update(|s| {
            for id in ["mysql", "mariadb"] {
                let server = s.server_mut(id).unwrap();
                server.port = 13306;
                server.enabled = true;
                server.password = String::new();
            }
        })
        .unwrap();
    stack.start("mysql").unwrap();
    stack.start("mariadb").unwrap();
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        for (from, to) in [("mysql", "mariadb"), ("mariadb", "mysql")] {
            let database = format!("copy_from_{from}");
            let open =
                |engine: &str, db: &str| Conn::open(&target(engine, stack.settings().port(engine), "", db)).unwrap();
            for engine in [from, to] {
                open(engine, "").query(&format!("DROP DATABASE IF EXISTS {database}"), 1).unwrap();
            }
            run(&mut open(from, ""), from, json!({"action":"create_database","name":database}));
            let mut source = open(from, &database);
            source.query("CREATE TABLE t (id int primary key, v varchar(100), j json, at datetime default current_timestamp)", 1).unwrap();
            source.query("INSERT INTO t (id, v, j) VALUES (1, 'ünï 漢字 😀', '{\"a\":1}')", 1).unwrap();
            let file = stack.backup(from, &database).unwrap();
            run(&mut open(to, ""), to, json!({"action":"create_database","name":database}));
            stack.restore_across(to, &database, &file).unwrap_or_else(|e| panic!("{from} -> {to}: {e:#}"));
            let copied = open(to, &database).query("SELECT v FROM t", 5).unwrap();
            assert_eq!(copied[0].rows[0][0].as_deref(), Some("ünï 漢字 😀"));
            for engine in [from, to] {
                open(engine, "").query(&format!("DROP DATABASE {database}"), 1).unwrap();
            }
            fs::remove_file(file).unwrap();
        }
    }));
    stack.stop("mariadb", false).unwrap();
    stack.stop("mysql", false).unwrap();
    result.unwrap();
}
