<p align="center"><img src="ui/public/icon.svg" alt="" width="88"></p>

<h1 align="center">Liberty</h1>

<p align="center"><a href="README.md">English</a> · <a href="README.nl.md">Nederlands</a> · <a href="README.fa.md">فارسی</a> · 简体中文 · <a href="README.ru.md">Русский</a></p>

<p align="center">面向 Windows 的本地 Web 开发环境：Nginx、PHP 和 MySQL，支持 <code>.test</code> 站点、<br>HTTPS、数据库编辑器和 Laravel 工具，全部放在一个便携文件夹中。</p>

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/images/dashboard-dark.png">
    <img src="docs/images/dashboard-light.png" alt="Liberty 仪表盘：Nginx、PHP 和 MySQL 正在运行，并有两个 .test 站点" width="900">
  </picture>
</p>

> **早期版本（0.2.0）。** 可用于日常的 Laravel 和 PHP 开发，但在用它存放不能丢失的数据之前，
> 请先阅读[已知限制](#known-limits)。应用界面为英文，因此下文中的按钮名称保留英文。

## 功能

- **站点。** `www` 中的每个文件夹都会成为带独立证书的 `名称.test` 站点，也可以添加其他位置的
  文件夹。新建 PHP、静态、Laravel、Symfony 或 WordPress 项目只需填写一个表单。
- **PHP。** 8.0 到 8.6 多版本并存，可按站点选择，并提供扩展开关和设置。
- **数据库。** 默认使用 MySQL，也可选择 MariaDB 或 PostgreSQL。浏览和编辑数据行、编写 SQL、
  查看关系图、导入导出 CSV、备份与恢复。Laravel 项目的 SQLite 文件也能打开。
- **Laravel。** 带一键修复按钮的健康检查、写入前先展示的 `.env` 改动、Vite、队列、调度器和
  Reverb、日志、本地邮件捕获、带快照的迁移、Artisan 和失败任务。
- **Laravel Rust 和 Laravel Go（测试版）。** 在同一界面创建、运行和管理，并提供 Cargo、Go 模块
  （以及 Composer）的软件包浏览器。两者仍是测试版，暂不支持通过 SMTP 发信，因此 Mailpit 无法
  捕获它们的邮件。Rust 需要 rustup 和 Microsoft C++ 生成工具。
- **附加服务。** Redis、Meilisearch、兼容 S3 的对象存储（RustFS）和 Mailpit。
- **编程代理。** 一个小型 MCP 服务器让代理查看状态、日志和邮件并启动服务器，但没有删除或恢复
  权限。

所有下载在安装前都会用记录的 SHA-256 校验，服务器只监听 `127.0.0.1`。

## 安装

**系统要求：** 64 位 Windows 10 或 11、
[Microsoft Visual C++ Redistributable](https://learn.microsoft.com/zh-cn/cpp/windows/latest-supported-vc-redist)
以及 WebView2（Windows 11 自带）。

1. 从 [Releases](../../releases) 下载 zip 文件。
2. 解压到一个可写入的空文件夹，例如 `C:\Liberty`。Liberty 安装和创建的内容都保存在这个文件夹里。
3. 启动 `liberty.exe`。程序尚未进行代码签名，Windows 可能显示“Windows 已保护你的电脑”：
   点击**更多信息**，然后点击**仍要运行**。
4. 在 Dashboard 上点击 **Install**（需下载数百 MB），然后点击 **Start all**。

关闭窗口后 Liberty 仍在系统托盘中运行。在托盘中选择 **Quit** 会停止所有服务。

## 第一个 Laravel 站点

1. 在 **Sites** 中新建一个名为 `shop` 的 Laravel 项目，或添加现有项目的文件夹。
2. 在 Dashboard 上点击 **Update hosts file**，使浏览器能打开 `shop.test`。
3. 在 **Sites** 中点击 **Trust it**，这样 HTTPS 就不会出现警告。Windows 会先征求你的同意。
4. 在 **Laravel** 中点击 **Set up project**，或逐项修复健康检查中的问题。
5. 在 **Processes** 下启动 Vite 和队列，然后点击 **Open site**。

![某个项目的 Laravel 进程和服务](docs/images/laravel.png)

## 数据库

**Database** 页面列出你的数据库服务器以及每个 Laravel 项目的数据库。

![编辑项目数据库中的数据行](docs/images/database.png)

## PHP

![PHP 版本和扩展开关](docs/images/php.png)

## 外观

白色（默认）、黑色和三种彩色玻璃主题，均可设置背景照片：内置的十张之一，或你自己的照片。

![主题和背景照片设置](docs/images/appearance.png)

各部分的详细说明见**[使用指南](docs/guide.md)**（英文）。

## Liberty 会改动电脑上的什么

除下列内容外，一切都在 Liberty 的文件夹内。前三项只在你主动操作时发生。

| 改动 | 何时发生 | 如何撤销 |
|---|---|---|
| 在 Windows hosts 文件中写入 `# liberty begin` 与 `# liberty end` 之间的内容（原文件备份为 `hosts.liberty.bak`） | **Update hosts file**；Windows 会请求管理员权限 | 以管理员身份删除这些行 |
| 在你 Windows 账户的受信任根证书中添加一个证书颁发机构 | Sites 中的 **Trust it** | Sites 中的 **Remove trust** |
| 将 PHP 加入用户 PATH | PHP 页面的 **Use default PHP in terminals** | 关闭该开关 |
| 窗口数据（如 SQL 历史），位于 `%LOCALAPPDATA%\dev.liberty.app` | 运行 Liberty 时 | 删除该文件夹 |

在你的项目中，Liberty 只写入你确认应用的内容：`.env` 改动、修复按钮或 Artisan 命令所做的操作，
以及连接编程代理时的 `.mcp.json`。

**数据库账户默认没有密码。** 服务器只接受本机连接，但本机上的任何程序都能读取数据。请在
**Servers** 中设置密码。

**卸载 Liberty：** 按上表的“如何撤销”操作，在托盘中选择 **Quit**，然后删除文件夹。
**该文件夹中有你的数据库和 `www` 里的项目，删除前请先复制需要保留的内容。**

## 常见问题

| 问题 | 解决方法 |
|---|---|
| 浏览器找不到 `名称.test` | 在 Dashboard 上点击 **Update hosts file** |
| 证书警告 | 在 Sites 中点击 **Trust it** |
| Firefox 或 Zen 仍然警告 | 它们使用自己的证书列表：请在其证书设置中导入 Liberty 文件夹里的 `certs\liberty-ca.crt`，不要直接忽略警告 |
| “port 80 is already used by …” | 端口被其他程序占用（IIS、XAMPP、Laragon、Herd 或另一个 MySQL）。停止该程序，或在 **Servers** 中修改端口 |
| 502 Bad Gateway | PHP 未运行：点击 **Start all**。详情见 **Logs** |
| 终端运行的是另一个 PHP | Windows 系统 PATH 中的 PHP 优先于 Liberty 的 PHP。请将其从系统 PATH 中移除，然后打开新终端 |
| 使用严格安全响应头时，Vite 运行中页面空白 | 在 `vite.config.js` 的 `server` 下添加 `host: 'localhost'`，并在响应头中放行 |

<a name="known-limits"></a>

## 已知限制

- 仅支持 Windows。没有安装程序，也没有自动更新。
- 尚未测试：将 PHP 加入 PATH、托盘菜单。
- Liberty 只能下载 Xdebug 和 Redis 这两个扩展，PHP 8.6 暂时还没有可下载的版本。

## 从源码构建

需要 Rust、Node.js 和 pnpm。参见[开发说明](docs/development.md)（英文）。

```powershell
pnpm --dir ui install
cargo build --release -p hosts-helper -p liberty-cli
ui\node_modules\.bin\tauri.cmd build
```

三个程序生成在 `target\release` 中。

## 许可证

[GPL-3.0-or-later](LICENSE)。字体、照片和图标沿用各自的条款，见 [NOTICE.md](NOTICE.md)。
照片作者信息见 [ui/public/wallpapers](ui/public/wallpapers/README.md)。

Liberty 与 Laravel 以及它所下载的各服务器项目均无隶属关系。
