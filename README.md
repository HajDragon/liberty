# Liberty

A local web development stack for Windows: Nginx, PHP, MySQL, with MariaDB and
PostgreSQL as alternatives, `.test` sites with HTTPS, and a database editor.
Rust engine, Tauri window, Svelte interface.

**Looks.** White (default) and black, plus the colourful glass themes, under
Preferences. Any of them can sit on one of ten bundled photos or one of your own;
[photo credits](ui/public/wallpapers/README.md).

## Run it

Put `liberty.exe`, `hosts-helper.exe` and `liberty-cli.exe` in an empty folder and
start `liberty.exe`. Everything (servers, data, settings, sites) is kept in that
folder. On the Dashboard choose **Install** to download the default stack, then
**Start all**.

Windows asks for permission twice, only when you press the matching button:
**Update hosts file** (so `name.test` opens) and **Trust it** on the Sites screen
(so HTTPS shows no warning).

## Laravel

The **Laravel** screen checks each project and repairs what it can, **Set up
project** gets a fresh clone running, and the `.env` card shows every change
before writing it (the old file is kept in `backups\env`). Liberty never changes
a project whose `APP_ENV` is `production`.

**Processes** runs Vite, the queue, the scheduler and Reverb for each project;
they stop with Liberty. Vite runs over plain http on this PC, exactly as `npm run
dev` would, so no browser has to trust a certificate for your scripts.

Firefox and Zen keep their own list of certificate authorities. If they warn on a
`.test` site, import `certs\liberty-ca.crt` in their certificate settings rather
than accepting the warning. Node on your PC is used; without
one, install it on the Packages screen. `.nvmrc` is not read.

Each project also has these tabs:

- **Logs:** `storage/logs`, grouped, with stack traces (the last 2 MB of a file).
- **Mail:** what Mailpit caught. Apply the `.env` changes and each project gets
  its own inbox. HTML mail is shown without scripts or remote images.
- **Database:** migrate, roll back, seed and rebuild. A snapshot is saved before
  each change; restoring one replaces the whole database. Snapshots are in
  `backups\snapshots` and work only for Liberty's own servers and SQLite files
  inside the project.
- **Artisan:** run any command by its full name. Commands that keep running or
  need a terminal are refused.
- **Queue:** waiting jobs (listed for the database queue, counted for Redis) and
  failed jobs, with retry.

**Services** on the Overview tab installs and starts Redis, Meilisearch and
RustFS (S3 storage), all reachable from this PC only. The `.env` card then
connects the project; moving cache, sessions, queue or files to them is offered
but left unticked. Redis on Windows is a community build. PHP 8.6 has no Redis
extension yet. A Meilisearch update starts with an empty index: run
`php artisan scout:import` again.

## Your projects' databases

The **Database** screen lists each Laravel project with the database its `.env`
names, and **Edit data** on the Laravel screen opens it. MySQL, MariaDB and
PostgreSQL databases on Liberty's own servers open in the full editor. A SQLite
file inside the project opens for browsing, row editing, SQL and CSV, with the
app still running; **Save a snapshot** first if the data matters. Not for SQLite:
structure editing, and editing rows of a table without a primary or unique key.
Databases on other servers and of production projects are not opened.

## Command line and coding agents

`liberty-cli.exe php`, `composer` and `artisan` use the PHP of the project folder
you are in, without changing your PATH. `status`, `start`, `stop`, `restart` and
`health` talk to the running window. Run it without arguments for the list.

**Coding agents** on a project's Overview tab adds Liberty's MCP server to the
project's `.mcp.json` and can install Laravel Boost, pointed at the right PHP.
Existing agent files are copied to `backupsgents` first. Liberty never writes
your global agent settings; **Copy settings** is for agents that need that.

Through Liberty an agent can see servers, sites, health, process output, queue
jobs and caught mail, start and stop servers and processes, and save a database
snapshot. It cannot delete, restore, run SQL, or touch the hosts file,
certificates or PATH. This limits Liberty's server only: an agent with a terminal,
or Boost's own database tool, can do more. Requests are accepted only from your
Windows account, over `127.0.0.1`.

## Build

    pnpm --dir ui install
    cargo build --release -p hosts-helper -p liberty-cli
    ui\node_modules\.bin\tauri.cmd build

The three programs land in `target\release`. A plain `cargo build` of the app expects
the interface dev server (`pnpm --dir ui dev`).

## Test

    cargo test --workspace
    pnpm --dir ui check

The tests that run real servers download them into a folder you choose:

    $env:LIBERTY_TEST_ROOT = "C:\path\to\scratch"
    cargo test -p liberty-core --test real -- --ignored --test-threads=1
    cargo test -p liberty-db --test real -- --ignored --test-threads=1

## Layout

| Path | Contents |
|------|----------|
| `crates/core` | downloads, config, services, sites, certificates, PHP, backups |
| `crates/db` | database editor for MySQL, MariaDB, PostgreSQL and SQLite |
| `crates/hosts-helper` | the only part that runs with administrator rights |
| `crates/cli` | `liberty-cli`: command line and MCP server |
| `src-tauri` | window, tray and the requests the interface can make |
| `ui` | the interface |
| `docs/design.md` | the design |

## Not yet verified

Never run on a real system: editing the hosts file, trusting the certificate,
adding PHP to PATH. Not covered by a test: the tray menu, Symfony projects,
removing packages, adding an extension file, the file pickers, and the app's
"set password" and "remember password" requests (their parts are tested).

## Known limits

- PostgreSQL loads a whole ad-hoc query result before showing the first 10,000 rows.
- CSV export writes NULL and empty text the same way.
- Editing a MySQL column drops its comment and `ON UPDATE` rule.
- No automatic backup before moving a database to a newer patch release (the
  design asks for one). Use **Backup** first.
- Xdebug and the Redis extension are the only downloadable ones.
- No installer or automatic updates.

Interface font: [Libron](https://github.com/nicoverbruggen/libron) by Nico
Verbruggen, SIL Open Font License (`ui/public/fonts/LICENSE-Libron.txt`).
