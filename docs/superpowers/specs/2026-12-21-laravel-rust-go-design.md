# Laravel Rust and Laravel Go in Liberty (release 0.2.0)

Status: approved 2026-12-21.

## Goal

Create and manage Laravel projects in PHP, Rust or Go from Liberty, with a package browser and
manager for Composer, Cargo and Go modules.

The frameworks are the official ones, [Laravel Rust](https://laravel.com/rust) and
[Laravel Go](https://laravel.com/go). Both are **beta** (announced 1 and 2 December 2026), so
their commands and layout can still change under us.

## Approaches considered

1. **Framework as a property of a project (chosen).** Each site is detected as PHP, Rust or Go and
   the existing Laravel screen, processes, logs and database tools branch on it. Least new code,
   one place to manage everything.
2. Separate Rust and Go screens. Clearer code per language, but duplicates most of the screen.
3. Wrap `laravel dev` and show its output. Smallest, but no per-process stop, logs or health.

## What gets built

**Toolchains**
- Laravel CLI 0.5.5 and Go 1.27.5 join the download list with pinned SHA-256, like Node.
  Liberty calls its own copy by full path: the `laravel` already on PATH is the old installer.
- Rust comes from rustup on this PC (1.99 or newer) plus the MSVC build tools. Liberty detects
  them and says what is missing.

**New project**
- Choosing Laravel then requires choosing PHP, Rust or Go. Nothing is preselected.
- Rust and Go use `laravel new <name> --rust` / `--go`, then a free port is written to `.env`.

**Sites and serving**
- Detection: `artisan` (PHP); `laravel-rust` in `Cargo.toml` (Rust); `go.laravel.com` in `go.mod`
  (Go). Existing folders are picked up the same way.
- Nginx proxies `name.test` to the project's own port (`SERVER_PORT`), with WebSocket upgrade,
  and `APP_URL` is set to the site address.

**Managing a Rust or Go project** (same tabs as PHP)
- Health with fix buttons: toolchain, `.env`, app key, npm packages, database, migrations, hosts,
  certificate, port.
- Processes: server with reload, queue worker, scheduler, Vite, Reverb. Start, stop, output.
- Logs: process output and `storage/logs` daily files (their formats differ from PHP's).
- Database: `DATABASE_URL` pointed at Liberty's PostgreSQL, MySQL, MariaDB or SQLite, including
  the code change a driver switch needs (Cargo feature; Go driver import, only when
  `bootstrap/app.go` still looks as generated, otherwise Liberty shows the lines to change).
  Migrate, rollback, fresh, seed, snapshots, data editor.
- Commands: the list from the project's own `list`, run with the same guards as Artisan
  (refused in production, snapshot before anything that changes the database).
- Queue and failed jobs, caught mail (Mailpit), Redis and S3 services.
- Build, test, format and lint buttons.
- Coding agents: Liberty's MCP server works for all three; its tools learn the framework.

**Packages** (new tab per project, PHP included)
- Search Packagist, crates.io or pkg.go.dev; list installed with versions; add, remove, update.
- The exact command is shown before it runs. Names and versions are validated first.
- Recommended packages per language. Rust and Go have no published first-party package set yet,
  so theirs are framework features, drivers and a few well-known libraries.

## Not in scope

- Converting a project from one language to another.
- Installing Rust or the MSVC build tools for you.
- Production deployment.

## Tests and release

- Unit tests for detection, `.env` planning, the proxy config, command-list and log parsing,
  search-response parsing and package-name validation.
- One ignored end-to-end test that creates, builds and serves a Rust and a Go project.
- `cargo test --workspace`, `cargo fmt --check`, `clippy -D warnings`, `pnpm check`.
- Work on `feature/laravel-rust-go` from `origin/main` in its own worktree, open a pull request,
  wait for CI, release 0.2.0 on GitHub, then replace only the three programs in
  `C:\software\devstack-app` (your `www`, `data` and `config` stay). You quit Liberty from the tray
  first.

## Downloads needed for the trial run (into a scratch folder)

| File | Source | Size |
|---|---|---|
| `laravel-cli-x86_64-pc-windows-msvc.zip` | github.com/laravel/cli-releases v0.5.5 | 1.4 MB |
| `go1.27.5.windows-amd64.zip` | go.dev/dl | 79 MB |

Creating the trial projects also downloads their crates, Go modules and npm packages.

## The unmerged commit

`0a09595` "Fix the problems found in Bo's review" exists only on your local `fix/bo-feedback`. It
changes site detection, which this work also changes. Proposal: include it as the first commit of
the new branch (without its attribution lines), leaving `fix/bo-feedback` untouched.

## Risks

- Beta frameworks: a new release can break creation or commands.
- Not yet proven here: that an MSVC Rust build links on this PC, and which questions the Laravel
  CLI asks during creation. Both are checked first.
