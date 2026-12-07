# Devstack

A local web development stack for Windows: Nginx, PHP, MySQL, with MariaDB and
PostgreSQL as alternatives, `.test` sites with HTTPS, and a database editor.
Rust engine, Tauri window, Svelte interface.

## Run it

Put `devstack.exe` and `hosts-helper.exe` in an empty folder and start
`devstack.exe`. Everything (servers, data, settings, sites) is kept in that
folder. On the Dashboard choose **Install** to download the default stack, then
**Start all**.

Windows asks for permission twice, only when you press the matching button:
**Update hosts file** (so `name.test` opens) and **Trust it** on the Sites screen
(so HTTPS shows no warning).

## Build

    pnpm --dir ui install
    cargo build --release -p hosts-helper
    ui\node_modules\.bin\tauri.cmd build

Both programs land in `target\release`. A plain `cargo build` of the app expects
the interface dev server (`pnpm --dir ui dev`).

## Test

    cargo test --workspace
    pnpm --dir ui check

The tests that run real servers download them into a folder you choose:

    $env:DEVSTACK_TEST_ROOT = "C:\path\to\scratch"
    cargo test -p devstack-core --test real -- --ignored --test-threads=1
    cargo test -p devstack-db --test real -- --ignored --test-threads=1

## Layout

| Path | Contents |
|------|----------|
| `crates/core` | downloads, config, services, sites, certificates, PHP, backups |
| `crates/db` | database editor for MySQL, MariaDB and PostgreSQL |
| `crates/hosts-helper` | the only part that runs with administrator rights |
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
- Xdebug is the only downloadable extension.
- No installer or automatic updates. No Redis: it has no official Windows build.

Interface font: [Libron](https://github.com/nicoverbruggen/libron) by Nico
Verbruggen, SIL Open Font License (`ui/public/fonts/LICENSE-Libron.txt`).
