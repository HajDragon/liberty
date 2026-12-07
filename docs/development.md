# Development

Rust engine, Tauri window, Svelte interface.

## Build

    pnpm --dir ui install
    cargo build --release -p hosts-helper -p liberty-cli
    ui\node_modules\.bin\tauri.cmd build

The three programs land in `target\release`. A plain `cargo build` of the app expects the
interface dev server (`pnpm --dir ui dev`).

## Test

    cargo test --workspace
    pnpm --dir ui check

GitHub runs these on every push and pull request (`.github/workflows/ci.yml`), plus:

    cargo fmt --all --check
    cargo clippy --workspace --all-targets --locked -- -D warnings

CodeQL (`codeql.yml`) also scans the Rust and TypeScript on pull requests, on `main` and
weekly. Findings are under the repository's Security tab.

The tests that run real servers download them into a folder you choose:

    $env:LIBERTY_TEST_ROOT = "C:\path\to\scratch"
    cargo test -p liberty-core --test real -- --ignored --test-threads=1
    cargo test -p liberty-db --test real -- --ignored --test-threads=1

Set `LIBERTY_ROOT` to run the app against a folder other than the one it is in.

## Layout

| Path | Contents |
|------|----------|
| `crates/core` | downloads, config, services, sites, certificates, PHP, backups |
| `crates/db` | database editor for MySQL, MariaDB, PostgreSQL and SQLite |
| `crates/hosts-helper` | the only part that runs with administrator rights |
| `crates/cli` | `liberty-cli`: command line and MCP server |
| `src-tauri` | window, tray and the requests the interface can make |
| `ui` | the interface |

## Screenshots

The images in `docs/images` come from a copy running in `C:\Liberty` with made-up data
(sites `shop` and `blog`), captured at 1240 x 800 and 1.5x scale. The "update hosts file"
card was hidden for the dashboard shots.

## Release notices

    python scripts/third_party_notices.py THIRD-PARTY-NOTICES.txt

Ship that file in the release zip, with `LICENSE`, `NOTICE.md` and the font license.
