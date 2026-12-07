# Devstack: design (working name)

A Windows app, written in Rust with Tauri, that runs a local web development stack. This document is the design only. No code exists yet.

## 1. Intent

Replace Laragon with an app you own: start the stack with one click, open `myproject.test` in the browser, change any server or database setting from menus, and work with data without a second tool.

**Goals**
- Nginx, PHP and MySQL by default. MariaDB and PostgreSQL as alternatives.
- Automatic `.test` sites with local HTTPS.
- Full configuration menus for the web server, PHP and each database.
- A built-in database editor.
- A PHP version manager and an extension editor.
- Portable: the whole folder can be moved to another drive or PC.

**Not in this design**
- Apache, MongoDB, Redis, Node, Python, mail catching.
- One-click app installers (WordPress, Laravel), public tunnels.
- macOS and Linux.
- Connecting the editor to remote database servers.

**Failures, even if everything "works"**
- A version switch or settings change loses database data.
- A menu overwrites a config file you edited by hand.
- A server becomes reachable from the network without you choosing it.
- A broken setting leaves you unable to start and unsure why.

**Constraints:** Windows 10/11, 64-bit. Server software is downloaded, never bundled. Nothing is copied from Laragon's files.

## 2. Approaches considered

| Approach | Trade-off | Result |
|---|---|---|
| Tauri (Rust core, web UI) | Mature tables, forms and code editors; more memory than a native app | **You picked this** |
| egui | All Rust and light; grid and editor work is much heavier by hand | Rejected |
| Slint | All Rust, polished; fewer ready parts, license to check | Rejected |

## 3. Architecture

```
┌──────────────── WebView (Svelte + TypeScript) ───────────────┐
│ Dashboard │ Sites │ Services │ Settings │ Database │ Logs    │
└──────────────────────────┬───────────────────────────────────┘
                 typed Tauri commands + events
┌──────────────────────────┴───────────────────────────────────┐
│ app     Tauri shell, tray icon, command handlers             │
│ core    services · config · sites · certs · downloads        │
│ db      connections, metadata, queries, edits, import/export │
└──────┬─────────────────────────────────────────┬─────────────┘
       │ child processes                         │ asks for admin
  nginx · php-cgi · mysqld/mariadbd/postgres   hosts-helper.exe
```

- `core` and `db` are Rust crates with no Tauri dependency, so they can be tested without a window.
- `hosts-helper.exe` is the only code that runs as administrator.
- Frontend (builder may swap with reason): Svelte, CodeMirror 6 for SQL and config text, a virtualised data grid.

### Folder layout

```
devstack/
  devstack.exe  hosts-helper.exe
  bin/<service>/<version>/      downloaded software
  data/<engine>/<series>/       database files, e.g. data/mysql/8.4
  config/settings.toml          what the menus save
  config/generated/             rebuilt by the app
  config/custom/                yours; the app creates but never rewrites
  certs/  logs/  backups/  www/
```

All stored paths are relative to this folder. Generated files are rebuilt with absolute paths at each start, so moving the folder works. The folder must be writable, so it does not go in Program Files.

## 4. Running the services

Each service has one state: `stopped → starting → running → stopping`, or `failed` with the last log lines.

| Service | First run | "Running" means | Stop | Port |
|---|---|---|---|---|
| Nginx | none | port answers | `nginx -s quit` | 80, 443 |
| PHP | none | each worker port answers | kill the workers | 9001+ |
| MySQL | `mysqld --initialize-insecure` | ping succeeds | shutdown command over the connection | 3306 |
| MariaDB | `mariadb-install-db` | ping succeeds | shutdown command over the connection | 3306, or 3307 beside MySQL |
| PostgreSQL | `initdb` | `pg_isready` | `pg_ctl stop -m fast` | 5432 |

- Every server listens on `127.0.0.1` only.
- Before starting, check the port. If taken, name the program holding it and offer another port.
- **PHP has no FPM on Windows.** The app runs a pool of `php-cgi.exe` processes (default 4) behind an Nginx `upstream`, and restarts any worker that exits. Each PHP version in use gets its own pool.
- Nginx and PHP sit in a Windows Job Object, so they die if the app crashes.
- Databases are **not** killed with the app. On the next start the app finds them by PID file and executable path and takes them over.
- A crashed service is restarted at most 3 times in a minute, then marked `failed`.
- A database gets a long stop timeout and is never force-killed without asking.
- Closing the window keeps the app in the tray. Quit stops everything cleanly.

## 5. Sites

- Every folder in `www/` becomes `<folder>.test`. Extra sites can point to any folder.
- If `public/index.php` exists, `public/` is the web root.
- Per site: name, folder, web root, PHP version, HTTPS on/off, extra Nginx lines.
- Folder names that are not valid host names are shown with a suggested name.

**Hosts file.** Windows has no wildcard entries, so each name is written individually. At each start and after each site change, the app compares the block with its site list (so a moved folder on a new PC is repaired). `hosts-helper.exe` runs with a UAC prompt only when they differ. It edits only a block between `# devstack begin` and `# devstack end`, backs the file up first, and checks input itself: only valid names ending `.test`, only pointing to `127.0.0.1`. Several new sites are batched into one prompt.

**HTTPS.** The app creates its own certificate authority, limited by name constraints to `.test`, and one certificate per site. Trusting it is a separate, explained step that you confirm, with a "Remove" button. The private key is encrypted for your Windows account. On a new PC the app makes a new authority. Firefox may need its own setting.

## 6. Configuration menus

### How saving works

```
menus → settings.toml → generated file ──includes──> custom file (yours)
```

1. Build the new file in a temporary place.
2. Validate it.
3. Back up the current one.
4. Swap it in, then reload or restart.
5. If the service does not come back, restore the backup and show the error.

| Service | Check before applying | Your custom lines |
|---|---|---|
| Nginx | `nginx -t` | Can **add** directives. Repeating a generated one is an error, shown with its line. |
| PHP | start `php` with the file, read warnings; form type checks | Loaded last, so they win |
| MySQL | `mysqld --validate-config` | Included last, so they win |
| MariaDB | start `mariadbd --help --verbose` with the file | Included last, so they win |
| PostgreSQL | builder to confirm a dry-run check | Included last; `ALTER SYSTEM` values beat both |

To change a generated Nginx directive that has no menu, use **Take over this file**: the app stops rewriting it until you hand it back.

If a custom line overrides a menu value, the menu says so instead of pretending its value applies.

### What the screens contain

Each settings screen has three views:

- **Common:** grouped, explained controls.
- **All settings:** searchable list of everything the server reports (PostgreSQL `pg_settings`, MySQL/MariaDB server variables, PHP ini values), each editable where the server allows it. Nginx has no such list.
- **File:** text editor for the custom file, and read-only view of the generated one.

| Screen | Common groups |
|---|---|
| Nginx | ports, workers and connections, upload size, timeouts, gzip, logging, per-site options |
| PHP | version, worker count, memory and upload limits, execution time, error display, time zone, OPcache, Xdebug, extensions on/off |
| MySQL / MariaDB | port, charset and collation, memory and buffers, connections, SQL mode, slow-query log, users and passwords |
| PostgreSQL | port, memory, connections, logging, authentication, roles |

Menus are driven by one description file per service (key, label, help, type, default, limits, versions it applies to, and whether it needs reload, restart or first-time setup). One form component renders all of them. First-time-only values (for example `lower_case_table_names`, PostgreSQL encoding) are read-only once data exists.

### PHP version manager

```
┌ PHP versions ──────────────────────────────────────────────────┐
│ 8.4.x   installed   ● default   3 sites   [Settings] [Update]  │
│ 8.2.x   installed               1 site    [Settings] [Remove]  │
│ 7.4.x   available   no longer gets security fixes   [Install]  │
└────────────────────────────────────────────────────────────────┘
```

- Install, update and remove versions from the verified list (section 9), using the 64-bit non-thread-safe builds.
- Pick a default and, per site, a different version. Several run side by side, each with its own worker pool, ports, `php.ini` and extension choices under `config/php/<series>/`.
- A patch update keeps your settings and extensions. The old folder is removed only after the new one starts.
- A version cannot be removed while it is the default or a site uses it. The screen names those sites.
- **Terminal PHP (optional):** `bin/php/current` points to the default version. On request, and after you confirm, the app adds it to your user PATH, and removes it again when you turn this off. If another PHP comes earlier in PATH, the app says so.

### PHP extension editor

```
┌ Extensions: PHP 8.4 ▾          search: ______      [Add file…] ┐
│ [on]  curl        built for this version           [Settings]  │
│ [on]  pdo_mysql   built for this version           [Settings]  │
│ [off] xdebug      available to download            [Get]       │
│  —    json        part of PHP, always on                       │
└────────────────────────────────────────────────────────────────┘
```

- Lists extensions in the version's `ext/` folder, those built into PHP, and downloadable ones from the verified list.
- Turning one on writes `extension=` or `zend_extension=` as needed, then starts PHP once to check it loads. A load warning (missing dependency, wrong build) undoes the change and shows the message.
- **Settings** shows that extension's own ini values with the same controls as other settings screens.
- **Add file** accepts a `.dll` you supply. It must match the PHP series, 64-bit and non-thread-safe. An extension is program code that runs as you, so the app warns before adding an unverified one.
- Changes apply to web and terminal PHP of that version, after its workers restart.
- Extensions switched on in your custom ini file are shown as such and cannot be toggled here.

## 7. Database engines and data safety

- MySQL is on by default. MariaDB and PostgreSQL are installed when first chosen. All three can run at once. The main MySQL-family engine takes port 3306, so project settings keep working when you switch; a second one beside it takes 3307.
- Data folders are per engine and per release series. Engines never share one.
- Patch updates (8.4.1 → 8.4.2) reuse the folder, after a backup. Downgrades are refused.
- A new series or engine starts empty. **Copy databases** moves data with dump and restore and leaves the source untouched. MySQL ↔ PostgreSQL conversion is not offered.
- The app never deletes a data folder on its own.

**Accounts.** Default is `root` (or `postgres`) with no password, loopback only, so projects work unchanged, as in Laragon. Any program on your PC can then read and change the data. A "Set password" button is on the database screen. For PostgreSQL it must also change `pg_hba.conf` from `trust` to `scram-sha-256`, or the password is never asked for. Stored passwords are encrypted for your Windows account. If one cannot be decrypted (another PC or account), the app asks for it again; without it, it offers a forced stop only after warning you.

## 8. Database editor

```
┌ MySQL 8.4 ▾ ─────┬ users │ SQL 1 ───────────────────────────────┐
│ ▾ shop           │ [Data] [Structure] [Indexes] [Relations]     │
│    orders        │ filter: ______________            + row      │
│  ▸ users         │ id │ name   │ email          │ created_at    │
│ ▸ blog           │  1 │ Sam    │ sam@shop.test  │ NULL          │
│                  │ 500 rows per page   ‹ ›   [Review 2 changes] │
└──────────────────┴──────────────────────────────────────────────┘
```

**Features, in build order**
1. Browse servers, databases, schemas, tables and views; paged data with sort and filter.
2. SQL tabs: highlighting, completion, history, cancel, result grid, plan view.
3. Edit, insert and delete rows.
4. Create and alter tables, indexes and foreign keys; create and drop databases.
5. Import and export: SQL through `mysqldump`, `mariadb-dump`, `pg_dump`; CSV through the app.

**Rules**
- Editing needs a primary key or a unique key without NULLs. Otherwise the table is read-only, with the reason shown.
- Changes are collected, shown as SQL, and applied in one transaction. Each statement must affect exactly one row, or all are rolled back. This depends on the storage engine supporting transactions; for ones that do not, say so before applying.
- Values go as parameters; names are quoted per engine.
- NULL and empty text look and edit differently. Binary values are read-only hex. Large integers and decimals stay text, so the browser cannot round them.
- Results are capped (default 10,000 rows) with a notice.
- Structure changes show their SQL first. Dropping anything asks you to type its name.
- SQL you type runs as typed.

**Inside:** one interface with two drivers, MySQL/MariaDB and PostgreSQL. Suggested: `mysql_async` and `tokio-postgres`, because a generic editor must read unknown column types. The builder should confirm both handle every common type.

## 9. Downloads

- A list inside the app gives each version's official address and SHA-256. A mismatch aborts.
- Unpack to a temporary folder, reject paths that escape it, then rename into place.
- Check for the Visual C++ runtime that PHP and the databases need, and link to Microsoft's installer.
- You can also drop your own version into `bin/<service>/`. The app marks it unverified.
- Adding new versions needs an app update at first. A signed online list can come later.

## 10. App security

- The window loads only files shipped with the app, under a strict content security policy.
- Database values and log lines are always shown as text, never as HTML.
- Commands from the window take typed arguments and check names and paths in Rust.
- Config values cannot contain line breaks, so one field cannot inject extra directives.
- Known limit: `hosts-helper.exe` sits in a folder your account can write, so malware running as you could replace it before you approve a UAC prompt. Code signing and an installed (non-portable) helper reduce this.

## 11. Testing

- Unit tests: config generation, name checks, hosts block editing, state changes, SQL building and quoting.
- Integration tests on Windows with real binaries: first run, start, stop, bad config rolls back, port taken, app killed then restarted, data survives a patch update.
- Editor tests run against all three databases with awkward types and names.

## 12. Stages

| Stage | Contents | Done when |
|---|---|---|
| 1 | Downloads, service manager, Nginx + PHP + MySQL, sites, hosts, HTTPS, tray, logs | A folder in `www/` opens at `https://name.test` on a clean PC |
| 2 | All settings screens, PHP version manager and extension editor, MariaDB, PostgreSQL, database version switching | A bad setting or extension rolls back; two sites run different PHP versions; data survives every switch |
| 3a | Editor features 1–2 | You can explore and query all three |
| 3b | Editor features 3–5 | You can manage a project's database without another tool |

Each stage gets its own implementation plan. Stage 3 is the largest.

## 13. Calls made for you

You chose Tauri, the stack, `.test` sites, the settings menus and the editor. These were not your decisions, so change any of them:

- Name "Devstack"; Svelte for the screens.
- Database accounts have no password by default, loopback only.
- Ports as in section 4; 4 PHP workers; 10,000-row result cap.
- Administrator prompt when the hosts file needs changing, rather than a background Windows service.
- Version list ships inside the app.
- Stage order in section 12.
- The PHP manager can also switch the PHP used in your terminal (off until you turn it on).

## 14. Left to the builder

Visual style, crate and component choices beyond those above, exact option lists, version numbers (current stable release at build time), and confirming every command-line flag here against the versions shipped.
