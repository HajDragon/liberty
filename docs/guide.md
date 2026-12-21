# Guide

How the parts of Liberty behave. For installing, see the [README](../README.md).

## Laravel

The **Laravel** screen checks each project and repairs what it can, **Set up project** gets
a fresh clone running, and the `.env` card shows every change before writing it (the old
file is kept in `backups\env`). Liberty never changes a project whose `APP_ENV` is
`production`.

**Processes** runs Vite, the queue, the scheduler and Reverb for each project; they stop
with Liberty. Vite runs over plain http on this PC, exactly as `npm run dev` would, so no
browser has to trust a certificate for your scripts. The newer of Liberty's Node (Packages
screen) and the one on your PC is used.

A project with `.nvmrc` or `.node-version` (a number such as `22` or `22.3.1`) runs on that
version if it is installed by Liberty, by nvm-windows, or is the one on your PC. Otherwise the
default is used and the health check or the dev server output says so. Liberty does not download a version by itself.

Each project also has these tabs:

- **Logs:** `storage/logs`, grouped, with stack traces (the last 2 MB of a file).
- **Mail:** what Mailpit caught. Apply the `.env` changes and each project gets its own
  inbox. HTML mail is shown without scripts or remote images.
- **Database:** migrate, roll back, seed and rebuild. A snapshot is saved before each
  change; restoring one replaces the whole database. Snapshots are in `backups\snapshots`
  and work only for Liberty's own servers and SQLite files inside the project.
- **Artisan:** run any command by its full name. Commands that keep running or need a
  terminal are refused.
- **Queue:** waiting jobs (listed for the database queue, counted for Redis) and failed
  jobs, with retry.

**Services** on the Overview tab installs and starts Redis, Meilisearch and RustFS. The
`.env` card then connects the project; moving cache, sessions, queue or files to them is
offered but left unticked. Redis on Windows is a community build. PHP 8.6 has no Redis
extension yet. A Meilisearch update starts with an empty index: run
`php artisan scout:import` again.

## Request timing

The **Timing** tab of a Laravel project shows how long requests took: the spread of response times, requests over time, the slowest routes and the latest requests. Nginx records it in `logs\timing.log`: time, site, method, status, duration and path, without the query string. Nothing in your project changes.

Nginx does not know your routes, so numbers and IDs in a path are grouped as `:id`. Files such as CSS and images, and WebSockets, are not counted. **Record timing** switches it for all sites; it is separate from Nginx's access log. The tab reads the latest 4 MB of the log.

## Dumps

The **Dumps** tab of a Laravel (PHP) project lists every `dump()` and `dd()` it runs: in pages, background requests, queue jobs and Artisan commands. The page or terminal shows them as before. **Record dumps** is off until you turn it on, and applies to all sites.

While on, PHP, in Liberty's terminals and on your PATH too, loads a small file of Liberty's before each script (`auto_prepend_file`), which defines `dump()` and `dd()` first. Turning it on or off restarts PHP; restart the queue and scheduler too. A project that declares its own `dump()` or `dd()` without checking `function_exists` stops with an error while this is on. Code that calls Symfony's dumper directly, without those two functions, is not listed.

Dumped values are kept in `logs\dumps.jsonl`, and can contain anything your code passed, passwords included. **Clear all** empties it. The file is not shown on the Logs screen or to connected coding agents.

## Sites for your own server

A site can pass its requests to a server of the project's own, such as Next, Nuxt or Django. Under **Sites → Options**, set **Proxy to port** and, if Liberty should start it, the command, for example `npm run dev`. The command runs in the site folder with `PORT` set and the site's PHP and Node on PATH. **Start** and **Output** appear beside the site; the server stops with Liberty. Commands cannot contain quotes; put those in a script file.

Some servers refuse a name they do not know. In Vite add `server: { allowedHosts: ['.test'] }`; in Django add `'.test'` to `ALLOWED_HOSTS`. A server that ignores `PORT` needs the port in its command: `npm run dev -- --port 3000` for Vite, `python manage.py runserver 3000` for Django. Liberty does not install Python; it must be on your PATH. A connected coding agent can start and stop the command you entered, but cannot change it.

## Notifications

Liberty shows a Windows notification when a server or project process fails, and when Mailpit
catches mail. **Preferences** turns them off and has a **Test** button. If the test shows
nothing, check that Windows notifications and Do not disturb allow it. Liberty registers its
name under `HKCU\Software\Classes\AppUserModelId` the first time it shows one.

## Public sharing

**Share** beside a site gives it a temporary `trycloudflare.com` address through a Cloudflare
quick tunnel, for showing work or receiving webhooks. No account is needed. Anyone with the
address can use the site until you press **Stop sharing** or quit Liberty. It never starts by
itself, and connected coding agents cannot start it.

Before sharing a Laravel project, stop Vite and run `npm run build`: while Vite runs, pages load
scripts from your own PC, which looks right to you and broken to everyone else. The same goes for
anything else pointed at a `.test` or localhost address, such as Reverb. Everything in the folder
served is reachable (only dotfiles are refused), so check a site that has no `public` folder.
Visitors all appear as `127.0.0.1`, and a tunnel that restarts gets a new address.

Turn `APP_DEBUG` off first if the project has secrets: debug error pages show them. Cloudflare
sees the traffic, and offers quick tunnels for testing only. A dev server site receives its
`.test` name as `Host`. Sharing is refused for production projects and for configs you manage.

## Updates

Liberty looks for a newer GitHub release when it opens. **Update** in the banner or under
**Preferences** downloads it, checks its SHA-256, moves the old programs to `backups` and
restarts.

## New Laravel projects

A new PHP project asks what `laravel new` asks: a starter kit or not, the frontend (Blade,
React, Svelte, Vue or Livewire), for a starter kit the sign-in provider, single-file Livewire
components and teams, then Pest or PHPUnit and Laravel Boost. Liberty runs Laravel's own CLI
with your answers. The project starts on SQLite; switch databases on the Laravel screen.

## Laravel Rust and Laravel Go

Choose **Laravel** for a new project and then the language; an existing folder is recognised
from its `Cargo.toml` or `go.mod`. Liberty downloads Go and the Laravel CLI itself. Rust
comes from [rustup](https://rustup.rs), with the Microsoft C++ build tools.

These projects serve themselves: Nginx passes `name.test` to the port in `SERVER_PORT`, so
start **App server** under **Processes**. The first build takes minutes. The processes run
the project's own `npm run dev:*` scripts, which rebuild when code changes.

They name their database in one `DATABASE_URL`. Switching it in the `.env` card also adds
the driver to `Cargo.toml` or `bootstrap/app.go`. Snapshots of SQLite files use PHP, so
install a PHP version before migrating a SQLite project.

- **Commands:** the project's own list, plus **Test**, **Build**, **Format** and **Lint**.
- **Logs:** `storage/logs` and what the running processes printed.
- **Packages:** search, add, update and remove. The exact command is shown before it runs.

Not there: rolling back or previewing migrations from the Database tab, and catching mail
(neither framework has an SMTP mailer). Coding agents connect to Liberty's own tools;
Laravel Boost is for PHP.

## Your projects' databases

The **Database** screen lists each Laravel project with the database its `.env` names, and
**Edit data** on the Laravel screen opens it. MySQL, MariaDB and PostgreSQL databases on
Liberty's own servers open in the full editor. A SQLite file inside the project opens for
browsing, row editing, SQL and CSV, with the app still running; **Save a snapshot** first
if the data matters. Not for SQLite: structure editing, and editing rows of a table
without a primary or unique key. Databases on other servers and of production projects are
not opened.

**Add data source** on a project's Database tab puts its database in the Database tool window of
PhpStorm and the other JetBrains IDEs, by writing `.idea\dataSources.xml` in a project you have opened in the IDE before. Your
other data sources stay, the old file is copied to `backups\jetbrains`, and no password is
written. If the IDE already has a data source for that database, nothing is added. Press it
again after you change the database in `.env`.

## Database servers

- **Patch updates.** Before a newer patch release opens a server's data for the first time,
  Liberty copies the data folder to `backups\<server>-data-<old version>-<time>`. If the copy
  fails, the server does not start. Delete old copies yourself.
- **CSV.** NULL is written as `\N`, and an empty field in a text column is imported as empty
  text. In other columns an empty field means NULL, or the column default.
- **Changing a MySQL or MariaDB column** keeps its comment, collation and `ON UPDATE` rule.
  Generated columns are changed in the SQL tab. A MariaDB column's own `CHECK` is not kept.

## Command line and coding agents

`liberty-cli.exe php`, `composer` and `artisan` use the PHP of the project folder you are
in, without changing your PATH. `status`, `start`, `stop`, `restart` and `health` talk to
the running window. Run it without arguments for the list.

**Coding agents** on a project's Overview tab adds Liberty's MCP server to the project's
`.mcp.json` and can install Laravel Boost, pointed at the right PHP. Existing agent files
are copied to `backups\agents` first. Liberty never writes your global agent settings;
**Copy settings** is for agents that need that.

Through Liberty an agent can see servers, sites, health, server and Laravel logs, process
output, queue jobs and caught mail, start and stop servers and processes, and save a database snapshot. It cannot
delete, restore, run SQL, or touch the hosts file, certificates or PATH. This limits
Liberty's server only: an agent with a terminal, or Boost's own database tool, can do
more. Requests are accepted only from your Windows account, over `127.0.0.1`.

Browser console messages are recorded by Laravel Boost, not by Liberty: in a project with
Boost, they are in `storage/logs/browser.log` once you have opened a page.
