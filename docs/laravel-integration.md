# Laravel in Liberty: what is possible

Analysis, 7 December 2026. Written before any of it was built. Built since: the
repairs, project detection, health checks, one-click setup and `.env` sync.
Herd means Laravel Herd for Windows 2.4.0.

## Short version

- Herd is no longer only a server manager. It has sites, services, mail, a debug
  window, branch workspaces, an AI chat panel and one-click cloud deploys. Much
  of the debugging and all of the services cost €99 a year.
- Liberty already has the base (sites, HTTPS, PHP versions, three databases, a
  database editor, Mailpit). It knows nothing about Laravel itself.
- Where Liberty can clearly beat Herd: **the app and its environment stay in
  agreement** (`.env` sync, health checks, one-click fixes), **the database tools
  understand migrations and models**, and **everything is free**.
- Fix first: new Laravel apps use SQLite, and Liberty's PHP ships with it switched
  off. A Laravel project created in Liberty today cannot open its database.

## Herd and Liberty today

| Area | Herd | Liberty today |
|---|---|---|
| `.test` sites, HTTPS, PHP per site | Free | Yes |
| Composer, Laravel installer, `php` in any terminal | Free | Composer for "New project" only |
| Node versions | Free | No |
| MySQL, MariaDB, PostgreSQL | Pro | Yes |
| Redis, Meilisearch, S3 storage, Reverb, MongoDB | Pro | No |
| Mail catcher | Pro | Mailpit |
| Dumps, queries, jobs, N+1 detection | Pro | No |
| Xdebug on demand | Pro (manual setup is free) | Download and toggle |
| Log viewer | Yes | Raw server logs |
| `herd.yml` project file | Free | No |
| Dev server (`artisan dev`) started for you | Needs Herd Studio | No |
| Branch workspaces with their own database | Yes | No |
| Public sharing | Expose | No |
| Command line | Large (`herd ...`) | None |
| MCP server for coding agents | Yes | No |
| Cloud and Forge deploys | Yes | No |
| Built-in database editor | No | Yes |

Herd's own gaps on Windows: no profiler (macOS only), no Pail, workspaces are
full copies, no Typesense. Users also report instability and, this week, PHP 8.6
shipping without the Redis and Herd extensions.

## The foundation: a Laravel project is its own thing

Almost every idea below needs this. "Add project" points at any folder (or clones
a repository). Liberty reads `composer.json`, `.env` and `package.json` and knows:
Laravel version, required PHP and extensions, database, queue, cache, mail,
broadcasting, and which packages are installed (Reverb, Horizon, Scout, Octane,
Telescope, Boost). A project then gets its own screen.

Size: **S** small, **M** medium, **L** large.

## 1. Environment sync (your idea)

How it should behave:

- Liberty owns only **connection keys**: `APP_URL`, `DB_*`, `MAIL_*`, `REDIS_*`,
  `REVERB_*`, `AWS_*` (local storage), `MEILISEARCH_*`, `SCOUT_DRIVER`, and
  `SESSION_DOMAIN` and `SANCTUM_STATEFUL_DOMAINS` (they follow `APP_URL`).
- It shows a **side-by-side difference** first and writes only what you accept.
- Comments, order and unknown keys stay exactly as they were. The old file is
  backed up before each write.
- It **never touches** `APP_KEY` (except creating a missing one) or your API keys,
  and never writes to a file with `APP_ENV=production`.
- Two directions: app to `.env` (change a port, every project follows), and `.env`
  to app (the project names a database that does not exist: offer to create it).

| Idea | Size |
|---|---|
| Sync connection keys, with preview and backup | M |
| Switch a project from SQLite to MySQL or PostgreSQL: create database and user, write `.env`, migrate, optionally copy the data | M (data copy L) |
| Compare `.env` with `.env.example`, list missing and extra keys | S |
| `.env` editor with descriptions, secrets hidden | M |
| Named profiles ("local MySQL", "local Postgres", "testing") | M |
| Create the testing database and `.env.testing` | S |
| Warn when a cached config makes `.env` changes have no effect, offer `config:clear` | S |

## 2. Getting a project running

| Idea | Size |
|---|---|
| Add an existing folder with detection | S |
| Clone a Git repository, then run the whole setup | M |
| One-click setup: composer install, `.env`, key, database, migrate, seed, storage link, npm install, hosts, HTTPS | M |
| New project wizard with starter kits (React, Vue, Svelte, Livewire), database, Pest | M |
| Health check with a fix button per line: PHP version, extensions, database reachable, `APP_KEY`, storage link, pending migrations, stale caches, hosts entry, trusted certificate, ports | M |
| `liberty.yml` in the repository so a teammate gets the same PHP, services and name | M |
| Import `herd.yml`, Laragon sites, Sail's `compose.yaml` | S each |
| Upgrade check before moving to a newer PHP or Laravel | M |
| Faster installs: offer a Windows Defender exclusion for the projects folder. It lowers protection there, so ask first | S |

## 3. Running processes

| Idea | Size |
|---|---|
| Per-project process panel: `artisan dev` or Vite, `queue:work`, `schedule:work`, Reverb. Start, stop, restart, output, restart on crash | M |
| Start them on first visit, stop when idle | L |
| Restart the queue worker when code changes | S |
| Vite over HTTPS with Liberty's certificate, no config edits by hand | M |
| WebSocket proxy so `wss://app.test` reaches Reverb | S |
| Show scheduled tasks with next run, and "run now" | S |

Liberty's process supervisor already does start, stop and logs, so this reuses it.

## 4. Node

Install and switch Node versions per project (read `.nvmrc`), run npm, pnpm or
bun scripts from the app. **M.** The official Node zips can be downloaded and
checked the same way PHP is, so no extra version manager is needed.

## 5. Services

| Service | Windows build | Notes | Size |
|---|---|---|---|
| Redis | `redis-windows` community build | Not from Redis Ltd; meant for development | M |
| Garnet (Redis-compatible, Microsoft) | Official zip | Alternative to Redis; some commands missing | M |
| phpredis extension | Per PHP version | Needed with either of the two | S |
| Meilisearch | Official `.exe` | | S |
| RustFS (S3 storage) | Official zip | MinIO is archived, so do not use it | M |
| Reverb | Runs from the project | A process, not a download | S |
| MongoDB | Official zip | Plus the PHP extension | M |
| SQLite | Part of PHP | Add it to the database editor | M |
| Typesense | None | Needs WSL or Docker. Skip | - |

Plus: several instances of one service on different ports, and a "services this
project needs" list that starts them together.

## 6. Debugging

| Idea | Size |
|---|---|
| Laravel log viewer: levels, search, grouped errors, click a stack line to open your editor | M |
| Mail inbox inside Liberty (Mailpit has an API), one mailbox per project | M |
| One click to install and open Telescope or Pulse | S |
| Xdebug only when the browser asks for it, with PhpStorm and VS Code setup | M |
| Live window for `dump()`, queries, jobs, outgoing HTTP, cache, N+1 warnings | L |
| Request replay and compare timings before and after a change | L |
| Profiler (Herd has none on Windows) | L |

The live window is Herd Pro's headline feature. The cheaper route is a small dev
package that Liberty adds to the project and that listens to Laravel's own events.
Herd instead loads a PHP extension, which its docs warn can break apps.

## 7. Database tools that understand Laravel

This is where Liberty is already ahead.

| Idea | Size |
|---|---|
| Migrations: status, run, roll back, with a backup taken first | S |
| Show the SQL a pending migration will run | S |
| `migrate:fresh --seed` with a snapshot and one-click restore | S |
| Named database snapshots, tied to Git branch | M |
| Turn a table you built in the editor into a migration file | M |
| Model browser: columns, relations, jump from a row to related rows | L |
| Open the query log's slow query in the editor with `EXPLAIN` | M |

## 8. Code and commands

| Idea | Size |
|---|---|
| Artisan runner with search, argument forms and history | M |
| Tinker panel with saved snippets | M |
| Route list with search, open URL or controller | S |
| Queue view: pending and failed jobs, retry, forget | M |
| Run Pest or PHPUnit, show failures, coverage | M |
| Pint, PHPStan, `composer audit`, outdated packages | S |
| Terminal that uses the **project's** PHP (today it uses the default one) | S |

## 9. Branch workspaces

A second copy of the app from a Git worktree, at `branch.app.test`, with its own
database (shared, cloned or empty), its own `.env` and ports. Merge or delete from
the app. Useful for reviews and for running several coding agents at once.
**L.** Git worktrees avoid the full copies Herd makes on Windows, though
`vendor` and `node_modules` still need installing per workspace.

## 10. Coding agents

| Idea | Size |
|---|---|
| `liberty` command line: sites, services, database, mail, logs, setup | M |
| MCP server over the same commands, so agents can read logs, mail, queries and health | M |
| One click to install Laravel Boost and point it at the right `php.exe` | S |
| "Copy this error with context" for pasting into any assistant | S |

Not recommended: a built-in AI chat like Herd Studio. Agents already exist; give
them good access instead.

## 11. Sharing and going live

| Idea | Size |
|---|---|
| Share a site with a Cloudflare quick tunnel (no account; no server-sent events, new address each time) | S |
| Expose or ngrok as options | S |
| Show a QR code to test on a phone | S |
| Webhook inspector with replay (Stripe and the like) | L |
| Pre-deploy check: debug off, caches, pending migrations | S |
| Deploy to Laravel Cloud or Forge | L |
| Pull a copy of a staging database with personal data masked | L |

## What Windows will not do natively

- **Horizon** needs `pcntl`. It installs only by ignoring the requirement and does
  not run. Offer the queue view in section 8 instead.
- **Pail** is not available on Windows. The log viewer replaces it.
- **Job timeouts** in `queue:work` also depend on `pcntl`; a stuck job stays stuck
  until the worker is restarted.
- **Octane**: FrankenPHP now ships a Windows build and RoadRunner has one, but
  Laravel's documentation does not promise either on Windows. Needs a trial first.
- **Wildcard names**: the hosts file has none, and each change raises an
  administrator prompt. Workspaces and per-tenant subdomains need either a helper
  installed once as a Windows service, or a small local DNS server for `.test`.
  Decide this before section 9.
- WSL or Docker support would solve the Linux-only items and roughly double the work. Skip.

## Three ways to build it

| Route | You get | Trade-off |
|---|---|---|
| **A. Project first** (recommended) | Detection, setup, `.env` sync, health checks, processes, database tools | Debug window and services come later |
| B. Herd parity first | Redis, search, storage, Node, command line | Long road before anything is better than Herd |
| C. Debugging first | The live debug window | The riskiest part first, on top of no project model |

A is recommended because your own example, `.env` sync, sits in it, nearly every
other idea depends on the project model, and it is where Herd is weakest.

## Order for route A

0. **Repairs:** SQLite extensions on, project's own PHP in its terminal, `APP_URL`
   set on new projects.
1. **Projects:** add or clone, detection, one-click setup, health check.
2. **Sync:** `.env` sync, database switch, `liberty.yml`.
3. **Running:** process panel, Node, Vite over HTTPS, Reverb proxy.
4. **Daily tools:** logs, mail, migrations and snapshots, Artisan, queue view.
   Built. Not in it: opening a log line in an editor, forms for Artisan options.
5. **Services:** Redis, Meilisearch, RustFS.
   Built. Not in it: Garnet, MongoDB, several copies of one service.
6. **Agents:** command line, MCP server, Boost.
   Built. Not in it: "copy this error with context", a command for every screen,
   the stateless MCP version of July 2026.
7. **Advanced:** debug window, workspaces, sharing, deploys.

## Sources

Not every Herd page was read; Forge details in particular are second hand. User
complaints come from community issue reports and were not reproduced.

- [Herd home and pricing](https://herd.laravel.com/), [Windows changelog](https://herd.laravel.com/changelog/windows)
- Herd Windows docs: [command line](https://herd.laravel.com/docs/windows/advanced-usage/command-line.md), [services](https://herd.laravel.com/docs/windows/herd-pro-services/services.md), [insights](https://herd.laravel.com/docs/windows/debugging/insights.md), [herd.yml](https://herd.laravel.com/docs/windows/sites/herd-yaml.md), [workspaces](https://herd.laravel.com/docs/windows/sites/workspaces.md), [dev server](https://herd.laravel.com/docs/windows/herd-studio/dev-server.md), [profiler](https://herd.laravel.com/docs/windows/debugging/profiler.md)
- Laravel docs: [releases](https://laravel.com/docs/releases) (13.x, PHP 8.3+), [installation](https://laravel.com/docs/installation), [Vite](https://laravel.com/docs/vite), [scheduling](https://laravel.com/docs/scheduling), [Horizon](https://laravel.com/docs/horizon), [Octane](https://laravel.com/docs/octane)
- [PHP 8.6 extension report](https://github.com/beyondcode/herd-community/issues/1817), [Windows stability report](https://github.com/beyondcode/herd-community/issues/1477), [Horizon on Windows](https://github.com/mikebowyerdev/horizon-windows)
- [Garnet](https://github.com/microsoft/garnet), [redis-windows](https://github.com/redis-windows/redis-windows), [MinIO (archived)](https://github.com/minio/minio), [Cloudflare quick tunnels](https://developers.cloudflare.com/cloudflare-one/connections/connect-networks/do-more-with-tunnels/trycloudflare/)
