//! Tests against real server programs. Run with:
//! LIBERTY_TEST_ROOT=<folder> cargo test -p liberty-core --test real -- --ignored --test-threads=1
//! Downloads are cached in <folder>/downloads. Nothing outside <folder> is touched.

use liberty_core::{catalog, config, envfile, settings::Site, util, Stack};
use std::{fs, path::PathBuf};

fn root() -> PathBuf {
    PathBuf::from(std::env::var("LIBERTY_TEST_ROOT").expect("set LIBERTY_TEST_ROOT"))
}

fn open() -> Stack {
    let stack = Stack::open(root()).unwrap();
    // Unusual ports so the tests never collide with a real installation.
    stack
        .update(|s| {
            s.nginx.port = 18080;
            s.https_port = 18443;
            s.mysql.port = 13306;
            s.mariadb.port = 13306;
            s.postgres.port = 15432;
            s.mailpit.port = 18025;
            // Off unless a test turns it on, so one test does not change what another expects.
            s.mailpit.enabled = false;
            s.redis.port = 16379;
            s.meilisearch.port = 17700;
            s.rustfs.port = 19000;
            s.redis.enabled = false;
            s.meilisearch.enabled = false;
            s.rustfs.enabled = false;
        })
        .unwrap();
    stack
}

fn install(stack: &Stack, service: &str, version: &str) {
    let package = catalog::packages()
        .into_iter()
        .find(|p| p.service == service && p.version == version)
        .unwrap_or_else(|| panic!("{service} {version} not in catalog"));
    catalog::install(&stack.root, &package, &|_, _| {}).unwrap();
}

fn curl(args: &[&str]) -> String {
    util::text(&util::command("curl").args(["-sS", "--max-time", "20"]).args(args).output().unwrap())
}

#[test]
#[ignore]
fn web_stack_serves_a_site_over_https() {
    let stack = open();
    install(&stack, "nginx", "1.30.8");
    install(&stack, "php", "8.5.13");
    install(&stack, "php", "8.4.28");
    let site = stack.root.www().join("shop/public");
    fs::create_dir_all(&site).unwrap();
    fs::write(
        site.join("index.php"),
        "<?php echo 'shop on ', PHP_MAJOR_VERSION, '.', PHP_MINOR_VERSION, ' https=', $_SERVER['HTTPS'] ?? 'no';",
    )
    .unwrap();
    fs::write(stack.root.www().join("shop/.env"), "SECRET=1").unwrap();
    stack.save_site("shop", Site::default()).unwrap();
    stack.php_set_default("8.5").unwrap();

    let errors = stack.start_all();
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        assert!(errors.iter().all(|e| e.starts_with("MySQL")), "{errors:?}");
        stack.start("php:8.5").unwrap();
        stack.start("nginx").unwrap();
        let ca = liberty_core::certs::ca_cert_path(&stack.root).display().to_string();
        let https = |path: &str| {
            curl(&[
                "--ssl-revoke-best-effort",
                "--cacert",
                &ca,
                "--resolve",
                "shop.test:18443:127.0.0.1",
                &format!("https://shop.test:18443{path}"),
            ])
        };
        assert_eq!(https("/"), "shop on 8.5 https=on");
        assert_eq!(https("/some/pretty/url"), "shop on 8.5 https=on");
        // Large response headers, as Laravel sends for preloaded assets, do not become a 502.
        fs::write(site.join("big.php"), "<?php header('Link: ' . str_repeat('a', 30000)); echo 'big';").unwrap();
        assert_eq!(https("/big.php"), "big");

        // A per-site PHP version takes effect, with both pools running.
        stack.save_site("shop", Site { php: "8.4".into(), ..Site::default() }).unwrap();
        assert_eq!(https("/"), "shop on 8.4 https=on");

        // A bad directive is rejected and the site keeps working.
        let bad =
            stack.save_site("shop", Site { php: "8.4".into(), extra: "not_a_directive on;".into(), ..Site::default() });
        assert!(bad.is_err());
        assert!(stack.write_custom("nginx", "also_wrong;\n").is_err());
        assert!(!stack.read_custom("nginx").unwrap().contains("also_wrong"));
        assert_eq!(https("/"), "shop on 8.4 https=on");

        // A menu change applies to the running server.
        stack
            .apply("nginx", |s| {
                s.nginx.values.insert("client_max_body_size".into(), "7M".into());
            })
            .unwrap();
        assert!(stack.read_generated("nginx").unwrap().contains("client_max_body_size 7M;"));

        // Extensions: list, switch, and PHP settings validation.
        let ext = stack.extensions("8.5").unwrap();
        assert!(ext.iter().any(|e| e.name == "curl" && e.enabled && !e.builtin));
        assert!(ext.iter().any(|e| e.name == "json" && e.builtin));
        stack.set_extension("8.5", "sodium", true).unwrap();
        assert!(stack.read_generated("php:8.5").unwrap().contains("extension=sodium"));
        assert!(stack.php_directives("8.5").unwrap().contains_key("memory_limit"));
        assert!(stack.write_custom("php:8.5", "extension=does_not_exist\n").is_err());
    }));
    let stop = stack.stop_all();
    assert!(stop.is_empty(), "{stop:?}");
    for port in [18080, 18443, config::php_pool_port("8.5"), config::php_pool_port("8.4")] {
        assert!(!util::port_open(port), "port {port} still open");
    }
    result.unwrap();
}

fn database_cycle(id: &str, version: &str, client: &str, query: &[&str], table: &str, setup: &str) {
    let stack = open();
    install(&stack, id, version);
    stack.update(|s| s.server_mut(id).unwrap().enabled = true).unwrap();
    stack.start(id).unwrap();
    let port = stack.settings().port(id);
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let exe = stack.tool(id, client).unwrap();
        let sql = |statement: &str| {
            let port = port.to_string();
            let mut args: Vec<String> = query.iter().map(|a| a.replace("{port}", &port)).collect();
            args.push(statement.into());
            util::run(util::command(&exe).args(&args)).unwrap()
        };
        sql(setup);
        sql(&format!("DROP TABLE IF EXISTS {table}"));
        sql(&format!("CREATE TABLE {table} (v int)"));
        sql(&format!("INSERT INTO {table} VALUES (4242)"));
        let read = format!("SELECT v FROM {table}");

        // A rejected setting changes nothing and leaves the server running.
        let bad = stack.apply(id, |s| {
            s.server_mut(id).unwrap().values.insert("max_connections".into(), "lots".into());
        });
        assert!(bad.is_err(), "{id} accepted a bad value");
        assert!(sql(&read).contains("4242"));

        // A good one restarts it and the data survives.
        stack
            .apply(id, |s| {
                s.server_mut(id).unwrap().values.insert("max_connections".into(), "77".into());
            })
            .unwrap_or_else(|e| panic!("{e:#}"));
        assert!(sql(&read).contains("4242"));

        // A new app session takes over the running database.
        let second = Stack::open(root()).unwrap();
        assert_eq!(second.services.state(id).0, liberty_core::services::State::Running);
    }));
    stack.stop(id, false).unwrap();
    assert!(!util::port_open(port), "{id} still listening");
    result.unwrap();
}

const MY: [&str; 7] = ["--no-defaults", "-h127.0.0.1", "-P{port}", "-uroot", "-N", "--protocol=tcp", "-e"];

#[test]
#[ignore]
fn mysql_keeps_data() {
    database_cycle("mysql", "8.4.13", "bin/mysql.exe", &MY, "t.keep_me", "CREATE DATABASE IF NOT EXISTS t");
}

#[test]
#[ignore]
fn mariadb_keeps_data() {
    database_cycle("mariadb", "11.8.10", "bin/mariadb.exe", &MY, "t.keep_me", "CREATE DATABASE IF NOT EXISTS t");
}

#[test]
#[ignore]
fn postgres_keeps_data() {
    let psql = ["-h", "127.0.0.1", "-p", "{port}", "-U", "postgres", "-t", "-v", "ON_ERROR_STOP=1", "-c"];
    database_cycle("postgres", "18.7-3", "bin/psql.exe", &psql, "keep_me", "SELECT 1");
}

#[test]
#[ignore]
fn projects_and_mail() {
    let stack = open();
    install(&stack, "nginx", "1.30.8");
    install(&stack, "php", "8.5.13");
    install(&stack, "composer", "2.11.3");
    install(&stack, "mailpit", "1.34.1");
    stack.php_set_default("8.5").unwrap();
    stack.update(|s| s.mailpit.enabled = true).unwrap();
    let names = ["t-plain", "t-static", "t-wp", "t-laravel"];
    for name in names {
        let _ = fs::remove_dir_all(stack.root.www().join(name));
    }
    for (name, kind) in names.iter().zip(["php", "static", "wordpress", "laravel"]) {
        stack.create_project(name, kind).unwrap_or_else(|e| panic!("{kind}: {e:#}"));
    }
    stack.start("mailpit").unwrap();
    stack.start("php:8.5").unwrap();
    stack.start("nginx").unwrap();
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let page = |name: &str, path: &str| {
            curl(&[
                "-k",
                "-L",
                "--ssl-revoke-best-effort",
                "--resolve",
                &format!("{name}.test:18443:127.0.0.1"),
                &format!("https://{name}.test:18443{path}"),
            ])
        };
        assert_eq!(page("t-plain", "/"), "Hello from t-plain.test");
        assert!(page("t-static", "/").contains("t-static.test"));
        let wp = page("t-wp", "/wp-admin/install.php");
        assert!(wp.contains("WordPress"), "{wp}");
        let laravel = page("t-laravel", "/");
        assert!(laravel.contains("Laravel"), "{}", &laravel[..laravel.len().min(2000)]);

        // PHP mail() lands in Mailpit.
        fs::write(
            stack.root.www().join("t-plain/index.php"),
            "<?php var_export(mail('to@example.test', 'liberty mail test', 'hi'));",
        )
        .unwrap();
        assert_eq!(page("t-plain", "/"), "true");
        let inbox = curl(&["http://127.0.0.1:18025/api/v1/messages"]);
        assert!(inbox.contains("liberty mail test"), "{inbox}");
    }));
    let stop = stack.stop_all();
    for name in names {
        let _ = fs::remove_dir_all(stack.root.www().join(name));
    }
    stack.refresh_sites().unwrap();
    assert!(stop.is_empty(), "{stop:?}");
    result.unwrap();
}

/// Changes made in the window reach the PHP that terminals use.
#[test]
#[ignore]
fn terminal_php_follows_changes() {
    let stack = open();
    install(&stack, "php", "8.5.13");
    // Only the saved switch: the real PATH is never touched.
    stack.update(|s| s.php_in_path = true).unwrap();
    stack.php_set_default("8.5").unwrap();
    let ini = || fs::read_to_string(stack.root.bin().join("php/current/php.ini")).unwrap();

    stack.set_extension("8.5", "sockets", true).unwrap();
    assert!(ini().contains("extension=sockets\n"), "switched on");
    stack.set_extension("8.5", "sockets", false).unwrap();
    assert!(!ini().contains("extension=sockets\n"), "switched off");
    stack.write_custom("php:8.5", "memory_limit=77M\n").unwrap();
    let php = stack.root.bin().join("php/current/php.exe");
    let limit = util::run(util::command(php).args(["-r", "echo ini_get('memory_limit');"]));
    assert_eq!(limit.unwrap(), "77M", "custom line");

    stack.write_custom("php:8.5", "").unwrap();

    // Picking another patch release, as the Packages screen does.
    let older = stack.root.version_dir("php", "8.5.12");
    let copy = util::command("robocopy").arg(stack.root.version_dir("php", "8.5.13")).arg(&older).arg("/E").output();
    assert!(copy.unwrap().status.code().unwrap() < 8, "copy failed");
    let pin = |version: &str| {
        let version = version.to_string();
        stack.apply("php:8.5", move |s| s.php.entry("8.5".into()).or_default().version = version).unwrap();
    };
    pin("8.5.12");
    let current = fs::canonicalize(stack.root.bin().join("php/current")).unwrap();
    assert_eq!(current, fs::canonicalize(&older).unwrap(), "patch switch");

    pin("");
    catalog::uninstall(&stack.root, "php", "8.5.12").unwrap();
    stack.update(|s| s.php_in_path = false).unwrap();
}

/// A brand-new folder: nothing cached, so this downloads from the internet.
#[test]
#[ignore]
fn fresh_download_and_xdebug() {
    let fresh = root().join("fresh");
    let _ = fs::remove_dir_all(&fresh);
    let stack = Stack::open(fresh.clone()).unwrap();
    let package = catalog::packages().into_iter().find(|p| p.service == "php" && p.version == "8.5.13").unwrap();
    let progressed = std::cell::Cell::new(0);
    catalog::install(&stack.root, &package, &|done, _| progressed.set(done)).unwrap();
    assert!(progressed.get() > 1_000_000, "no progress was reported");
    stack.php_set_default("8.5").unwrap();

    let find = || stack.extensions("8.5").unwrap().into_iter().find(|e| e.name == "xdebug").unwrap();
    assert!(find().download);
    stack.get_xdebug("8.5").unwrap();
    assert!(!find().download && !find().enabled);
    stack.set_extension("8.5", "xdebug", true).unwrap();
    assert!(stack.extension_info("8.5", "xdebug").unwrap().contains("3.5.3"));

    // A line in the custom file is reported as such.
    stack.write_custom("php:8.5", "extension=bz2\n").unwrap();
    assert!(stack.extensions("8.5").unwrap().iter().any(|e| e.name == "bz2" && e.custom && e.enabled));
    drop(stack);
    fs::remove_dir_all(&fresh).unwrap();
}

/// Switching a database to another release series and back keeps both sets of data.
#[test]
#[ignore]
fn version_switch_keeps_data() {
    let stack = open();
    install(&stack, "mariadb", "11.8.10");
    install(&stack, "mariadb", "11.4.14");
    stack.update(|s| s.mariadb.enabled = true).unwrap();
    let sql = |statement: &str| {
        let port = format!("-P{}", stack.settings().port("mariadb"));
        let exe = stack.tool("mariadb", "bin/mariadb.exe").unwrap();
        util::run(util::command(exe).args([
            "--no-defaults",
            "-h127.0.0.1",
            &port,
            "-uroot",
            "-N",
            "--protocol=tcp",
            "-e",
            statement,
        ]))
        .unwrap()
    };
    let switch = |version: &str| {
        stack.stop("mariadb", false).unwrap();
        stack.update(|s| s.mariadb.version = version.into()).unwrap();
        stack.start("mariadb").unwrap_or_else(|e| panic!("{version}: {e:#}"));
    };
    switch("11.8.10");
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        sql("DROP DATABASE IF EXISTS sw; CREATE DATABASE sw; CREATE TABLE sw.t (v int); INSERT INTO sw.t VALUES (118)");
        switch("11.4.14");
        assert!(!sql("SHOW DATABASES").lines().any(|d| d.trim() == "sw"), "11.4 must start with its own data");
        switch("11.8.10");
        assert!(sql("SELECT v FROM sw.t").contains("118"));
        sql("DROP DATABASE sw");
    }));
    stack.stop("mariadb", false).unwrap();
    result.unwrap();
}

#[test]
#[ignore]
fn laravel_project_is_created_checked_and_moved_to_mysql() {
    let stack = open();
    install(&stack, "nginx", "1.30.8");
    install(&stack, "php", "8.5.13");
    install(&stack, "mysql", "8.4.13");
    let dir = stack.root.www().join("shop-app");
    // A database left by an earlier run would hide whether this one creates it.
    let _ = fs::remove_dir_all(stack.root.data().join("mysql"));
    let _ = fs::remove_dir_all(&dir);

    // Command-line PHP reads Liberty's settings, so the drivers are there.
    let env = stack.php_env("8.5").unwrap();
    let ini = util::run(util::command(&env.exe).arg("--ini").envs(env.vars.clone())).unwrap();
    assert!(ini.contains(r"shell\8.5\php.ini"), "{ini}");

    stack.create_project("shop-app", "laravel-php").unwrap();
    let read = || fs::read_to_string(dir.join(".env")).unwrap();
    assert_eq!(envfile::get(&read(), "APP_URL").unwrap(), "https://shop-app.test:18443");
    let status = stack.migration_status("shop-app").unwrap();
    assert!(status.contains("Ran") && !status.contains("Pending"), "{status}");
    let check = |id: &str| stack.health("shop-app").unwrap().into_iter().find(|c| c.id == id);
    for id in ["php", "extensions", "install", "env", "key", "database", "sync"] {
        let c = check(id).unwrap_or_else(|| panic!("no {id} check"));
        assert!(c.ok, "{id}: {}", c.detail);
    }
    assert!(stack.fix("shop-app", "key").is_err(), "an existing key must stay");

    let before = read();
    let keys: Vec<String> =
        stack.env_plan("shop-app", Some("mysql")).unwrap().into_iter().filter(|c| c.selected).map(|c| c.key).collect();
    stack.env_apply("shop-app", Some("mysql"), &keys).unwrap();
    assert_eq!(envfile::get(&read(), "APP_KEY"), envfile::get(&before, "APP_KEY"));
    let backups: Vec<_> = fs::read_dir(stack.root.backups().join("env")).unwrap().flatten().collect();
    assert!(backups.iter().any(|f| fs::read_to_string(f.path()).unwrap() == before));

    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        assert_eq!(check("start_db").unwrap().fix.as_deref(), Some("Start"));
        stack.fix("shop-app", "start_db").unwrap();
        assert!(!check("database").unwrap().ok);
        stack.fix("shop-app", "database").unwrap();
        assert!(check("database").unwrap().ok);
        stack.fix("shop-app", "migrate").unwrap();
        let status = stack.migration_status("shop-app").unwrap();
        assert!(status.contains("Ran") && !status.contains("Pending"), "{status}");

        fs::write(dir.join(".env"), envfile::set(&read(), "APP_ENV", Some("production"))).unwrap();
        assert!(stack.fix("shop-app", "migrate").is_err());
        assert!(stack.env_apply("shop-app", None, &["APP_URL".into()]).is_err());
    }));
    let _ = stack.stop_all();
    result.unwrap();
}

#[test]
#[ignore]
fn nginx_writes_the_timing_log() {
    let stack = open();
    install(&stack, "nginx", "1.30.8");
    let site = stack.root.www().join("timed/public");
    fs::create_dir_all(&site).unwrap();
    fs::write(site.join("index.html"), "hi").unwrap();
    stack.save_site("timed", Site { https: false, ..Site::default() }).unwrap();
    stack.update(|s| s.timing = true).unwrap();
    let _ = fs::remove_file(stack.root.logs().join("timing.log"));
    stack.start("nginx").unwrap();
    let get =
        |path: &str| curl(&["--resolve", "timed.test:18080:127.0.0.1", &format!("http://timed.test:18080{path}")]);
    get("/?token=secret");
    get("/orders/42");
    // Nginx logs after it answers.
    std::thread::sleep(std::time::Duration::from_millis(500));
    let seen = stack.timing("timed", 0);
    let log = fs::read_to_string(stack.root.logs().join("timing.log"));
    // Every mix of the two switches is a config Nginx accepts.
    for (access, timing) in [("off", true), ("off", false), ("on", false), ("on", true)] {
        stack
            .apply("nginx", |s| {
                s.nginx.values.insert("access_log".into(), access.into());
                s.timing = timing;
            })
            .unwrap();
    }
    let stop = stack.stop_all();
    assert!(stop.is_empty(), "{stop:?}");
    let (seen, log) = (seen.unwrap(), log.unwrap());
    assert!(!log.contains("secret"), "{log}");
    assert_eq!(seen.total, 2, "{log}");
    assert!(seen.routes.iter().any(|r| r.path == "/orders/:id"), "{log}");
}

#[test]
#[ignore]
fn dumps_are_recorded_from_pages_and_scripts() {
    let stack = open();
    install(&stack, "nginx", "1.30.8");
    install(&stack, "php", "8.5.13");
    let site = stack.root.www().join("dumped/public");
    fs::create_dir_all(&site).unwrap();
    // Plain PHP has no dump() of its own, so the page asks first.
    fs::write(site.join("index.php"), "<?php if (function_exists('dump')) { dump(['id' => 42]); } echo 'done';")
        .unwrap();
    let script = stack.root.www().join("dumped/job.php");
    fs::write(&script, "<?php $o = new stdClass; $o->self = $o; dump(a: $o); dd('last'); echo 'not reached';").unwrap();
    stack.save_site("dumped", Site { https: false, php: "8.5".into(), ..Site::default() }).unwrap();
    stack.set_dumps(true).unwrap();
    stack.dumps_clear().unwrap();
    stack.start("php:8.5").unwrap();
    stack.start("nginx").unwrap();
    let get = || curl(&["--resolve", "dumped.test:18080:127.0.0.1", "http://dumped.test:18080/?token=secret"]);
    let run = || {
        let env = stack.php_env("8.5").unwrap();
        util::command(&env.exe).envs(env.vars.clone()).arg(&script).output().unwrap()
    };
    let page = get();
    let ran = run();
    let seen = stack.dumps("dumped");
    // Turning it off reaches the running server.
    stack.set_dumps(false).unwrap();
    stack.dumps_clear().unwrap();
    let plain = curl(&["--resolve", "dumped.test:18080:127.0.0.1", "http://dumped.test:18080/"]);
    let after = stack.dumps("dumped");
    let stop = stack.stop_all();
    assert!(stop.is_empty(), "{stop:?}");

    let (seen, after) = (seen.unwrap(), after.unwrap());
    // The page still shows its own dump.
    assert!(page.contains("42") && page.ends_with("done"), "{page}");
    assert_eq!(ran.status.code(), Some(1), "{ran:?}");
    assert!(!String::from_utf8_lossy(&ran.stdout).contains("not reached"));
    let got: Vec<_> = seen.entries.iter().map(|d| (d.kind.as_str(), d.source.as_str(), d.file.as_str())).collect();
    assert_eq!(
        got,
        [("dd", "job.php", "job.php"), ("dump", "job.php", "job.php"), ("dump", "GET /", "public/index.php")]
    );
    assert!(seen.entries[2].text.contains("42"), "{}", seen.entries[2].text);
    assert!(seen.entries[1].text.starts_with("a: "), "{}", seen.entries[1].text);
    assert!(plain == "done" && !after.enabled && after.entries.is_empty(), "{plain}");
}

#[test]
#[ignore]
fn a_site_passes_requests_to_its_own_command() {
    let stack = open();
    install(&stack, "nginx", "1.30.8");
    install(&stack, "php", "8.5.13");
    let dir = stack.root.www().join("served");
    fs::create_dir_all(&dir).unwrap();
    fs::write(
        dir.join("router.php"),
        "<?php echo getenv('PORT'), ' ', $_SERVER['HTTP_HOST'], ' ', $_SERVER['REQUEST_URI'];",
    )
    .unwrap();
    let site = Site {
        https: false,
        php: "8.5".into(),
        port: 18123,
        command: "php -S [::1]:18123 router.php".into(),
        ..Site::default()
    };
    // Django listens on 127.0.0.1 only and a stock Vite on ::1 only.
    for address in ["127.0.0.1", "[::1]"] {
        let command = format!("php -S {address}:18123 router.php");
        stack.save_site("served", Site { command, ..site.clone() }).unwrap();
        stack.app_start("served", "dev").unwrap();
        stack.start("nginx").unwrap();
        let before = std::time::Instant::now();
        curl(&["--resolve", "served.test:18080:127.0.0.1", "http://served.test:18080/"]);
        assert!(before.elapsed() < std::time::Duration::from_millis(1200), "{address}: {:?}", before.elapsed());
        stack.app_stop("served", "dev").unwrap();
    }
    stack.save_site("served", site.clone()).unwrap();
    assert!(stack.save_site("served", Site { command: "php \"x\"".into(), ..site.clone() }).is_err());
    assert!(stack.save_site("served", Site { port: 18080, ..site.clone() }).is_err());
    let started = stack.app_start("served", "dev");
    let nginx = stack.start("nginx");
    let page = curl(&["--resolve", "served.test:18080:127.0.0.1", "http://served.test:18080/a?b=1"]);
    let state = stack.app_processes("served");
    let stopped = stack.app_stop("served", "dev");
    let still = util::loopback_open(18123);
    let stop = stack.stop_all();
    stack.remove_site("served").unwrap();
    assert!(stop.is_empty(), "{stop:?}");
    started.unwrap();
    nginx.unwrap();
    stopped.unwrap();
    assert_eq!(page, "18123 served.test /a?b=1");
    assert_eq!(state.unwrap().iter().map(|p| p.kind).collect::<Vec<_>>(), ["dev"]);
    assert!(!still, "the server outlived Stop");
}

#[test]
#[ignore]
fn a_project_runs_on_the_node_it_asks_for() {
    let stack = open();
    // A copy of this PC's Node as Liberty's, and a newer folder that would otherwise win.
    let pc = run_text("node", &["-p", "process.execPath + '|' + process.versions.node"]);
    let (exe, version) = pc.trim().split_once('|').unwrap();
    for folder in [version, "99.0.0"] {
        let bin = stack.root.version_dir("node", folder);
        fs::create_dir_all(&bin).unwrap();
        fs::copy(exe, bin.join("node.exe")).unwrap();
    }
    let dir = stack.root.www().join("noded");
    fs::create_dir_all(&dir).unwrap();
    fs::write(
        dir.join("server.js"),
        "require('http').createServer((q, r) => r.end(process.execPath)).listen(process.env.PORT)",
    )
    .unwrap();
    fs::write(dir.join(".nvmrc"), format!("v{}\n", version.split('.').next().unwrap())).unwrap();
    let site = Site { https: false, port: 18124, command: "node server.js".into(), ..Site::default() };
    stack.save_site("noded", site).unwrap();
    let started = stack.app_start("noded", "dev");
    let used = curl(&["http://localhost:18124/"]);
    let stopped = stack.app_stop("noded", "dev");
    stack.remove_site("noded").unwrap();
    for folder in [version, "99.0.0"] {
        fs::remove_dir_all(stack.root.version_dir("node", folder)).unwrap();
    }
    started.unwrap();
    stopped.unwrap();
    assert!(used.contains(&format!("\\node\\{version}\\")), "{used}");
}

fn run_text(program: &str, args: &[&str]) -> String {
    let out = std::process::Command::new(program).args(args).output().unwrap();
    String::from_utf8_lossy(&out.stdout).into_owned()
}

#[test]
#[ignore]
fn the_ide_gets_the_projects_database() {
    let stack = open();
    let dir = stack.root.www().join("ided");
    fs::create_dir_all(dir.join("database")).unwrap();
    fs::write(dir.join("artisan"), "").unwrap();
    fs::write(dir.join("composer.json"), r#"{"require":{"laravel/framework":"^12"}}"#).unwrap();
    fs::write(dir.join(".env"), "APP_ENV=local\nDB_CONNECTION=sqlite\n").unwrap();
    fs::write(dir.join("database/database.sqlite"), "").unwrap();
    let file = dir.join(".idea/dataSources.xml");
    let unopened = stack.jetbrains_datasource("ided");
    fs::create_dir_all(dir.join(".idea")).unwrap();
    let added = stack.jetbrains_datasource("ided");
    let again = stack.jetbrains_datasource("ided");
    let sqlite = fs::read_to_string(&file).unwrap_or_default();
    let port = stack.settings().port("mysql");
    let env = format!("APP_ENV=local\nDB_CONNECTION=mysql\nDB_HOST=127.0.0.1\nDB_PORT={port}\nDB_DATABASE=shop\nDB_USERNAME=root\nDB_PASSWORD=not-written\n");
    fs::write(dir.join(".env"), env).unwrap();
    let changed = stack.jetbrains_datasource("ided");
    let mysql = fs::read_to_string(&file).unwrap_or_default();
    fs::remove_dir_all(&dir).unwrap();
    assert!(unopened.is_err(), "it made .idea itself");
    added.unwrap();
    again.unwrap();
    changed.unwrap();
    assert!(sqlite.contains("jdbc:sqlite:$PROJECT_DIR$/database/database.sqlite<"), "{sqlite}");
    assert!(mysql.contains(&format!("jdbc:mysql://127.0.0.1:{port}/shop?user=root<")), "{mysql}");
    assert!(mysql.matches("<data-source ").count() == 1 && !mysql.contains("not-written"), "{mysql}");
}

#[test]
#[ignore]
fn a_shared_site_answers_to_any_name_on_its_own_port() {
    let stack = open();
    install(&stack, "nginx", "1.30.8");
    install(&stack, "php", "8.5.13");
    let dir = stack.root.www().join("shown");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("index.php"), "<?php echo $_SERVER['HTTP_HOST'], ' ', $_SERVER['HTTPS'] ?? 'off';").unwrap();
    fs::write(dir.join(".env"), "APP_ENV=local\nSECRET=1\n").unwrap();
    stack.save_site("shown", Site { https: false, php: "8.5".into(), ..Site::default() }).unwrap();
    stack.start("php:8.5").unwrap();
    stack.start("nginx").unwrap();
    let port = stack.share_listen("shown");
    let at = |path: &str| {
        let url = format!("http://127.0.0.1:{}{path}", port.as_ref().map_or(0, |p| *p));
        curl(&["-H", "Host: red-fox.trycloudflare.com", &url])
    };
    let (page, dotfile) = (at("/"), at("/.env"));
    let stopped = stack.share_stop("shown");
    let still = port.as_ref().is_ok_and(|p| util::port_open(*p));
    let stop = stack.stop_all();
    stack.remove_site("shown").unwrap();
    assert!(stop.is_empty(), "{stop:?}");
    port.unwrap();
    stopped.unwrap();
    assert_eq!(page, "red-fox.trycloudflare.com on");
    assert!(!dotfile.contains("SECRET") && dotfile.contains("403"), "a dotfile was served");
    assert!(!still, "the port stayed open");
}

fn wait_for(what: &str, seconds: u64, mut done: impl FnMut() -> bool) {
    for _ in 0..seconds * 4 {
        if done() {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(250));
    }
    panic!("timed out waiting for {what}");
}

/// LIBERTY_TEST_SITE names a site whose <name>.test already resolves, to cover an HTTPS site.
#[test]
#[ignore]
fn laravel_processes_run_and_clean_up() {
    let name = std::env::var("LIBERTY_TEST_SITE").unwrap_or_else(|_| "processes-app".into());
    let host = format!("{name}.test");
    let secure = std::net::ToSocketAddrs::to_socket_addrs(&(host.as_str(), 443)).is_ok();
    let stack = open();
    install(&stack, "nginx", "1.30.8");
    install(&stack, "php", "8.5.13");
    let dir = stack.root.www().join(&name);
    if !dir.exists() {
        stack.create_project(&name, "laravel-php").unwrap();
        let env = stack.php_env("8.5").unwrap();
        let composer = stack.root.bin().join("composer/2.11.3/composer.phar");
        util::run(
            util::command(&env.exe)
                .arg(composer)
                .args(["require", "--no-interaction", "laravel/reverb"])
                .envs(env.vars)
                .current_dir(&dir),
        )
        .unwrap();
        stack.fix(&name, "npm").unwrap();
    }
    stack.save_site(&name, Site { https: secure, ..Site::default() }).unwrap();
    let keys: Vec<String> =
        stack.env_plan(&name, None).unwrap().into_iter().filter(|c| c.selected).map(|c| c.key).collect();
    stack.env_apply(&name, None, &keys).unwrap();
    assert!(stack.env_plan(&name, None).unwrap().is_empty(), "sync must settle");
    let env = fs::read_to_string(dir.join(".env")).unwrap();
    let key = envfile::get(&env, "REVERB_APP_KEY").unwrap();
    let kinds: Vec<_> = stack.app_processes(&name).unwrap().into_iter().map(|p| p.kind).collect();
    assert_eq!(kinds, ["vite", "queue", "schedule", "reverb"]);
    let ca = liberty_core::certs::ca_cert_path(&stack.root).display().to_string();

    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        // The queue runs a job that was dispatched by another process.
        let proof = dir.join("storage/proof.txt");
        let _ = fs::remove_file(&proof);
        stack.app_start(&name, "queue").unwrap();
        let php = stack.php_env("8.5").unwrap();
        fs::create_dir_all(dir.join("app/Jobs")).unwrap();
        fs::write(
            dir.join("app/Jobs/Proof.php"),
            r"<?php
namespace App\Jobs;
class Proof implements \Illuminate\Contracts\Queue\ShouldQueue {
    use \Illuminate\Foundation\Queue\Queueable;
    public function handle() { file_put_contents(storage_path('proof.txt'), 'ran'); }
}
",
        )
        .unwrap();
        util::run(
            util::command(&php.exe)
                .args(["artisan", "tinker", "--execute", r"App\Jobs\Proof::dispatch();"])
                .envs(php.vars)
                .current_dir(&dir),
        )
        .unwrap();
        wait_for("the queued job", 40, || proof.exists());

        stack.app_start(&name, "schedule").unwrap();

        // A WebSocket reaches Reverb through Nginx.
        stack.app_start(&name, "reverb").unwrap();
        stack.start("nginx").unwrap();
        let (scheme, port) = if secure { ("https", 18443) } else { ("http", 18080) };
        let resolve = format!("{host}:{port}:127.0.0.1");
        let url = format!("{scheme}://{host}:{port}/app/{key}?protocol=7");
        let said = curl(&[
            "--http1.1",
            "--max-time",
            "4",
            "--ssl-revoke-best-effort",
            "--cacert",
            &ca,
            "--resolve",
            &resolve,
            "-H",
            "Connection: Upgrade",
            "-H",
            "Upgrade: websocket",
            "-H",
            "Sec-WebSocket-Version: 13",
            "-H",
            "Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==",
            &url,
        ]);
        assert!(said.contains("pusher:connection_established"), "{said}");

        // Vite runs over http on this PC and lets the site's own origin load its scripts.
        stack.app_start(&name, "vite").unwrap();
        let hot = dir.join("public/hot");
        wait_for("public/hot", 40, || hot.exists());
        let at = fs::read_to_string(&hot).unwrap().trim().to_string();
        let vite_port: u16 = at.rsplit(':').next().unwrap().parse().unwrap();
        assert!(at.starts_with("http://"), "{at}");
        println!("hot: {at}");
        let origin = format!("{scheme}://{host}:{port}");
        let client = curl(&["-g", "-i", "-H", &format!("Origin: {origin}"), &format!("{at}/@vite/client")]);
        assert!(client.contains(&format!("Access-Control-Allow-Origin: {origin}")), "{client:.400}");
        assert!(client.contains("HMR") || client.contains("hmr"), "{client:.300}");
        let states = stack.app_processes(&name).unwrap();
        assert!(
            states.iter().all(|p| p.state == liberty_core::services::State::Running),
            "{:?}",
            states.iter().map(|p| (p.kind, p.state, p.message.clone())).collect::<Vec<_>>()
        );

        assert!(stack.stop_all().is_empty());
        assert!(!hot.exists(), "public/hot must not outlive Vite");
        wait_for("Vite to be gone", 10, || !util::port_open(vite_port));

        fs::write(dir.join(".env"), envfile::set(&env, "APP_ENV", Some("production"))).unwrap();
        assert!(stack.app_start(&name, "queue").is_err());
    }));
    let _ = stack.stop_all();
    fs::write(dir.join(".env"), &env).unwrap();
    for kind in ["queue", "schedule", "reverb", "vite"] {
        println!("--- {kind}\n{}", util::tail(&stack.app_log(&name, kind).unwrap(), 12));
    }
    result.unwrap();
}

#[test]
#[ignore]
fn laravel_daily_tools() {
    let stack = open();
    // Mailpit's mail port is fixed, so a running Mailpit would receive the test mail instead.
    assert!(util::port_free(1025), "something already listens on port 1025");
    install(&stack, "nginx", "1.30.8");
    install(&stack, "php", "8.5.13");
    install(&stack, "mysql", "8.4.13");
    install(&stack, "postgres", "18.7-3");
    let _ = fs::remove_dir_all(stack.root.data().join("postgres"));
    let name = "tools-app";
    let dir = stack.root.www().join(name);
    let _ = fs::remove_dir_all(stack.root.data().join("mysql"));
    let _ = fs::remove_dir_all(stack.root.backups().join("snapshots"));
    let _ = fs::remove_dir_all(&dir);
    stack.create_project(name, "laravel-php").unwrap();
    let original = fs::read_to_string(dir.join(".env")).unwrap();

    // Runs PHP inside the application and returns what it printed.
    let tinker = |code: &str| {
        let php = stack.php_env("8.5").unwrap();
        util::run(
            util::command(&php.exe).args(["artisan", "tinker", "--execute", code]).envs(php.vars).current_dir(&dir),
        )
        .unwrap()
    };
    let sync = |database: Option<&str>| {
        let keys: Vec<String> =
            stack.env_plan(name, database).unwrap().into_iter().filter(|c| c.selected).map(|c| c.key).collect();
        stack.env_apply(name, database, &keys).unwrap();
    };

    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        // ---------- mail ----------
        stack.service_setup("mailpit").unwrap();
        sync(None);
        let status = stack.mail_status(name).unwrap();
        assert!(status.installed && status.running && status.synced);
        let all = |project: Option<&str>| stack.mail_list(project).unwrap()["messages"].as_array().unwrap().clone();
        let old: Vec<String> = all(None).iter().map(|m| m["ID"].as_str().unwrap().to_string()).collect();
        if !old.is_empty() {
            stack.mail_delete(&old).unwrap();
        }
        tinker(r#"Mail::html('<h1>Hello</h1>', fn ($m) => $m->to('a@example.com')->subject('From the project'));"#);
        // Another project without a name still delivers, and stays out of this inbox.
        tinker(
            r#"config(['mail.mailers.smtp.username' => null]); Mail::raw('x', fn ($m) => $m->to('b@example.com')->subject('Anonymous'));"#,
        );
        wait_for("two messages", 10, || all(None).len() == 2);
        let mine = all(Some(name));
        assert_eq!(mine.len(), 1, "{mine:?}");
        assert_eq!(mine[0]["Subject"], "From the project");
        let id = mine[0]["ID"].as_str().unwrap().to_string();
        let message = stack.mail_message(&id).unwrap();
        assert!(message["HTML"].as_str().unwrap().contains("<h1>Hello</h1>"), "{message}");
        assert!(stack.mail_message("../x").is_err());
        assert!(stack.mail_delete(&[]).is_err());
        stack.mail_delete(&[id]).unwrap();
        assert_eq!(all(None).len(), 1, "only the chosen message goes");

        // ---------- logs ----------
        tinker(r#"Log::warning('careful'); report(new RuntimeException('it broke'));"#);
        let log = stack.laravel_log(name, None).unwrap();
        let broke = log.entries.iter().find(|e| e.message == "it broke").unwrap_or_else(|| panic!("{:?}", log.entries));
        assert_eq!((broke.level.as_str(), broke.class.as_str()), ("error", "RuntimeException"));
        assert!(broke.detail.contains("[stacktrace]") && !broke.at.is_empty(), "{broke:?}");
        assert!(log.entries.iter().any(|e| e.level == "warning" && e.message == "careful"));
        assert!(stack.laravel_log(name, Some("../../.env")).is_err());
        stack.laravel_log_clear(name, &log.file).unwrap();
        assert!(stack.laravel_log(name, None).unwrap().entries.is_empty());

        // ---------- queue ----------
        fs::create_dir_all(dir.join("app/Jobs")).unwrap();
        fs::write(
            dir.join("app/Jobs/Broken.php"),
            r"<?php
namespace App\Jobs;
class Broken implements \Illuminate\Contracts\Queue\ShouldQueue {
    use \Illuminate\Foundation\Queue\Queueable;
    public function handle() { throw new \RuntimeException('no luck'); }
}
",
        )
        .unwrap();
        tinker(r"App\Jobs\Broken::dispatch();");
        let queue = stack.queue(name).unwrap();
        assert_eq!(
            (queue["waiting"].as_u64(), queue["pending"][0]["name"].as_str()),
            (Some(1), Some(r"App\Jobs\Broken")),
            "{queue}"
        );
        stack.queue_action(name, "once", "").unwrap();
        let queue = stack.queue(name).unwrap();
        assert_eq!((queue["waiting"].as_u64(), queue["failed_total"].as_u64()), (Some(0), Some(1)), "{queue}");
        assert!(queue["failed"][0]["error"].as_str().unwrap().contains("no luck"));
        let job = queue["failed"][0]["id"].as_str().unwrap().to_string();
        assert!(stack.queue_action(name, "retry", "--all").is_err());
        assert!(stack.queue_action(name, "retry", &job).unwrap().ok);
        assert_eq!(stack.queue(name).unwrap()["waiting"], 1);
        stack.queue_action(name, "once", "").unwrap();
        let job = stack.queue(name).unwrap()["failed"][0]["id"].as_str().unwrap().to_string();
        assert!(stack.queue_action(name, "forget", &job).unwrap().ok);
        assert_eq!(stack.queue(name).unwrap()["failed_total"], 0);

        // ---------- Artisan ----------
        let run = |line: &str| stack.artisan_run(name, line, &|| false);
        assert!(stack.artisan_commands(name).unwrap().iter().any(|c| c["name"] == "route:list"));
        let routes = run("route:list --json").unwrap();
        assert!(routes.ok && routes.snapshot.is_none() && routes.output.contains("\"uri\""), "{}", routes.output);
        for refused in [
            "tinker",
            "serve",
            "mig:fresh",
            "migrate:fresh --env=production",
            "migrate:fresh --database=mysql",
            "nothing",
        ] {
            assert!(run(refused).is_err(), "{refused}");
        }
        let stopped = stack.artisan_run(name, "about", &|| true).unwrap();
        assert!(!stopped.ok && stopped.output.contains("Stopped"), "{}", stopped.output);

        // ---------- snapshots, on SQLite, MySQL and PostgreSQL ----------
        for database in ["sqlite", "mysql", "pgsql"] {
            if database != "sqlite" {
                sync(Some(database));
                stack.fix(name, "extensions").unwrap();
                stack.fix(name, "start_db").unwrap();
                stack.fix(name, "database").unwrap();
                let migrated = stack.db_action(name, "migrate").unwrap();
                assert!(migrated.ok && migrated.snapshot.is_some(), "{}", migrated.output);
            }
            tinker(
                r"DB::table('users')->insert(['name' => 'Kept', 'email' => 'kept@example.com', 'password' => 'x']);",
            );
            let kept = || {
                tinker(
                    r"echo DB::table('users')->where('name', 'Kept')->count(), ' ', Schema::hasTable('extra') ? 'extra' : 'none';",
                )
            };
            let saved = stack.snapshot(name, "with data").unwrap();
            assert!(saved.bytes > 0 && !saved.automatic);
            let fresh = stack.db_action(name, "fresh").unwrap();
            assert!(fresh.ok && fresh.snapshot.is_some(), "{}", fresh.output);
            tinker(r"Schema::create('extra', function ($t) { $t->id(); });");
            assert!(kept().contains("0 extra"), "{database}: {}", kept());
            stack.app_start(name, "queue").unwrap();
            stack.snapshot_restore(name, &saved.id).unwrap();
            assert!(kept().contains("1 none"), "{database}: {}", kept());
            assert!(stack
                .app_processes(name)
                .unwrap()
                .iter()
                .any(|p| p.kind == "queue" && p.state == liberty_core::services::State::Running));
            stack.app_stop(name, "queue").unwrap();
            let pretend = stack.db_action(name, "pretend").unwrap();
            assert!(pretend.ok && pretend.snapshot.is_none(), "{}", pretend.output);
            assert!(stack.db_action(name, "rollback").unwrap().ok);
        }
        let list = stack.snapshots(name).unwrap();
        assert_eq!(list.iter().filter(|s| s.automatic).count(), 5, "older automatic ones are pruned");
        assert_eq!(list.iter().filter(|s| !s.automatic).count(), 3);
        let other = list.iter().find(|s| s.engine == "sqlite" && !s.automatic).unwrap();
        assert!(stack.snapshot_restore(name, &other.id).is_err(), "a SQLite snapshot must not go into PostgreSQL");

        // ---------- production is left alone ----------
        let env = fs::read_to_string(dir.join(".env")).unwrap();
        fs::write(dir.join(".env"), envfile::set(&env, "APP_ENV", Some("production"))).unwrap();
        assert!(stack.db_action(name, "fresh").is_err());
        assert!(run("route:list").is_err());
        assert!(stack.snapshot_restore(name, &list[0].id).is_err());
        assert!(stack.queue_action(name, "flush", "").is_err());
    }));
    let _ = stack.stop_all();
    fs::write(dir.join(".env"), &original).unwrap();
    result.unwrap();
}

#[test]
#[ignore]
fn laravel_services() {
    let stack = open();
    for port in [16379, 17700, 19000, 19001] {
        assert!(util::port_free(port), "port {port} is taken");
    }
    install(&stack, "nginx", "1.30.8");
    install(&stack, "php", "8.5.13");
    let name = "services-app";
    let dir = stack.root.www().join(name);
    let _ = fs::remove_dir_all(&dir);
    for data in ["redis", "meilisearch", "rustfs"] {
        let _ = fs::remove_dir_all(stack.root.data().join(data));
    }
    stack.create_project(name, "laravel-php").unwrap();
    let tinker = |code: &str| {
        let php = stack.php_env("8.5").unwrap();
        util::run(
            util::command(&php.exe).args(["artisan", "tinker", "--execute", code]).envs(php.vars).current_dir(&dir),
        )
        .unwrap()
    };
    // The ticked changes, plus the drivers the user would tick by hand.
    let sync = |extra: &[&str]| {
        let mut keys: Vec<String> =
            stack.env_plan(name, None).unwrap().into_iter().filter(|c| c.selected).map(|c| c.key).collect();
        keys.extend(extra.iter().map(|k| k.to_string()));
        stack.env_apply(name, None, &keys).unwrap();
    };
    let check = |id: &str| stack.health(name).unwrap().into_iter().find(|c| c.id == id);
    let running =
        |id: &str| stack.status().iter().any(|s| s.id == id && s.state == liberty_core::services::State::Running);

    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        assert!(check("redis").is_none(), "a new project does not use Redis");

        // ---------- Redis ----------
        stack.service_setup("redis").unwrap();
        sync(&["CACHE_STORE", "QUEUE_CONNECTION"]);
        let c = check("redis").unwrap();
        assert!(c.ok, "{}", c.detail);
        tinker(r"Cache::put('liberty', 'kept', 600);");
        stack.restart("redis").unwrap();
        let value = tinker(r"echo Cache::get('liberty'), ' via ', config('database.redis.client');");
        assert!(value.contains("kept via phpredis"), "{value}");
        fs::create_dir_all(dir.join("app/Jobs")).unwrap();
        fs::write(
            dir.join("app/Jobs/Nothing.php"),
            r"<?php
namespace App\Jobs;
class Nothing implements \Illuminate\Contracts\Queue\ShouldQueue {
    use \Illuminate\Foundation\Queue\Queueable;
    public function handle() {}
}
",
        )
        .unwrap();
        tinker(r"App\Jobs\Nothing::dispatch();");
        let queue = stack.queue(name).unwrap();
        assert_eq!((queue["driver"].as_str(), queue["waiting"].as_u64()), (Some("redis"), Some(1)), "{queue}");
        // A second window finds the Redis that was left running.
        let again = Stack::open(root()).unwrap();
        assert!(
            again.status().iter().any(|s| s.id == "redis" && s.state == liberty_core::services::State::Running),
            "not adopted"
        );

        // ---------- Meilisearch ----------
        stack.service_require(name, "meilisearch").unwrap();
        stack.service_setup("meilisearch").unwrap();
        sync(&[]);
        let c = check("meilisearch").unwrap();
        assert!(c.ok, "{}", c.detail);
        let version = tinker(
            r"echo json_encode((new Meilisearch\Client(config('scout.meilisearch.host'), config('scout.meilisearch.key')))->getIndexes()->getTotal());",
        );
        assert!(version.trim().ends_with('0'), "{version}");
        let refused = curl(&["http://127.0.0.1:17700/indexes"]);
        assert!(refused.contains("missing_authorization_header"), "{refused}");

        // ---------- RustFS ----------
        stack.service_require(name, "rustfs").unwrap();
        stack.service_setup("rustfs").unwrap();
        sync(&["FILESYSTEM_DISK"]);
        let c = check("bucket").unwrap_or_else(|| panic!("no bucket check"));
        assert_eq!(c.fix.as_deref(), Some("Create bucket"), "{}", c.detail);
        stack.fix(name, "bucket").unwrap();
        assert!(check("bucket").unwrap().ok);
        let stored = tinker(r"Storage::put('a.txt', 'stored'); echo Storage::get('a.txt');");
        assert!(stored.contains("stored"), "{stored}");
        let anonymous = curl(&["http://127.0.0.1:19000/services-app/a.txt"]);
        assert!(anonymous.contains("AccessDenied"), "{anonymous}");

        for id in ["redis", "meilisearch", "rustfs"] {
            assert!(running(id), "{id}");
        }
        let errors = stack.stop_all();
        assert!(errors.is_empty(), "{errors:?}");
        for port in [16379, 17700, 19000, 19001] {
            wait_for("the port to close", 15, || !util::port_open(port));
        }
    }));
    let _ = stack.stop_all();
    result.unwrap();
}

#[test]
#[ignore]
fn removing_php_and_adding_an_extension_file() {
    let stack = open();
    install(&stack, "php", "8.5.13");
    stack.php_set_default("8.5").unwrap();
    // A second patch release only has to look installed to be listed and removed.
    let newer = stack.root.version_dir("php", "8.5.99");
    fs::create_dir_all(&newer).unwrap();
    fs::write(newer.join("php-cgi.exe"), "").unwrap();
    stack.update(|s| s.php.entry("8.5".into()).or_default().version = "8.5.99".into()).unwrap();
    assert_eq!(stack.version("php:8.5").as_deref(), Some("8.5.99"));
    stack.php_remove("8.5.99").unwrap();
    assert!(!newer.exists());
    assert_eq!(stack.version("php:8.5").as_deref(), Some("8.5.13"));
    assert!(stack.php_remove("8.5.99").is_err(), "already gone");

    let ext = stack.root.version_dir("php", "8.5.13").join("ext");
    let added = ext.join("php_mine.dll");
    let _ = fs::remove_file(&added);
    let own = root().join("php_mine-1.0-8.5-nts.dll");
    fs::write(&own, "not a program").unwrap();
    assert!(stack.add_extension("8.5", &own).is_err());
    // A real extension under another name stands in for a downloaded build.
    fs::copy(ext.join("php_shmop.dll"), &own).unwrap();
    stack.set_extension("8.5", "shmop", false).ok();
    assert_eq!(stack.add_extension("8.5", &own).unwrap(), "mine");
    assert!(stack.add_extension("8.5", &own).is_err(), "already present");
    assert!(stack.extensions("8.5").unwrap().iter().any(|e| e.name == "mine" && !e.enabled));
    stack.set_extension("8.5", "mine", true).unwrap();
    assert!(stack.extension_info("8.5", "shmop").unwrap().contains("shmop"), "PHP did not load the file");
    stack.set_extension("8.5", "mine", false).unwrap();
    fs::remove_file(added).unwrap();
    fs::remove_file(own).unwrap();
}

#[test]
#[ignore]
fn a_patch_update_copies_the_data_and_a_package_can_be_removed() {
    let stack = open();
    install(&stack, "mysql", "8.4.13");
    stack.update(|s| s.mysql.enabled = true).unwrap();
    stack.start("mysql").unwrap();
    stack.stop("mysql", false).unwrap();
    // Pretend the data was last used by an older patch release.
    let data = config::data_dir(&stack.root, "mysql", "8.4.13");
    fs::write(data.join("liberty-version"), "8.4.1").unwrap();
    let copies = || {
        fs::read_dir(stack.root.backups())
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().starts_with("mysql-data-8.4.1-"))
            .map(|e| e.path())
            .collect::<Vec<_>>()
    };
    for old in copies() {
        fs::remove_dir_all(old).unwrap();
    }
    stack.start("mysql").unwrap();
    stack.stop("mysql", false).unwrap();
    assert_eq!(fs::read_to_string(data.join("liberty-version")).unwrap(), "8.4.13");
    let made = copies();
    assert_eq!(made.len(), 1);
    assert!(made[0].join("ibdata1").is_file());
    fs::remove_dir_all(&made[0]).unwrap();

    install(&stack, "nginx", "1.30.8");
    catalog::uninstall(&stack.root, "nginx", "1.30.8").unwrap();
    assert!(!catalog::installed(&stack.root, "nginx").iter().any(|v| v == "1.30.8"));
}

#[test]
#[ignore]
fn symfony_project_is_created_and_served() {
    let stack = open();
    install(&stack, "nginx", "1.30.8");
    install(&stack, "php", "8.5.13");
    stack.php_set_default("8.5").unwrap();
    let dir = stack.root.www().join("api-app");
    let _ = fs::remove_dir_all(&dir);
    stack.create_project("api-app", "symfony").unwrap();
    assert!(dir.join("public/index.php").is_file() && dir.join("bin/console").is_file());
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        stack.start("php:8.5").unwrap();
        stack.start("nginx").unwrap();
        let ca = liberty_core::certs::ca_cert_path(&stack.root).display().to_string();
        let page = curl(&[
            "--ssl-revoke-best-effort",
            "--cacert",
            &ca,
            "--resolve",
            "api-app.test:18443:127.0.0.1",
            "https://api-app.test:18443/",
        ]);
        // A new skeleton has no routes, so this is Symfony's own welcome page.
        assert!(page.contains("Symfony"), "{page}");
    }));
    let _ = stack.stop_all();
    result.unwrap();
}

/// Needs Rust, a few minutes and a network connection.
#[test]
#[ignore]
fn laravel_rust_and_go_are_created_served_and_managed() {
    let stack = open();
    install(&stack, "nginx", "1.30.8");
    install(&stack, "php", "8.5.13");
    let mut problems = Vec::new();
    for (name, kind) in [("native-go", "laravel-go"), ("native-rust", "laravel-rust")] {
        let dir = stack.root.www().join(name);
        if !dir.exists() {
            stack.create_project(name, kind).unwrap_or_else(|e| panic!("{kind}: {e:#}"));
        }
        stack.save_site(name, Site { https: false, ..Site::default() }).unwrap();
        let mut step = |what: &str, result: anyhow::Result<String>| match result {
            Ok(text) => println!("== {name} {what}: {}", util::tail(&text, 8)),
            Err(e) => problems.push(format!("{name} {what}: {e:#}")),
        };
        step("project", stack.project(name).map(|p| format!("{} {} {}", p.version, p.database, p.app_url)));
        step(
            "switch to sqlite",
            stack.env_plan(name, Some("sqlite")).and_then(|plan| {
                let keys: Vec<String> = plan.into_iter().filter(|c| c.selected).map(|c| c.key).collect();
                stack.env_apply(name, Some("sqlite"), &keys).map(|_| keys.join(","))
            }),
        );
        step("create database", stack.fix(name, "database").map(|_| String::new()));
        step("migrate", stack.db_action(name, "migrate").map(|r| format!("{} {}", r.ok, r.output)));
        step("status", stack.migration_status(name));
        step("commands", stack.artisan_commands(name).map(|c| format!("{} commands", c.len())));
        step("queue", stack.queue(name).map(|q| q.to_string()));
        step("test", stack.task_run(name, "test", &|| false).map(|r| format!("{} {}", r.ok, r.output)));
        let package = if kind == "laravel-go" { "github.com/google/uuid" } else { "uuid" };
        step(
            "add package",
            stack
                .package_change(name, ("add", package, "", false), &|| false)
                .map(|r| format!("{} {}", r.ok, r.output)),
        );
        step("search", stack.package_search(name, "uuid").map(|f| format!("{} found", f.len())));
        step("nginx", stack.start("nginx").map(|_| String::new()));
        step("server", stack.app_start(name, "server").map(|_| String::new()));
        let host = format!("Host: {name}.test");
        let mut answer = String::new();
        for _ in 0..600 {
            answer = curl(&["-o", "NUL", "-w", "%{http_code}", "-H", &host, "http://127.0.0.1:18080/"]);
            if answer.ends_with("200") {
                break;
            }
            std::thread::sleep(std::time::Duration::from_secs(1));
        }
        step("page", if answer.ends_with("200") { Ok(answer) } else { Err(anyhow::anyhow!(answer)) });
        step(
            "processes",
            stack
                .app_processes(name)
                .map(|p| p.iter().map(|p| format!("{} {}", p.kind, p.command)).collect::<Vec<_>>().join("; ")),
        );
        step("log", stack.laravel_log(name, None).map(|l| format!("{:?} {} entries", l.files, l.entries.len())));
        step(
            "health",
            stack.health(name).map(|h| {
                h.iter().filter(|c| !c.ok).map(|c| format!("{}: {}", c.id, c.detail)).collect::<Vec<_>>().join("; ")
            }),
        );
        step("stop", stack.app_stop(name, "server").map(|_| String::new()));
        std::thread::sleep(std::time::Duration::from_secs(2));
        let env = fs::read_to_string(dir.join(".env")).unwrap();
        let port = liberty_core::native::app_port(&env);
        step(
            "port freed",
            if util::port_free(port) { Ok(port.to_string()) } else { Err(anyhow::anyhow!("{port} is still held")) },
        );
    }
    let _ = stack.stop_all();
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

#[test]
#[ignore]
fn laravel_new_answers_are_followed() {
    let stack = open();
    install(&stack, "nginx", "1.30.8");
    install(&stack, "php", "8.5.13");
    stack.php_set_default("8.5").unwrap();
    let cases = [
        ("kit-default", r#"{}"#),
        ("kit-react", r#"{"frontend":"react","starterKit":true,"teams":true}"#),
        ("kit-livewire", r#"{"frontend":"livewire","phpunit":true,"noBoost":true}"#),
    ];
    for (name, answers) in cases {
        let dir = stack.root.www().join(name);
        let _ = fs::remove_dir_all(&dir);
        let starter = serde_json::from_str(answers).unwrap();
        stack.create_project_with(name, "laravel-php", &starter).unwrap_or_else(|e| panic!("{name}: {e:#}"));
        let read = |file: &str| fs::read_to_string(dir.join(file)).unwrap_or_default();
        let composer = read("composer.json");
        let pest = !answers.contains("phpunit");
        assert_eq!(composer.contains("pestphp/pest\""), pest, "{name}: {composer}");
        assert_eq!(composer.contains("laravel/boost"), !answers.contains("noBoost"), "{name}: {composer}");
        assert!(dir.join("vendor/autoload.php").exists(), "{name}: no vendor");
        assert!(dir.join("public/build/manifest.json").exists(), "{name}: assets not built");
        let status = stack.migration_status(name).unwrap();
        assert!(status.contains("Ran") && !status.contains("Pending"), "{name}: {status}");
        let package = read("package.json");
        match name {
            "kit-react" => {
                assert!(package.contains("\"react\""), "{package}");
                assert!(dir.join("app/Models/Team.php").exists(), "no teams");
            }
            "kit-livewire" => assert!(composer.contains("livewire/livewire"), "{composer}"),
            _ => assert!(!package.contains("\"react\""), "{package}"),
        }
    }
}
