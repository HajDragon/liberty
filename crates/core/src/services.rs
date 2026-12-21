//! Starting, watching and stopping server processes.

use crate::util::{
    command, kill_pid, loopback_open, port_free, port_owner, process_path, tail, tail_file, write_atomic, Root,
};
use anyhow::{bail, Context, Result};
use serde::Serialize;
use std::{
    collections::HashMap,
    fs,
    os::windows::io::AsRawHandle,
    path::PathBuf,
    process::{Child, Command, Stdio},
    sync::Mutex,
    thread::sleep,
    time::{Duration, Instant},
};
use windows_sys::Win32::{Foundation::HANDLE, System::JobObjects::*};

#[derive(Serialize, Clone, Copy, PartialEq, Debug)]
#[serde(rename_all = "lowercase")]
pub enum State {
    Stopped,
    Starting,
    Running,
    Stopping,
    Failed,
}

#[derive(Clone, Debug)]
pub struct Cmd {
    pub program: PathBuf,
    pub args: Vec<String>,
    pub env: Vec<(String, String)>,
}

impl Cmd {
    pub fn new(program: PathBuf, args: &[&str]) -> Cmd {
        Cmd { program, args: args.iter().map(|s| s.to_string()).collect(), env: Vec::new() }
    }
    pub fn build(&self, cwd: &PathBuf) -> Command {
        let mut c = command(&self.program);
        c.args(&self.args).current_dir(cwd);
        c.envs(self.env.iter().map(|(k, v)| (k, v)));
        c
    }
}

#[derive(Clone, Debug)]
pub struct Launch {
    /// One process per entry, each expected to listen on its port (0: none).
    pub processes: Vec<(u16, Cmd)>,
    pub cwd: PathBuf,
    pub log: PathBuf,
    /// Web processes die with the app; databases keep running.
    pub kill_with_app: bool,
    /// The start command exits and leaves the server behind (pg_ctl).
    pub detached: bool,
    /// Where a detached server records its PID.
    pub pid_file: Option<PathBuf>,
    pub stop: Option<Cmd>,
    /// Never force-kill without being told to: data could be damaged.
    pub careful: bool,
    /// File the process leaves behind if it is killed.
    pub cleanup: Option<PathBuf>,
}

struct Job(HANDLE);
unsafe impl Send for Job {}
impl Drop for Job {
    fn drop(&mut self) {
        unsafe {
            windows_sys::Win32::Foundation::CloseHandle(self.0);
        }
    }
}

fn kill_on_close_job() -> Option<Job> {
    unsafe {
        let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
        if job.is_null() {
            return None;
        }
        let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        SetInformationJobObject(
            job,
            JobObjectExtendedLimitInformation,
            &info as *const _ as *const _,
            std::mem::size_of_val(&info) as u32,
        );
        Some(Job(job))
    }
}

struct Proc {
    state: State,
    message: String,
    launch: Option<Launch>,
    children: Vec<(usize, Child)>,
    /// PID of a server we did not spawn as a child (detached or adopted).
    pid: Option<u32>,
    job: Option<Job>,
    crashes: Vec<Instant>,
}

impl Proc {
    fn new(state: State) -> Proc {
        Proc {
            state,
            message: String::new(),
            launch: None,
            children: Vec::new(),
            pid: None,
            job: None,
            crashes: Vec::new(),
        }
    }
}

pub struct Supervisor {
    root: Root,
    procs: Mutex<HashMap<String, Proc>>,
}

fn spawn(launch: &Launch, index: usize, job: Option<&Job>) -> Result<Child> {
    let cmd = &launch.processes[index].1;
    let log = fs::OpenOptions::new().create(true).append(true).open(&launch.log)?;
    let mut c = cmd.build(&launch.cwd);
    c.stdout(Stdio::from(log.try_clone()?)).stderr(Stdio::from(log));
    let child = c.spawn().with_context(|| format!("could not start {}", cmd.program.display()))?;
    if let Some(job) = job {
        unsafe {
            AssignProcessToJobObject(job.0, child.as_raw_handle() as HANDLE);
        }
    }
    Ok(child)
}

fn read_pid(launch: &Launch) -> Option<u32> {
    let file = launch.pid_file.as_ref()?;
    fs::read_to_string(file).ok()?.lines().next()?.trim().parse().ok()
}

/// A PID only counts if it still belongs to the program we expect.
fn pid_matches(pid: u32, exe_name: &str) -> bool {
    process_path(pid).is_some_and(|p| p.file_name().is_some_and(|n| n.to_string_lossy().eq_ignore_ascii_case(exe_name)))
}

impl Supervisor {
    pub fn new(root: Root) -> Supervisor {
        Supervisor { root, procs: Mutex::new(HashMap::new()) }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, Proc>> {
        self.procs.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn record_file(&self, id: &str) -> PathBuf {
        self.root.run().join(format!("{}.liberty", id.replace(':', "-")))
    }

    pub fn ids(&self) -> Vec<String> {
        self.lock().keys().cloned().collect()
    }

    /// Everything that stopped on its own or did not start, with why.
    pub fn failed(&self) -> Vec<(String, String)> {
        let procs = self.lock();
        let failed = procs.iter().filter(|(_, p)| p.state == State::Failed);
        failed.map(|(id, p)| (id.clone(), p.message.clone())).collect()
    }

    pub fn state(&self, id: &str) -> (State, String, Option<u32>) {
        match self.lock().get(id) {
            Some(p) => (p.state, p.message.clone(), p.pid.or_else(|| p.children.first().map(|c| c.1.id()))),
            None => (State::Stopped, String::new(), None),
        }
    }

    /// Take over a database left running by an earlier session.
    pub fn adopt(&self, id: &str, launch: &Launch) {
        if launch.kill_with_app || self.lock().contains_key(id) {
            return;
        }
        let record = fs::read_to_string(self.record_file(id)).unwrap_or_default();
        let (saved_pid, exe) = record.split_once(' ').unwrap_or(("", ""));
        let pid = read_pid(launch).or_else(|| saved_pid.parse().ok());
        let Some(pid) = pid else { return };
        if !exe.is_empty() && pid_matches(pid, exe) {
            let mut proc = Proc::new(State::Running);
            proc.pid = Some(pid);
            proc.launch = Some(launch.clone());
            self.lock().insert(id.to_string(), proc);
        }
    }

    /// Replace one variable of the stored stop command, or drop it when empty.
    pub fn set_stop_env(&self, id: &str, key: &str, value: &str) {
        let mut procs = self.lock();
        let Some(stop) = procs.get_mut(id).and_then(|p| p.launch.as_mut()?.stop.as_mut()) else { return };
        stop.env.retain(|(k, _)| k != key);
        if !value.is_empty() {
            stop.env.push((key.to_string(), value.to_string()));
        }
    }

    fn fail(&self, id: &str, message: String) {
        let mut proc = Proc::new(State::Failed);
        proc.message = message;
        self.lock().insert(id.to_string(), proc);
    }

    pub fn set_failed(&self, id: &str, message: &str) {
        self.fail(id, message.to_string());
    }

    pub fn start(&self, id: &str, launch: Launch) -> Result<()> {
        {
            let mut procs = self.lock();
            match procs.get(id).map(|p| p.state) {
                Some(State::Running) => return Ok(()),
                Some(State::Starting | State::Stopping) => bail!("{id} is busy; try again in a moment"),
                _ => procs.insert(id.to_string(), Proc::new(State::Starting)),
            };
        }
        match self.launch_now(&launch) {
            Ok(mut proc) => {
                let pid = proc.pid.or_else(|| proc.children.first().map(|c| c.1.id()));
                if let Some(pid) = pid {
                    let exe = process_path(pid)
                        .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
                        .unwrap_or_default();
                    write_atomic(&self.record_file(id), format!("{pid} {exe}"))?;
                }
                proc.launch = Some(launch);
                self.lock().insert(id.to_string(), proc);
                Ok(())
            }
            Err(e) => {
                self.fail(id, format!("{e:#}"));
                Err(e)
            }
        }
    }

    fn launch_now(&self, launch: &Launch) -> Result<Proc> {
        for (port, _) in &launch.processes {
            if *port != 0 && !port_free(*port) {
                bail!("port {port} is already used by {}", port_owner(*port));
            }
        }
        // Keep the log from growing forever.
        if fs::metadata(&launch.log).is_ok_and(|m| m.len() > 5 << 20) {
            let _ = fs::rename(&launch.log, launch.log.with_extension("log.old"));
        }
        let started_at = fs::metadata(&launch.log).map(|m| m.len()).unwrap_or(0);
        let recent = || {
            let text = tail_file(&launch.log, 8000);
            let _ = started_at;
            tail(&text, 15)
        };
        remove_leftover(launch);
        let mut proc = Proc::new(State::Running);
        if launch.kill_with_app {
            proc.job = kill_on_close_job();
        }
        if launch.detached {
            // Null stdio: the server inherits handles and would keep a pipe open forever.
            let mut c = launch.processes[0].1.build(&launch.cwd);
            let status = c.stdout(Stdio::null()).stderr(Stdio::null()).status()?;
            if !status.success() {
                bail!("the server did not start.\n{}", recent());
            }
        } else {
            for i in 0..launch.processes.len() {
                proc.children.push((i, spawn(launch, i, proc.job.as_ref())?));
            }
        }
        let started = Instant::now();
        let deadline = started + Duration::from_secs(90);
        loop {
            let exited = proc.children.iter_mut().any(|(_, c)| !matches!(c.try_wait(), Ok(None)));
            if exited {
                kill_all(&mut proc);
                remove_leftover(launch);
                bail!("the server stopped while starting.\n{}", recent());
            }
            // Without a port, surviving the first moment counts as started.
            let ready = |port: u16| {
                if port == 0 {
                    started.elapsed() > Duration::from_millis(1500)
                } else {
                    loopback_open(port)
                }
            };
            if launch.processes.iter().all(|(port, _)| ready(*port)) {
                break;
            }
            if Instant::now() > deadline {
                kill_all(&mut proc);
                bail!("the server did not answer in time.\n{}", recent());
            }
            sleep(Duration::from_millis(150));
        }
        if launch.detached {
            proc.pid = read_pid(launch);
        }
        Ok(proc)
    }

    pub fn stop(&self, id: &str, force: bool) -> Result<()> {
        let mut proc = {
            let mut procs = self.lock();
            match procs.get(id).map(|p| p.state) {
                Some(State::Running) => {}
                Some(State::Starting | State::Stopping) => bail!("{id} is busy; try again in a moment"),
                _ => {
                    procs.remove(id);
                    return Ok(());
                }
            }
            let proc = procs.remove(id).expect("checked above");
            procs.insert(id.to_string(), Proc::new(State::Stopping));
            proc
        };
        match stop_now(&mut proc, force) {
            Ok(()) => {
                self.lock().remove(id);
                let _ = fs::remove_file(self.record_file(id));
                Ok(())
            }
            Err(e) => {
                proc.message = format!("{e:#}");
                self.lock().insert(id.to_string(), proc);
                Err(e)
            }
        }
    }

    /// Restart crashed processes; give up after three crashes in a minute.
    pub fn tick(&self) {
        let mut procs = self.lock();
        for proc in procs.values_mut() {
            if proc.state != State::Running {
                continue;
            }
            let Some(launch) = proc.launch.clone() else { continue };
            if let Some(pid) = proc.pid {
                if process_path(pid).is_none() {
                    proc.state = State::Stopped;
                    proc.message = "stopped outside Liberty".into();
                    proc.pid = None;
                }
                continue;
            }
            for slot in 0..proc.children.len() {
                let status = match proc.children[slot].1.try_wait() {
                    Ok(Some(status)) => status,
                    _ => continue,
                };
                // PHP workers exit cleanly after serving their quota of requests.
                // A portless program has no reason to exit, so any exit counts.
                if !status.success() || launch.processes[proc.children[slot].0].0 == 0 {
                    proc.crashes.retain(|t| t.elapsed() < Duration::from_secs(60));
                    proc.crashes.push(Instant::now());
                }
                if proc.crashes.len() > 3 {
                    proc.state = State::Failed;
                    proc.message = format!("kept crashing.\n{}", tail(&tail_file(&launch.log, 8000), 15));
                    break;
                }
                let index = proc.children[slot].0;
                remove_leftover(&launch);
                match spawn(&launch, index, proc.job.as_ref()) {
                    Ok(child) => proc.children[slot].1 = child,
                    Err(e) => {
                        proc.state = State::Failed;
                        proc.message = format!("{e:#}");
                        break;
                    }
                }
            }
            if proc.state == State::Failed {
                kill_all(proc);
            }
        }
    }
}

fn kill_all(proc: &mut Proc) {
    for (_, child) in &mut proc.children {
        let _ = child.kill();
        let _ = child.wait();
    }
    // Closing the job takes down grandchildren such as Nginx workers.
    proc.job = None;
    proc.children.clear();
    if let Some(launch) = &proc.launch {
        remove_leftover(launch);
    }
}

fn remove_leftover(launch: &Launch) {
    if let Some(file) = &launch.cleanup {
        let _ = fs::remove_file(file);
    }
}

fn alive(proc: &mut Proc) -> bool {
    if let Some(pid) = proc.pid {
        return process_path(pid).is_some();
    }
    proc.children.iter_mut().any(|(_, c)| matches!(c.try_wait(), Ok(None)))
}

fn stop_now(proc: &mut Proc, force: bool) -> Result<()> {
    let Some(launch) = proc.launch.clone() else {
        kill_all(proc);
        return Ok(());
    };
    let mut problem = String::new();
    if let Some(stop) = &launch.stop {
        match stop.build(&launch.cwd).stdout(Stdio::null()).stderr(Stdio::piped()).output() {
            Ok(out) if !out.status.success() => problem = String::from_utf8_lossy(&out.stderr).into_owned(),
            Err(e) => problem = e.to_string(),
            _ => {}
        }
        let wait = Duration::from_secs(if launch.careful { 60 } else { 8 });
        let deadline = Instant::now() + if problem.is_empty() { wait } else { Duration::from_secs(1) };
        while alive(proc) && Instant::now() < deadline {
            sleep(Duration::from_millis(100));
        }
    }
    if alive(proc) && launch.careful && !force {
        bail!("it is still running and was not force-stopped to protect your data. {}", tail(&problem, 5));
    }
    if let Some(pid) = proc.pid {
        if process_path(pid).is_some() {
            kill_pid(pid);
        }
    }
    kill_all(proc);
    Ok(())
}
