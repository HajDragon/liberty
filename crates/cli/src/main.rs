//! `liberty-cli`: the project's own PHP from any shell, control of the running app, and the MCP server.

mod mcp;

use liberty_core::{anyhow, bail, control, sites::SiteInfo, util::Root, Context, Result, Stack};
use serde_json::{json, Value};
use std::{
    io::{BufRead, Write},
    path::{Path, PathBuf},
    process::Command,
};

const HELP: &str = "liberty-cli: control Liberty from a terminal

  php <args>          PHP of the project you are in (else the default PHP)
  composer <args>     Composer with that PHP
  artisan <args>      php artisan in the project you are in
  status              servers and sites
  start [service]     start one server, or all
  stop [service]      stop one server, or all
  restart <service>
  health [project]    what is wrong with a Laravel project
  mcp                 MCP server for coding agents

status, start, stop, restart, health and mcp need the Liberty window to be running.";

fn root() -> Result<PathBuf> {
    if let Some(root) = std::env::var_os("LIBERTY_ROOT") {
        return Ok(root.into());
    }
    Ok(std::env::current_exe()?.parent().context("program folder")?.to_path_buf())
}

/// The site whose folder holds `dir`; the deepest one if they nest.
fn site_at(sites: Vec<SiteInfo>, dir: &Path) -> Option<SiteInfo> {
    let full = |p: &Path| p.canonicalize().map(|p| p.to_string_lossy().to_lowercase());
    let dir = PathBuf::from(full(dir).ok()?);
    sites
        .into_iter()
        .filter(|s| full(&s.dir).is_ok_and(|root| dir.starts_with(root)))
        .max_by_key(|s| s.dir.components().count())
}

/// Run PHP the way Liberty configures it, with this terminal's input and output.
fn php(stack: &Stack, tool: &str, args: &[String]) -> Result<i32> {
    let cwd = std::env::current_dir()?;
    // Some agents give artisan by its full path and start it from elsewhere.
    let script = args.first().map(Path::new).filter(|p| tool == "script" && p.is_absolute()).and_then(Path::parent);
    let site = site_at(stack.sites(), script.unwrap_or(&cwd));
    let series = match &site {
        Some(site) => site.php.clone(),
        None => stack.php_list().into_iter().find(|p| p.default).map(|p| p.series),
    }
    .context("install PHP in Liberty first")?;
    let env = stack.php_env(&series)?;
    let mut cmd = Command::new(env.exe);
    cmd.env("PATH", env.path).envs(env.vars);
    match tool {
        "artisan" => {
            let site = site.filter(|s| s.laravel).context("this folder is not inside a Laravel site of Liberty")?;
            cmd.arg(site.dir.join("artisan"));
        }
        "composer" => {
            let version = liberty_core::catalog::installed(&stack.root, "composer")
                .into_iter()
                .next()
                .context("install Composer in Liberty first")?;
            cmd.arg(stack.root.version_dir("composer", &version).join("composer.phar"));
        }
        _ => {}
    }
    Ok(cmd.args(args).status()?.code().unwrap_or(1))
}

fn print_status(overview: &Value) {
    for s in overview["services"].as_array().into_iter().flatten().filter(|s| s["installed"] == true) {
        println!(
            "{:<14} {:<9} port {:<6} {}",
            s["id"].as_str().unwrap_or_default(),
            s["state"].as_str().unwrap_or_default(),
            s["port"],
            s["version"].as_str().unwrap_or_default()
        );
    }
    for s in overview["sites"].as_array().into_iter().flatten() {
        println!("{:<20} {}", s["name"].as_str().unwrap_or_default(), mcp::url(overview, s));
    }
}

fn serve_mcp(stack: &Stack) -> Result<()> {
    let here = site_at(stack.sites(), &std::env::current_dir()?).map(|s| s.name);
    let exe = std::env::current_exe()?;
    let instructions = format!(
        "This is a local Laravel stack managed by Liberty. php and composer are not on PATH: run them as \"{0}\" php, \"{0}\" artisan and \"{0}\" composer.",
        exe.display()
    );
    let ask = |method: &str, args: Value| control::call(&stack.root, method, args);
    let mut out = std::io::stdout();
    for line in std::io::stdin().lock().lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let reply = match serde_json::from_str::<Value>(&line) {
            Ok(message) => mcp::handle(&message, &ask, here.as_deref(), &instructions),
            Err(_) => Some(json!({ "jsonrpc": "2.0", "id": null, "error": { "code": -32700, "message": "not JSON" } })),
        };
        if let Some(reply) = reply {
            writeln!(out, "{reply}")?;
            out.flush()?;
        }
    }
    Ok(())
}

fn main_inner() -> Result<i32> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some(first) = args.first().map(String::as_str) else {
        println!("{HELP}");
        return Ok(0);
    };
    let rest = &args[1..];
    let root = root()?;
    // Reads settings only: the window stays the one that owns servers and settings.
    let stack = || Stack::load(root.clone());
    let ask = |method: &str, args: Value| control::call(&Root(root.clone()), method, args);
    match first {
        "help" | "--help" | "-h" => println!("{HELP}"),
        "php" | "composer" | "artisan" => return php(&stack()?, first, rest),
        // Used in place of php.exe, as Boost does with a full path to artisan.
        path if Path::new(path).is_absolute() && Path::new(path).is_file() => return php(&stack()?, "script", &args),
        "status" => print_status(&ask("overview", json!({}))?),
        "start" | "stop" | "restart" => {
            match rest.first() {
                Some(id) => ask(first, json!({ "id": id }))?,
                None if first != "restart" => ask(&format!("{first}_all"), json!({}))?,
                None => bail!("name the service to restart"),
            };
            print_status(&ask("overview", json!({}))?);
        }
        "health" => {
            let name = match rest.first() {
                Some(name) => name.clone(),
                None => site_at(stack()?.sites(), &std::env::current_dir()?).context("name the project")?.name,
            };
            for c in ask("health", json!({ "name": name }))?.as_array().into_iter().flatten() {
                println!(
                    "{} {:<22} {}",
                    if c["ok"] == true { "ok " } else { " ! " },
                    c["title"].as_str().unwrap_or_default(),
                    c["detail"].as_str().unwrap_or_default()
                );
            }
        }
        "mcp" => serve_mcp(&stack()?)?,
        _ => return Err(anyhow!("unknown command {first}; try liberty-cli help")),
    }
    Ok(0)
}

fn main() {
    match main_inner() {
        Ok(code) => std::process::exit(code),
        Err(e) => {
            eprintln!("{e:#}");
            std::process::exit(1);
        }
    }
}
