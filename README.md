<p align="center"><img src="ui/public/icon.svg" alt="" width="88"></p>

<h1 align="center">Liberty</h1>

<p align="center">English · <a href="README.nl.md">Nederlands</a> · <a href="README.fa.md">فارسی</a> · <a href="README.zh-CN.md">简体中文</a> · <a href="README.ru.md">Русский</a></p>

<p align="center">A local web development stack for Windows: Nginx, PHP and MySQL with <code>.test</code> sites,<br>HTTPS, a database editor and Laravel tools, all in one portable folder.</p>

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/images/dashboard-dark.png">
    <img src="docs/images/dashboard-light.png" alt="Liberty's dashboard: Nginx, PHP and MySQL running, with two .test sites" width="900">
  </picture>
</p>

> **Early version (0.2.0).** It works for daily Laravel and PHP development, but read
> [Known limits](#known-limits) before relying on it for data you cannot lose.

## What you get

- **Sites.** Every folder in `www` becomes `name.test`, with its own certificate. Folders
  elsewhere can be added. New PHP, static, Laravel (in PHP, Rust or Go), Symfony or WordPress
  projects take one form.
- **PHP.** Versions 8.0 to 8.6 side by side, chosen per site, with extension switches and
  settings.
- **Databases.** MySQL by default, MariaDB or PostgreSQL if you prefer. Browse and edit
  rows, write SQL, view a relation diagram, import and export CSV, back up and restore.
  A Laravel project's SQLite file opens too.
- **Laravel.** Health checks with fix buttons, `.env` changes shown before they are
  written, Vite, queue, scheduler and Reverb, logs, caught mail, migrations with
  snapshots, Artisan and failed jobs.
- **Laravel Rust and Laravel Go (beta).** The same screen creates, runs and manages them:
  health, processes, logs, commands, build and test, and a package browser for Cargo and
  Go modules. PHP projects get the same browser for Composer.
- **Extras.** Redis, Meilisearch, S3-compatible storage (RustFS) and Mailpit.
- **Coding agents.** A small MCP server lets an agent see health, logs and mail and start
  servers, without delete or restore rights.

Downloads are checked against a recorded SHA-256 before anything is installed, and the
servers listen on `127.0.0.1` only.

## Install

**You need** 64-bit Windows 10 or 11, the
[Microsoft Visual C++ Redistributable](https://learn.microsoft.com/en-us/cpp/windows/latest-supported-vc-redist)
and WebView2 (part of Windows 11).

1. Download the zip from [Releases](../../releases).
2. Unpack it into an empty folder you can write to, such as `C:\Liberty`. Everything
   Liberty installs and creates stays in that folder.
3. Start `liberty.exe`. The programs are not code-signed yet, so Windows may show
   "Windows protected your PC": choose **More info**, then **Run anyway**.
4. On the Dashboard choose **Install** (a few hundred MB), then **Start all**.

Closing the window keeps Liberty in the tray. **Quit** there stops everything.

## Your first Laravel site

1. On **Sites**, create a project of type Laravel, pick PHP, call it `shop`, or add the folder of
   an existing project.
2. Choose **Update hosts file** on the Dashboard, so `shop.test` opens in your browser.
3. On **Sites**, choose **Trust it**, so HTTPS shows no warning. Windows asks you first.
4. On **Laravel**, press **Set up project**, or fix the health items one by one.
5. Under **Processes**, start Vite and the queue, then **Open site**.

![Laravel processes and services for a project](docs/images/laravel.png)

## Databases

The **Database** screen lists your servers and the database of each Laravel project.

![Editing rows of a project's database](docs/images/database.png)

## PHP

![PHP versions and extension switches](docs/images/php.png)

## Looks

White (default), black and three colourful glass themes, each with an optional background
photo: one of ten included, or your own.

![Theme and background photo settings](docs/images/appearance.png)

More about how each part behaves: **[the guide](docs/guide.md)**.

## What Liberty changes on your PC

Everything is in Liberty's folder except the following. The first three happen only when
you ask.

| Change | When | Undo |
|---|---|---|
| Lines between `# liberty begin` and `# liberty end` in the Windows hosts file (a copy is saved as `hosts.liberty.bak`) | **Update hosts file**; Windows asks for administrator rights | Delete those lines as administrator |
| A certificate authority in your Windows account's trusted roots | **Trust it** on Sites | **Remove trust** on Sites |
| PHP added to your user PATH | **Use default PHP in terminals** on PHP | Turn the switch off |
| Window data such as SQL history in `%LOCALAPPDATA%\dev.liberty.app` | Running Liberty | Delete the folder |

Inside your projects, Liberty writes only what you apply: `.env` changes, what a fix or
Artisan command does, and `.mcp.json` if you connect coding agents.

**Database accounts have no password by default.** The servers accept connections from this
PC only, but any program on it can read the data. Set one under **Servers**.

**To remove Liberty:** use the Undo column above, choose **Quit** in the tray, then delete
the folder. **The folder holds your databases and the projects in `www`; copy what you want
to keep first.**

## Troubleshooting

| Problem | What to do |
|---|---|
| The browser cannot find `name.test` | **Update hosts file** on the Dashboard |
| Certificate warning | **Trust it** on Sites |
| Firefox or Zen still warns | They keep their own list: import `certs\liberty-ca.crt` from Liberty's folder in their certificate settings, instead of accepting the warning |
| "port 80 is already used by …" | Another program (IIS, XAMPP, Laragon, Herd, another MySQL) has the port. Stop it, or change the port under **Servers** |
| 502 Bad Gateway | PHP is stopped: **Start all**. Details are under **Logs** |
| A terminal runs another PHP | A PHP on the Windows system PATH wins over Liberty's. Remove it there, then open a new terminal |
| Blank page while Vite runs, with strict security headers | Add `host: 'localhost'` under `server` in `vite.config.js` and allow it in your headers |

## Known limits

- Windows only. No installer and no automatic updates.
- Not yet tested: adding PHP to PATH and the tray menu.
- Laravel Rust and Laravel Go are betas, so a new release of theirs can break something
  here. Neither sends mail over SMTP yet, so Mailpit cannot catch it. Rust needs
  [rustup](https://rustup.rs) and the Microsoft C++ build tools.
- Xdebug and the Redis extension are the only extensions Liberty can download, and there is no download for PHP 8.6 yet.

## Build from source

Needs Rust, Node.js and pnpm. See [development notes](docs/development.md).

```powershell
pnpm --dir ui install
cargo build --release -p hosts-helper -p liberty-cli
ui\node_modules\.bin\tauri.cmd build
```

The three programs land in `target\release`.

## License

[GPL-3.0-or-later](LICENSE). The font, photos and icons keep their own terms; see
[NOTICE.md](NOTICE.md). Photo credits are in
[ui/public/wallpapers](ui/public/wallpapers/README.md).

Liberty is not affiliated with Laravel or with the projects whose servers it downloads.
