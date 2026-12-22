//! Starting, detecting and stopping the SPT server and launcher.
//!
//! Linux: prefers server.sh / launcher.sh, shows the server in a terminal window, remembers its PID
//! so it can be stopped. Windows: SPT.Server.exe in its own console window.

#[cfg(windows)]
use crate::archive::no_window;
use crate::archive::which;
use crate::config::AppConfig;
use crate::spt::SptInstall;
use crate::util::*;
#[cfg(target_os = "linux")]
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::Duration;
#[cfg(unix)]
use std::time::Instant;

const SERVER_SCRIPTS: [&str; 5] = ["server.sh", "start-server.sh", "start_server.sh", "spt-server.sh", "run-server.sh"];
const LAUNCHER_SCRIPTS: [&str; 7] = ["launcher.sh", "start-launcher.sh", "start_launcher.sh", "spt-launcher.sh",
    "run-launcher.sh", "game.sh", "start.sh"];
#[cfg(target_os = "linux")]
const SERVER_PROGRAMS: [&str; 5] = ["spt.server", "spt.server.exe", "spt.server.linux", "spt.server.dll", "aki.server.exe"];
pub const WRAPPER_MARKER: &str = "CAVANMM_SPT_SERVER_WRAPPER";
pub const DEFAULT_PORT: u16 = 6969;

/// terminal -> argv prefix; `bash -c SCRIPT` is appended.
pub const TERMINALS: [(&str, &[&str]); 13] = [
    ("konsole", &["konsole", "-p", "tabtitle=SPT Server", "-e"]),
    ("gnome-terminal", &["gnome-terminal", "--title=SPT Server", "--"]),
    ("kgx", &["kgx", "--title=SPT Server", "--"]),
    ("ptyxis", &["ptyxis", "--new-window", "--"]),
    ("xfce4-terminal", &["xfce4-terminal", "--title=SPT Server", "-x"]),
    ("alacritty", &["alacritty", "--title", "SPT Server", "-e"]),
    ("kitty", &["kitty", "--title", "SPT Server"]),
    ("foot", &["foot", "--title=SPT Server"]),
    ("wezterm", &["wezterm", "start", "--"]),
    ("tilix", &["tilix", "-t", "SPT Server", "-e"]),
    ("terminator", &["terminator", "-T", "SPT Server", "-x"]),
    ("xterm", &["xterm", "-T", "SPT Server", "-e"]),
    ("x-terminal-emulator", &["x-terminal-emulator", "-e"]),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Which {
    Server,
    Game,
}

fn script_dirs(spt: &SptInstall) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = vec![];
    for d in [spt.root.clone(), spt.server_root.clone(), ci_child(&spt.root, "SPT")] {
        if d.is_dir() && !out.iter().any(|x| x.to_string_lossy().eq_ignore_ascii_case(&d.to_string_lossy())) {
            out.push(d);
        }
    }
    out
}

/// server.sh / launcher.sh in the SPT folder (or its SPT/ or SPT_Runtime/ subfolder).
pub fn find_script(spt: &SptInstall, which: Which) -> Option<PathBuf> {
    if IS_WINDOWS {
        return None;
    }
    let names: &[&str] = if which == Which::Server { &SERVER_SCRIPTS } else { &LAUNCHER_SCRIPTS };
    for d in script_dirs(spt) {
        for n in names {
            let p = ci_child(&d, n);
            if p.is_file() {
                return Some(p);
            }
        }
    }
    None
}

#[derive(Debug, Clone)]
pub enum Cmd {
    Argv(Vec<String>),
    Shell(String), // a custom command line
}

#[derive(Debug, Clone)]
pub struct Plan {
    pub which: Which,
    pub cmd: Cmd,
    pub cwd: PathBuf,
    pub source: &'static str, // custom | script | exe
    pub target: Option<PathBuf>,
}

fn shell_quote(s: &str) -> String {
    if !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || "-_./=:,+@%".contains(c)) {
        s.to_string()
    } else {
        format!("'{}'", s.replace('\'', "'\"'\"'"))
    }
}

impl Plan {
    pub fn shell_line(&self) -> String {
        match &self.cmd {
            Cmd::Shell(s) => s.clone(),
            Cmd::Argv(a) => a.iter().map(|x| shell_quote(x)).collect::<Vec<_>>().join(" "),
        }
    }
    pub fn describe(&self) -> String {
        if self.source == "custom" { format!("custom command: {}", self.shell_line()) } else { self.target.as_ref().map(|t| t.display().to_string()).unwrap_or_default() }
    }
}

/// Split a command line like a POSIX shell would (quotes, backslashes).
pub fn shell_split(s: &str) -> Vec<String> {
    let mut out = vec![];
    let mut cur = String::new();
    let (mut in_s, mut in_d, mut any) = (false, false, false);
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\'' if !in_d => { in_s = !in_s; any = true; }
            '"' if !in_s => { in_d = !in_d; any = true; }
            '\\' if !in_s => { if let Some(n) = chars.next() { cur.push(n); any = true; } }
            c if c.is_whitespace() && !in_s && !in_d => {
                if any { out.push(std::mem::take(&mut cur)); any = false; }
            }
            c => { cur.push(c); any = true; }
        }
    }
    if any {
        out.push(cur);
    }
    out
}

fn fill(custom: &str, spt: &SptInstall, exe: Option<&Path>) -> String {
    let q = |v: &str| if IS_WINDOWS { format!("\"{v}\"") } else { shell_quote(v) };
    custom.replace("{exe}", &q(&exe.map(|e| e.display().to_string()).unwrap_or_else(|| spt.root.display().to_string())))
        .replace("{game_dir}", &q(&spt.root.display().to_string()))
        .replace("{server_dir}", &q(&spt.server_root.display().to_string()))
}

/// Custom command > server.sh/launcher.sh > SPT.Server/Launcher exe (via Wine on Linux).
pub fn plan_for(which: Which, cfg: &AppConfig, spt: &SptInstall) -> Result<Option<Plan>> {
    let custom = if which == Which::Server { cfg.server_command.trim() } else { cfg.game_command.trim() };
    let exe = if which == Which::Server { spt.server_exe() } else { spt.launcher_exe() };
    if !custom.is_empty() {
        let cwd = exe.as_ref().and_then(|e| e.parent().map(Path::to_path_buf)).unwrap_or_else(|| spt.root.clone());
        return Ok(Some(Plan { which, cmd: Cmd::Shell(fill(custom, spt, exe.as_deref())), cwd, source: "custom", target: exe }));
    }
    if let Some(script) = find_script(spt, which) {
        let executable = {
            #[cfg(unix)]
            { use std::os::unix::fs::PermissionsExt; std::fs::metadata(&script).map(|m| m.permissions().mode() & 0o111 != 0).unwrap_or(false) }
            #[cfg(not(unix))]
            { false }
        };
        let s = script.display().to_string();
        let cmd = if executable { vec![s] } else { vec!["bash".into(), s] };
        return Ok(Some(Plan { which, cmd: Cmd::Argv(cmd), cwd: script.parent().unwrap().to_path_buf(), source: "script", target: Some(script) }));
    }
    let Some(exe) = exe else { return Ok(None) };
    let cwd = exe.parent().unwrap().to_path_buf();
    if IS_WINDOWS || ext_lower(&exe) != ".exe" {
        return Ok(Some(Plan { which, cmd: Cmd::Argv(vec![exe.display().to_string()]), cwd, source: "exe", target: Some(exe) }));
    }
    let runner = shell_split(if cfg.wine_command.trim().is_empty() { "wine" } else { &cfg.wine_command });
    if runner.is_empty() || which_prog(&runner[0]).is_none() {
        return err(format!("'{}' was not found.\n\nSPT's Windows executables need Wine/Proton on Linux. Install wine (`sudo pacman -S wine`), add a server.sh/launcher.sh to your SPT folder, or set a custom launch command in Settings.",
            runner.first().map(String::as_str).unwrap_or("wine")));
    }
    let mut argv = runner;
    argv.push(exe.display().to_string());
    Ok(Some(Plan { which, cmd: Cmd::Argv(argv), cwd, source: "exe", target: Some(exe) }))
}

fn which_prog(name: &str) -> Option<PathBuf> {
    let p = Path::new(name);
    if p.is_absolute() {
        return p.is_file().then(|| p.to_path_buf());
    }
    which(name)
}

/// argv prefix for a terminal window, or None if none is installed.
pub fn find_terminal(preferred: &str) -> Option<Vec<String>> {
    let to_vec = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    let pref = preferred.trim();
    if !pref.is_empty() {
        let parts = shell_split(pref);
        if parts.len() == 1 {
            if let Some((_, argv)) = TERMINALS.iter().find(|(n, _)| *n == parts[0]) {
                return which_prog(&parts[0]).map(|_| to_vec(argv));
            }
        }
        return which_prog(&parts[0]).map(|_| parts);
    }
    if let Ok(t) = std::env::var("TERMINAL") {
        let parts = shell_split(&t);
        if let Some(first) = parts.first() {
            if which_prog(first).is_some() {
                let name = file_name(Path::new(first));
                return Some(TERMINALS.iter().find(|(n, _)| *n == name).map(|(_, a)| to_vec(a))
                    .unwrap_or_else(|| { let mut p = parts.clone(); p.push("-e".into()); p }));
            }
        }
    }
    let desktop = format!("{}{}", std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default(), std::env::var("DESKTOP_SESSION").unwrap_or_default()).to_lowercase();
    let mut order: Vec<&(&str, &[&str])> = TERMINALS.iter().collect();
    if desktop.contains("gnome") {
        order.sort_by_key(|(n, _)| !matches!(*n, "kgx" | "gnome-terminal" | "ptyxis"));
    }
    order.into_iter().find(|(n, _)| which(n).is_some()).map(|(_, a)| to_vec(a))
}

pub fn pid_file(spt: &SptInstall) -> PathBuf {
    spt.data_dir().join("server.pid")
}

fn terminal_script(plan: &Plan, pidf: &Path) -> String {
    [
        format!(": {WRAPPER_MARKER}"),
        format!("echo $$ > {}", shell_quote(&pidf.display().to_string())),
        format!("cd {} || exit 1", shell_quote(&plan.cwd.display().to_string())),
        "printf '\\033]0;SPT Server\\007'".to_string(),
        "echo '== CTMM: starting the SPT server =='".to_string(),
        format!("echo {}", shell_quote(&format!("$ {}", plan.shell_line()))),
        "echo".to_string(),
        plan.shell_line(),
        "code=$?".to_string(),
        format!("rm -f {}", shell_quote(&pidf.display().to_string())),
        "echo".to_string(),
        "echo \"SPT server stopped (exit code $code). Press Enter to close this window.\"".to_string(),
        "read -r _".to_string(),
    ].join("\n")
}

fn detach(cmd: &mut Command) -> &mut Command {
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    cmd
}

/// Start the server or launcher. Returns (process, where its output goes).
pub fn start(plan: &Plan, cfg: &AppConfig, spt: &SptInstall) -> Result<(Child, String)> {
    std::fs::create_dir_all(spt.data_dir())?;
    let pidf = pid_file(spt);
    let mut envs: Vec<(String, String)> = vec![];
    if !IS_WINDOWS && !cfg.wine_prefix.trim().is_empty() {
        let p = cfg.wine_prefix.trim();
        let p = if let Some(rest) = p.strip_prefix("~/") { dirs::home_dir().unwrap_or_default().join(rest).display().to_string() } else { p.to_string() };
        envs.push(("WINEPREFIX".into(), p));
    }
    if IS_WINDOWS {
        let mut cmd = match &plan.cmd {
            Cmd::Argv(a) => { let mut c = Command::new(&a[0]); c.args(&a[1..]); c }
            Cmd::Shell(s) => { let mut c = Command::new("cmd"); c.args(["/C", s]); c }
        };
        cmd.current_dir(&plan.cwd).envs(envs);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            if plan.which == Which::Server { cmd.creation_flags(0x0000_0010); } // CREATE_NEW_CONSOLE
        }
        let child = cmd.spawn()?;
        if plan.which == Which::Server {
            let _ = std::fs::write(&pidf, child.id().to_string());
        }
        return Ok((child, if plan.which == Which::Server { "console window".into() } else { String::new() }));
    }
    if plan.which == Which::Server && cfg.server_in_terminal {
        if let Some(term) = find_terminal(&cfg.terminal) {
            let _ = std::fs::remove_file(&pidf);
            let mut cmd = Command::new(&term[0]);
            cmd.args(&term[1..]).arg("bash").arg("-c").arg(terminal_script(plan, &pidf))
                .current_dir(&plan.cwd).envs(envs).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
            detach(&mut cmd);
            let child = cmd.spawn()?;
            return Ok((child, format!("terminal ({})", file_name(Path::new(&term[0])))));
        }
    }
    // no terminal: run in the background, log output to a file
    let log_dir = spt.data_dir().join("logs");
    std::fs::create_dir_all(&log_dir)?;
    let name = if plan.which == Which::Server { "server" } else { "game" };
    let log_path = log_dir.join(format!("{name}.log"));
    let mut logf = std::fs::OpenOptions::new().create(true).append(true).open(&log_path)?;
    use std::io::Write;
    let _ = writeln!(logf, "\n===== {} :: {}", now_iso(), plan.shell_line());
    let mut cmd = match &plan.cmd {
        Cmd::Argv(a) => { let mut c = Command::new(&a[0]); c.args(&a[1..]); c }
        Cmd::Shell(s) => { let mut c = Command::new("bash"); c.args(["-c", s]); c }
    };
    cmd.current_dir(&plan.cwd).envs(envs).stdin(Stdio::null()).stdout(logf.try_clone()?).stderr(logf);
    detach(&mut cmd);
    let child = cmd.spawn()?;
    if plan.which == Which::Server {
        let _ = std::fs::write(&pidf, child.id().to_string());
    }
    Ok((child, format!("log file {}", log_path.display())))
}

// ---------------------------------------------------------------- running server
pub fn server_port(spt: &SptInstall) -> (String, u16) {
    for base in [&spt.server_root, &spt.root] {
        for rel in ["SPT_Data/Server/configs/http.json", "SPT_Data/configs/http.json", "Aki_Data/Server/configs/http.json"] {
            let p = ci_path(base, rel);
            if let Ok(t) = std::fs::read_to_string(&p) {
                if let Ok(v) = serde_json::from_str::<serde_json::Value>(t.trim_start_matches('\u{feff}')) {
                    let ip = v.get("ip").and_then(|x| x.as_str()).unwrap_or("127.0.0.1").to_string();
                    let port = v.get("port").and_then(|x| x.as_u64()).unwrap_or(DEFAULT_PORT as u64) as u16;
                    return (ip, port);
                }
            }
        }
    }
    ("127.0.0.1".into(), DEFAULT_PORT)
}

pub fn port_open(host: &str, port: u16) -> bool {
    let mut hosts = vec!["127.0.0.1".to_string()];
    if !matches!(host, "127.0.0.1" | "0.0.0.0" | "localhost" | "") {
        hosts.push(host.to_string());
    }
    hosts.iter().any(|h| {
        format!("{h}:{port}").parse::<std::net::SocketAddr>().ok()
            .map(|a| std::net::TcpStream::connect_timeout(&a, Duration::from_millis(250)).is_ok()).unwrap_or(false)
    })
}

#[derive(Debug, Clone)]
pub struct Proc {
    pub pid: u32,
    pub ppid: u32,
    pub argv: Vec<String>,
}

#[cfg(target_os = "linux")]
fn linux_procs() -> HashMap<u32, Proc> {
    let mut out = HashMap::new();
    let Ok(rd) = std::fs::read_dir("/proc") else { return out };
    for e in rd.flatten() {
        let Ok(pid) = e.file_name().to_string_lossy().parse::<u32>() else { continue };
        let Ok(stat) = std::fs::read_to_string(format!("/proc/{pid}/stat")) else { continue };
        let Some(close) = stat.rfind(')') else { continue };
        let ppid = stat[close + 2..].split_whitespace().nth(1).and_then(|x| x.parse().ok()).unwrap_or(0);
        let argv = std::fs::read(format!("/proc/{pid}/cmdline")).map(|b| b.split(|c| *c == 0).filter(|a| !a.is_empty())
            .map(|a| String::from_utf8_lossy(a).into_owned()).collect()).unwrap_or_default();
        out.insert(pid, Proc { pid, ppid, argv });
    }
    out
}

#[cfg(target_os = "linux")]
fn is_server_proc(p: &Proc, script: &str) -> bool {
    for a in p.argv.iter().take(3) {
        let base = a.replace('\\', "/").rsplit('/').next().unwrap_or("").to_lowercase();
        if SERVER_PROGRAMS.contains(&base.as_str()) || (!script.is_empty() && a == script) {
            return true;
        }
    }
    p.argv.iter().any(|a| a.contains(WRAPPER_MARKER))
}

fn recorded_pid(spt: &SptInstall) -> u32 {
    std::fs::read_to_string(pid_file(spt)).ok().and_then(|s| s.trim().parse().ok()).unwrap_or(0)
}

#[cfg(target_os = "linux")]
fn server_pids(spt: &SptInstall) -> Vec<u32> {
    let procs = linux_procs();
    let me = std::process::id();
    let mut mine: HashSet<u32> = HashSet::new(); // this app and its parents are never touched
    let mut p = me;
    while p != 0 && mine.insert(p) {
        p = procs.get(&p).map(|x| x.ppid).unwrap_or(0);
    }
    let mut roots: HashSet<u32> = HashSet::new();
    let rec = recorded_pid(spt);
    if rec != 0 && procs.contains_key(&rec) {
        roots.insert(rec);
    }
    let script = find_script(spt, Which::Server).map(|s| s.display().to_string()).unwrap_or_default();
    for pr in procs.values() {
        if is_server_proc(pr, &script) {
            roots.insert(pr.pid);
        }
    }
    let mut children: HashMap<u32, Vec<u32>> = HashMap::new();
    for pr in procs.values() {
        children.entry(pr.ppid).or_default().push(pr.pid);
    }
    let mut tree: Vec<u32> = vec![];
    let mut stack: Vec<u32> = roots.into_iter().filter(|p| !mine.contains(p)).collect();
    while let Some(pid) = stack.pop() {
        if tree.contains(&pid) || mine.contains(&pid) {
            continue;
        }
        tree.push(pid);
        if let Some(c) = children.get(&pid) {
            stack.extend(c);
        }
    }
    tree
}

#[cfg(windows)]
fn server_pids(spt: &SptInstall) -> Vec<u32> {
    let mut pids = vec![];
    for image in ["SPT.Server.exe", "Aki.Server.exe"] {
        let mut c = Command::new("tasklist");
        c.args(["/FI", &format!("IMAGENAME eq {image}"), "/FO", "CSV", "/NH"]);
        no_window(&mut c);
        if let Ok(o) = c.output() {
            for line in String::from_utf8_lossy(&o.stdout).lines() {
                let parts: Vec<&str> = line.split("\",\"").map(|p| p.trim_matches('"')).collect();
                if let Some(pid) = parts.get(1).and_then(|p| p.parse().ok()) {
                    pids.push(pid);
                }
            }
        }
    }
    let rec = recorded_pid(spt);
    if rec != 0 && !pids.contains(&rec) && pid_alive(rec) {
        pids.push(rec);
    }
    pids
}

#[cfg(not(any(target_os = "linux", windows)))]
fn server_pids(_spt: &SptInstall) -> Vec<u32> {
    vec![]
}

pub fn pid_alive(pid: u32) -> bool {
    if pid == 0 {
        return false;
    }
    #[cfg(unix)]
    {
        if unsafe { libc::kill(pid as i32, 0) } != 0 && std::io::Error::last_os_error().raw_os_error() != Some(libc::EPERM) {
            return false;
        }
        // a zombie counts as gone
        match std::fs::read_to_string(format!("/proc/{pid}/stat")) {
            Ok(s) => s.rsplit(')').next().and_then(|r| r.split_whitespace().next()) != Some("Z"),
            Err(_) => true,
        }
    }
    #[cfg(windows)]
    {
        let mut c = Command::new("tasklist");
        c.args(["/FI", &format!("PID eq {pid}"), "/NH"]);
        no_window(&mut c);
        c.output().map(|o| String::from_utf8_lossy(&o.stdout).contains(&pid.to_string())).unwrap_or(false)
    }
}

#[derive(Debug, Clone)]
pub struct ServerStatus {
    pub running: bool,
    pub pids: Vec<u32>,
    pub port_open: bool,
    pub port: u16,
    pub detail: String,
}

pub fn server_status(spt: &SptInstall) -> ServerStatus {
    let (host, port) = server_port(spt);
    let open = port_open(&host, port);
    let pids = server_pids(spt);
    let running = !pids.is_empty() || open;
    if !running {
        let _ = std::fs::remove_file(pid_file(spt));
    }
    let detail = if open && pids.is_empty() {
        format!("something is answering on port {port}")
    } else if !pids.is_empty() {
        format!("{} process(es){}", pids.len(), if open { format!(", port {port}") } else { String::new() })
    } else {
        String::new()
    };
    ServerStatus { running, pids, port_open: open, port, detail }
}

/// Stop the server (and the terminal/script running it). Returns (processes signalled, all gone).
pub fn stop_server(spt: &SptInstall, timeout: Duration) -> (usize, bool) {
    let pids = server_pids(spt);
    #[cfg(windows)]
    {
        let _ = timeout;
        for pid in &pids {
            let mut c = Command::new("taskkill");
            c.args(["/PID", &pid.to_string(), "/T", "/F"]);
            no_window(&mut c);
            let _ = c.output();
        }
        let _ = std::fs::remove_file(pid_file(spt));
        std::thread::sleep(Duration::from_millis(500));
        return (pids.len(), !pids.iter().any(|p| pid_alive(*p)));
    }
    #[cfg(unix)]
    {
        if pids.is_empty() {
            let _ = std::fs::remove_file(pid_file(spt));
            return (0, true);
        }
        for (sig, wait) in [(libc::SIGTERM, timeout), (libc::SIGKILL, Duration::from_secs(2))] {
            for pid in pids.iter().rev() { // children first
                unsafe { libc::kill(*pid as i32, sig); }
            }
            let end = Instant::now() + wait;
            while Instant::now() < end && pids.iter().any(|p| pid_alive(*p)) {
                std::thread::sleep(Duration::from_millis(200));
            }
            if !pids.iter().any(|p| pid_alive(*p)) {
                break;
            }
        }
        let _ = std::fs::remove_file(pid_file(spt));
        (pids.len(), !pids.iter().any(|p| pid_alive(*p)))
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = timeout;
        (pids.len(), true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split() {
        assert_eq!(shell_split("lutris lutris:rungameid/3"), vec!["lutris", "lutris:rungameid/3"]);
        assert_eq!(shell_split(r#"a "b c" 'd e' f\ g"#), vec!["a", "b c", "d e", "f g"]);
        assert_eq!(shell_quote("/a b/'x"), "'/a b/'\"'\"'x'");
    }
}
