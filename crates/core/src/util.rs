//! Folder layout, process helpers, ports and Windows secrets.

use anyhow::{bail, Context, Result};
use base64::{engine::general_purpose::STANDARD, Engine};
use std::{
    fs,
    net::{Ipv6Addr, SocketAddr, TcpListener, TcpStream},
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
    time::Duration,
};

pub const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// The portable folder everything lives in.
#[derive(Clone, Debug)]
pub struct Root(pub PathBuf);

impl Root {
    pub fn bin(&self) -> PathBuf {
        self.0.join("bin")
    }
    pub fn version_dir(&self, service: &str, version: &str) -> PathBuf {
        self.bin().join(service).join(version)
    }
    pub fn data(&self) -> PathBuf {
        self.0.join("data")
    }
    pub fn config(&self) -> PathBuf {
        self.0.join("config")
    }
    pub fn generated(&self) -> PathBuf {
        self.config().join("generated")
    }
    pub fn custom(&self) -> PathBuf {
        self.config().join("custom")
    }
    pub fn logs(&self) -> PathBuf {
        self.0.join("logs")
    }
    pub fn run(&self) -> PathBuf {
        self.0.join("run")
    }
    pub fn certs(&self) -> PathBuf {
        self.0.join("certs")
    }
    pub fn backups(&self) -> PathBuf {
        self.0.join("backups")
    }
    pub fn downloads(&self) -> PathBuf {
        self.0.join("downloads")
    }
    pub fn www(&self) -> PathBuf {
        self.0.join("www")
    }
    pub fn create_all(&self) -> Result<()> {
        for dir in [
            self.bin(),
            self.data(),
            self.generated(),
            self.custom(),
            self.logs(),
            self.run(),
            self.certs(),
            self.backups(),
            self.downloads(),
            self.www(),
        ] {
            fs::create_dir_all(&dir).with_context(|| format!("create {}", dir.display()))?;
        }
        Ok(())
    }
}

/// Paths inside server config files use forward slashes.
pub fn slashes(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

/// Write through a temporary file so a crash never leaves half a file.
pub fn write_atomic(path: &Path, content: impl AsRef<[u8]>) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    // liberty-cli runs many times at once: leave an unchanged file alone, and never share a temporary one.
    let content = content.as_ref();
    let same = || fs::read(path).is_ok_and(|old| old == content);
    if same() {
        return Ok(());
    }
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(format!(".{}-{:?}.tmp", std::process::id(), std::thread::current().id()));
    fs::write(&tmp, content)?;
    if let Err(e) = fs::rename(&tmp, path) {
        let _ = fs::remove_file(&tmp);
        if !same() {
            return Err(e).with_context(|| format!("write {}", path.display()));
        }
    }
    Ok(())
}

/// A command that never flashes a console window.
pub fn command(program: impl AsRef<std::ffi::OsStr>) -> Command {
    let mut c = Command::new(program);
    c.creation_flags(CREATE_NO_WINDOW).stdin(Stdio::null());
    c
}

pub fn text(output: &Output) -> String {
    let mut s = String::from_utf8_lossy(&output.stdout).into_owned();
    s.push_str(&String::from_utf8_lossy(&output.stderr));
    s
}

/// Run to completion; a non-zero exit is an error carrying the output.
pub fn run(cmd: &mut Command) -> Result<String> {
    let out = cmd.output().with_context(|| format!("could not run {:?}", cmd.get_program()))?;
    let output = text(&out);
    if !out.status.success() {
        bail!("{}", tail(&output, 30));
    }
    Ok(output)
}

pub fn tail(s: &str, lines: usize) -> String {
    let all: Vec<&str> = s.lines().collect();
    all[all.len().saturating_sub(lines)..].join("\n")
}

/// Last part of a log file without loading a huge file whole.
pub fn tail_file(path: &Path, max_bytes: u64) -> String {
    use std::io::{Read, Seek, SeekFrom};
    let Ok(mut f) = fs::File::open(path) else {
        return String::new();
    };
    let len = f.metadata().map(|m| m.len()).unwrap_or(0);
    let _ = f.seek(SeekFrom::Start(len.saturating_sub(max_bytes)));
    let mut buf = Vec::new();
    let _ = f.read_to_end(&mut buf);
    String::from_utf8_lossy(&buf).into_owned()
}

pub fn port_open(port: u16) -> bool {
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    TcpStream::connect_timeout(&addr, Duration::from_millis(200)).is_ok()
}

/// `port_open`, or the same on ::1, where Node's dev servers often listen.
pub fn loopback_open(port: u16) -> bool {
    let addr = SocketAddr::from((Ipv6Addr::LOCALHOST, port));
    port_open(port) || TcpStream::connect_timeout(&addr, Duration::from_millis(200)).is_ok()
}

pub fn port_free(port: u16) -> bool {
    !port_open(port) && TcpListener::bind(("127.0.0.1", port)).is_ok()
}

/// "name.exe (PID 12)" for whoever listens on the port.
pub fn port_owner(port: u16) -> String {
    let Ok(net) = run(command("netstat").args(["-ano", "-p", "tcp"])) else {
        return "another program".into();
    };
    let suffix = format!(":{port}");
    let pid = net.lines().find_map(|l| {
        let f: Vec<&str> = l.split_whitespace().collect();
        (f.len() == 5 && f[1].ends_with(&suffix) && f[3] == "LISTENING").then(|| f[4].to_string())
    });
    let Some(pid) = pid else {
        return "Windows or another program".into();
    };
    let name = run(command("tasklist").args(["/FI", &format!("PID eq {pid}"), "/FO", "CSV", "/NH"]))
        .ok()
        .and_then(|s| s.split('"').nth(1).map(str::to_string))
        .unwrap_or_else(|| "a program".into());
    format!("{name} (PID {pid})")
}

/// Full path of a running process, if it is alive.
pub fn process_path(pid: u32) -> Option<PathBuf> {
    use windows_sys::Win32::{Foundation::CloseHandle, System::Threading::*};
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return None;
        }
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(h, 0, buf.as_mut_ptr(), &mut len);
        let mut code = 0u32;
        let alive = GetExitCodeProcess(h, &mut code) != 0 && code == 259; // STILL_ACTIVE
        CloseHandle(h);
        (ok != 0 && alive).then(|| PathBuf::from(String::from_utf16_lossy(&buf[..len as usize])))
    }
}

pub fn kill_pid(pid: u32) {
    let _ = run(command("taskkill").args(["/F", "/T", "/PID", &pid.to_string()]));
}

fn dpapi(data: &[u8], encrypt: bool) -> Result<Vec<u8>> {
    use windows_sys::Win32::{Foundation::LocalFree, Security::Cryptography::*};
    let input = CRYPT_INTEGER_BLOB { cbData: data.len() as u32, pbData: data.as_ptr() as *mut u8 };
    let mut out = CRYPT_INTEGER_BLOB { cbData: 0, pbData: std::ptr::null_mut() };
    unsafe {
        let ok = if encrypt {
            CryptProtectData(
                &input,
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out,
            )
        } else {
            CryptUnprotectData(
                &input,
                std::ptr::null_mut(),
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out,
            )
        };
        if ok == 0 {
            bail!("Windows could not decrypt this secret (it belongs to another account or PC)");
        }
        let result = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
        LocalFree(out.pbData as _);
        Ok(result)
    }
}

/// Encrypt for the current Windows account.
pub fn protect(secret: &str) -> Result<String> {
    if secret.is_empty() {
        return Ok(String::new());
    }
    Ok(STANDARD.encode(dpapi(secret.as_bytes(), true)?))
}

pub fn unprotect(stored: &str) -> Result<String> {
    if stored.is_empty() {
        return Ok(String::new());
    }
    Ok(String::from_utf8(dpapi(&STANDARD.decode(stored)?, false)?)?)
}

/// Seconds since 1970, used to name backups.
pub fn stamp() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// PHP and the database servers need Microsoft's Visual C++ runtime.
pub fn vc_runtime() -> bool {
    let system = PathBuf::from(std::env::var_os("WINDIR").unwrap_or_else(|| "C:\\Windows".into())).join("System32");
    ["vcruntime140.dll", "vcruntime140_1.dll"].iter().all(|dll| system.join(dll).is_file())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secrets_round_trip() {
        let stored = protect("p@ss word").unwrap();
        assert_ne!(stored, "p@ss word");
        assert_eq!(unprotect(&stored).unwrap(), "p@ss word");
        assert!(unprotect("bm90IGEgYmxvYg==").is_err());
    }
}
