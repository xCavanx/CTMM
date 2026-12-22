//! Native file dialogs. On Linux kdialog / zenity are used when present (they look native on KDE and
//! GNOME and don't need a portal); otherwise rfd. Blocking: call from a worker thread.

use std::path::{Path, PathBuf};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Files,
    File,
    Dir,
    Save,
}

#[derive(Clone, Debug)]
pub struct Req {
    pub kind: Kind,
    pub title: String,
    /// Folder to start in (for Save: the suggested file path).
    pub start: PathBuf,
    /// (label, extensions without dots)
    pub filter: Option<(String, Vec<String>)>,
}

pub const ARCHIVE_EXTS: [&str; 9] = ["zip", "7z", "rar", "tar", "gz", "tgz", "xz", "bz2", "json"];

impl Req {
    pub fn new(kind: Kind, title: &str, start: impl Into<PathBuf>) -> Self {
        Req { kind, title: title.into(), start: start.into(), filter: None }
    }
    pub fn filter(mut self, label: &str, exts: &[&str]) -> Self {
        self.filter = Some((label.into(), exts.iter().map(|s| s.to_string()).collect()));
        self
    }
}

/// Ok(None) = the user cancelled. Ok(Some(vec)) = chosen path(s). Err = no file dialog could be shown.
pub fn ask(req: &Req) -> Result<Option<Vec<PathBuf>>, String> {
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        if let Some(r) = ask_helper(req) {
            return Ok(r);
        }
        // rfd talks to the desktop portal over D-Bus; without a session bus nothing would appear
        let bus = std::env::var_os("DBUS_SESSION_BUS_ADDRESS").is_some()
            || std::env::var_os("XDG_RUNTIME_DIR").map(|d| Path::new(&d).join("bus").exists()).unwrap_or(false);
        if !bus {
            return Err("No file dialog is available on this system. Install kdialog (KDE) or zenity (GNOME), or drag the files onto the window instead.".into());
        }
    }
    Ok(ask_rfd(req))
}

fn ask_rfd(req: &Req) -> Option<Vec<PathBuf>> {
    let mut d = rfd::FileDialog::new().set_title(&req.title);
    let dir = if req.kind == Kind::Save { req.start.parent().map(Path::to_path_buf).unwrap_or_default() } else { req.start.clone() };
    if dir.is_dir() {
        d = d.set_directory(&dir);
    }
    if let Some((label, exts)) = &req.filter {
        d = d.add_filter(label, exts).add_filter("All files", &["*"]);
    }
    match req.kind {
        Kind::Files => d.pick_files(),
        Kind::File => d.pick_file().map(|p| vec![p]),
        Kind::Dir => d.pick_folder().map(|p| vec![p]),
        Kind::Save => {
            if let Some(n) = req.start.file_name() {
                d = d.set_file_name(n.to_string_lossy());
            }
            d.save_file().map(|p| vec![p])
        }
    }
}

/// Some(result) when kdialog/zenity ran; None to fall back to rfd.
#[cfg(all(unix, not(target_os = "macos")))]
fn ask_helper(req: &Req) -> Option<Option<Vec<PathBuf>>> {
    use ctmm::archive::which;
    let desktop = format!("{}{}", std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default(), std::env::var("DESKTOP_SESSION").unwrap_or_default()).to_lowercase();
    let kd = which("kdialog");
    let zen = which("zenity");
    let use_kd = kd.is_some() && (desktop.contains("kde") || desktop.contains("plasma") || zen.is_none());
    let start = req.start.to_string_lossy().to_string();
    let (label, pats) = match &req.filter {
        Some((l, e)) => (l.clone(), e.iter().map(|x| format!("*.{x}")).collect::<Vec<_>>().join(" ")),
        None => ("All files".to_string(), "*".to_string()),
    };
    let mut cmd: Vec<String>;
    if use_kd {
        let kd = kd?.to_string_lossy().to_string();
        let filt = format!("{pats}|{label}\n*|All files");
        cmd = vec![kd, "--title".into(), req.title.clone()];
        match req.kind {
            Kind::Files => cmd.extend(["--getopenfilename".into(), start, filt, "--multiple".into(), "--separate-output".into()]),
            Kind::File => cmd.extend(["--getopenfilename".into(), start, filt]),
            Kind::Save => cmd.extend(["--getsavefilename".into(), start, filt]),
            Kind::Dir => cmd.extend(["--getexistingdirectory".into(), start]),
        }
    } else if let Some(z) = zen {
        let z = z.to_string_lossy().to_string();
        let filters = [format!("--file-filter={label} | {pats}"), "--file-filter=All files | *".to_string()];
        let dir = format!("--filename={}/", start.trim_end_matches('/'));
        cmd = vec![z, "--file-selection".into(), "--title".into(), req.title.clone()];
        match req.kind {
            Kind::Files => { cmd.extend(["--multiple".into(), "--separator".into(), "\n".into(), dir]); cmd.extend(filters); }
            Kind::File => { cmd.push(dir); cmd.extend(filters); }
            Kind::Save => { cmd.extend(["--save".into(), "--confirm-overwrite".into(), format!("--filename={start}")]); cmd.extend(filters); }
            Kind::Dir => cmd.extend(["--directory".into(), dir]),
        }
    } else {
        return None;
    }
    let out = std::process::Command::new(&cmd[0]).args(&cmd[1..]).stderr(std::process::Stdio::null()).output().ok()?;
    if !out.status.success() {
        return Some(None);
    }
    let txt = String::from_utf8_lossy(&out.stdout);
    let paths: Vec<PathBuf> = txt.lines().map(str::trim).filter(|l| !l.is_empty()).map(PathBuf::from).collect();
    Some(if paths.is_empty() { None } else { Some(paths) })
}

/// Where to start browsing for downloads.
pub fn downloads_dir() -> PathBuf {
    let d = dirs::download_dir().unwrap_or_else(|| dirs::home_dir().unwrap_or_default().join("Downloads"));
    if d.is_dir() { d } else { dirs::home_dir().unwrap_or_default() }
}
