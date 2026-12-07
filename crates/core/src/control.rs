//! The running app takes requests from the command line and the MCP server on this PC.
//! One JSON line in, one out. The address and a random token are readable by this Windows account only.

use crate::util::{protect, unprotect, write_atomic, Root};
use anyhow::{anyhow, bail, Context, Result};
use serde_json::{json, Value};
use std::{
    fs,
    io::{BufRead, BufReader, Read, Write},
    net::{TcpListener, TcpStream},
    path::PathBuf,
    sync::Arc,
    time::Duration,
};

/// Everything reachable from outside the window. Nothing here deletes, restores, takes a file
/// path or free SQL, or touches the hosts file, certificates or PATH: callers include agents
/// that read mail and logs written by strangers. Logs are picked by name from Liberty's own list.
pub const ALLOWED: [&str; 18] = [
    "log_files",
    "read_log",
    "laravel_log",
    "overview",
    "health",
    "app_processes",
    "app_log",
    "app_start",
    "app_stop",
    "start",
    "stop",
    "restart",
    "start_all",
    "stop_all",
    "mail_list",
    "mail_message",
    "queue",
    "snapshot",
];

fn file(root: &Root) -> PathBuf {
    root.run().join("api.dpapi")
}

fn token() -> Result<String> {
    use windows_sys::Win32::Security::Cryptography::{BCryptGenRandom, BCRYPT_USE_SYSTEM_PREFERRED_RNG};
    let mut bytes = [0u8; 32];
    // SAFETY: the buffer and its length belong together.
    let status = unsafe {
        BCryptGenRandom(std::ptr::null_mut(), bytes.as_mut_ptr(), bytes.len() as u32, BCRYPT_USE_SYSTEM_PREFERRED_RNG)
    };
    if status != 0 {
        bail!("Windows gave no random numbers");
    }
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

pub type Handler = dyn Fn(&str, &Value) -> Result<Value> + Send + Sync;

fn answer(stream: TcpStream, token: &str, handler: &Handler) -> Result<()> {
    stream.set_read_timeout(Some(Duration::from_secs(10)))?;
    let mut line = String::new();
    BufReader::new((&stream).take(1 << 20)).read_line(&mut line)?;
    let result = (|| {
        let request: Value = serde_json::from_str(&line).context("not a request")?;
        if request["token"].as_str() != Some(token) {
            bail!("wrong token");
        }
        let method = request["method"].as_str().unwrap_or_default();
        if !ALLOWED.contains(&method) {
            bail!("{method} cannot be used from outside the app");
        }
        handler(method, &request["args"])
    })();
    let reply = match result {
        Ok(value) => json!({ "ok": value }),
        Err(e) => json!({ "error": format!("{e:#}") }),
    };
    writeln!(&stream, "{reply}")?;
    Ok(())
}

/// Listen in the background for as long as the program runs.
pub fn serve(root: &Root, handler: Arc<Handler>) -> Result<()> {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let token = token()?;
    let address = json!({ "port": listener.local_addr()?.port(), "token": token });
    write_atomic(&file(root), protect(&address.to_string())?)?;
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let (token, handler) = (token.clone(), handler.clone());
            std::thread::spawn(move || answer(stream, &token, handler.as_ref()));
        }
    });
    Ok(())
}

pub fn close(root: &Root) {
    let _ = fs::remove_file(file(root));
}

/// Ask the running app. Long actions are waited for.
pub fn call(root: &Root, method: &str, args: Value) -> Result<Value> {
    let closed = || anyhow!("Liberty is not running. Open it first.");
    let stored = fs::read_to_string(file(root)).map_err(|_| closed())?;
    let address: Value = serde_json::from_str(&unprotect(stored.trim())?)?;
    let port = address["port"].as_u64().context("damaged address file")? as u16;
    let mut stream =
        TcpStream::connect_timeout(&([127, 0, 0, 1], port).into(), Duration::from_secs(2)).map_err(|_| closed())?;
    writeln!(stream, "{}", json!({ "token": address["token"], "method": method, "args": args }))?;
    stream.set_read_timeout(Some(Duration::from_secs(600)))?;
    let mut reply = String::new();
    BufReader::new(stream).read_line(&mut reply)?;
    let mut reply: Value = serde_json::from_str(&reply).map_err(|_| closed())?;
    match reply["error"].as_str() {
        Some(error) => bail!("{error}"),
        None => Ok(reply["ok"].take()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_listed_methods_with_the_right_token_get_through() {
        let root = Root(std::env::temp_dir().join(format!("liberty-control-{}", std::process::id())));
        fs::create_dir_all(root.run()).unwrap();
        assert!(call(&root, "overview", json!({})).unwrap_err().to_string().contains("not running"));
        serve(&root, Arc::new(|method: &str, args: &Value| Ok(json!([method, args["x"]])))).unwrap();
        assert_eq!(call(&root, "overview", json!({ "x": 1 })).unwrap(), json!(["overview", 1]));
        for method in ["sync_hosts", "trust_ca", "query", "snapshot_restore", "mail_delete", "laravel_log_clear"] {
            assert!(call(&root, method, json!({})).unwrap_err().to_string().contains("outside the app"), "{method}");
        }
        let address: Value =
            serde_json::from_str(&unprotect(&fs::read_to_string(file(&root)).unwrap()).unwrap()).unwrap();
        let mut stream = TcpStream::connect(("127.0.0.1", address["port"].as_u64().unwrap() as u16)).unwrap();
        writeln!(stream, "{}", json!({ "token": "guess", "method": "overview" })).unwrap();
        let mut reply = String::new();
        BufReader::new(stream).read_line(&mut reply).unwrap();
        assert!(reply.contains("wrong token"), "{reply}");
        close(&root);
        assert!(call(&root, "overview", json!({})).is_err());
        let _ = fs::remove_dir_all(&root.0);
    }
}
