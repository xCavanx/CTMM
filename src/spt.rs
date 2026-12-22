//! Where things are in an SPT install (3.x, 4.x, SPT_Runtime/ Linux setups).

use crate::util::*;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

pub const SERVER_EXES: [&str; 4] = ["SPT.Server.exe", "SPT.Server", "SPT.Server.Linux", "Aki.Server.exe"];
pub const LAUNCHER_EXES: [&str; 2] = ["SPT.Launcher.exe", "Aki.Launcher.exe"];
const SKIP_SUBDIRS: [&str; 9] = ["bepinex", "ctmm", "cavanmodmanager", "escapefromtarkov_data", "user", "logs",
    "monobleedingedge", "cache", "screenshots"];

#[derive(Debug)]
pub struct SptInstall {
    pub root: PathBuf,
    pub server_root: PathBuf,
    pub layout: u8,
    pub version_override: Mutex<String>,
    cache: Mutex<Option<(Instant, String, String)>>,
}

impl Clone for SptInstall {
    fn clone(&self) -> Self {
        SptInstall {
            root: self.root.clone(),
            server_root: self.server_root.clone(),
            layout: self.layout,
            version_override: Mutex::new(self.version_override.lock().unwrap().clone()),
            cache: Mutex::new(None),
        }
    }
}

fn has_server(d: &Path) -> bool {
    SERVER_EXES.iter().any(|n| ci_child(d, n).is_file()) || ci_child(d, "SPT_Data").is_dir()
}

fn subdirs(d: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(d)
        .map(|rd| {
            rd.flatten()
                .filter(|e| e.path().is_dir())
                .filter(|e| !SKIP_SUBDIRS.contains(&e.file_name().to_string_lossy().to_lowercase().as_str()))
                .map(|e| e.path())
                .collect()
        })
        .unwrap_or_default();
    v.sort_by_key(|d| {
        let n = file_name(d).to_lowercase();
        (n != "spt", !(n.contains("spt") || n.contains("server") || n.contains("runtime")), n)
    });
    v
}

impl SptInstall {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        let root = root.into();
        let server_root = Self::find_server_root(&root);
        let mut s = SptInstall {
            root,
            server_root,
            layout: 3,
            version_override: Mutex::new(String::new()),
            cache: Mutex::new(None),
        };
        s.layout = s.guess_layout();
        s
    }

    /// The server's folder: the SPT folder itself (3.x), SPT/ (4.x), or e.g. SPT_Runtime/ on Linux.
    fn find_server_root(root: &Path) -> PathBuf {
        let subs = subdirs(root);
        let user_mods = |d: &Path| ci_path(d, "user/mods").is_dir();
        if let Some(d) = subs.iter().find(|d| has_server(d) && user_mods(d)) {
            return d.clone();
        }
        if has_server(root) {
            return root.to_path_buf();
        }
        if let Some(d) = subs.iter().find(|d| has_server(d)) {
            return d.clone();
        }
        if let Some(d) = subs.iter().find(|d| user_mods(d)) {
            return d.clone();
        }
        root.to_path_buf()
    }

    fn guess_layout(&self) -> u8 {
        let ver = self.spt_version();
        if ver.starts_with('3') {
            return 3;
        }
        if ver.starts_with('4') {
            return 4;
        }
        if let Ok(rd) = std::fs::read_dir(self.server_mods_dir()) {
            for e in rd.flatten() {
                let d = e.path();
                if d.is_dir() {
                    if ci_child(&d, "package.json").is_file() {
                        return 3;
                    }
                    if std::fs::read_dir(&d).map(|r| r.flatten().any(|f| ext_lower(&f.path()) == ".dll")).unwrap_or(false) {
                        return 4;
                    }
                }
            }
        }
        if self.server_root == self.root { 3 } else { 4 }
    }

    // ------------------------------------------------------------ paths
    pub fn bepinex_dir(&self) -> PathBuf { ci_child(&self.root, "BepInEx") }
    pub fn plugins_dir(&self) -> PathBuf { ci_child(&self.bepinex_dir(), "plugins") }
    pub fn patchers_dir(&self) -> PathBuf { ci_child(&self.bepinex_dir(), "patchers") }
    pub fn server_mods_dir(&self) -> PathBuf { ci_path(&self.server_root, "user/mods") }
    pub fn profiles_dir(&self) -> PathBuf { ci_path(&self.server_root, "user/profiles") }
    pub fn server_logs_dir(&self) -> PathBuf { ci_path(&self.server_root, "user/logs") }
    pub fn bepinex_log(&self) -> PathBuf { ci_child(&self.bepinex_dir(), "LogOutput.log") }
    /// `<SPT>/CTMM`; the old `<SPT>/CavanModManager` while it couldn't be renamed yet.
    pub fn data_dir(&self) -> PathBuf {
        let new = self.root.join(DATA_DIR_NAME);
        if !new.exists() {
            let old = self.root.join(OLD_DATA_DIR_NAME);
            if old.is_dir() {
                return old;
            }
        }
        new
    }

    /// Renames the data folder of versions up to 2.0 (`CavanModManager`) to `CTMM`.
    /// Returns a message for the log when something was done or went wrong.
    pub fn migrate_data_dir(&self) -> Option<String> {
        let old = self.root.join(OLD_DATA_DIR_NAME);
        let new = self.root.join(DATA_DIR_NAME);
        if !old.is_dir() || new.exists() {
            return None;
        }
        Some(match std::fs::rename(&old, &new) {
            Ok(()) => format!("Moved the manager's data folder from {OLD_DATA_DIR_NAME} to {DATA_DIR_NAME}."),
            Err(e) => format!("Couldn't rename {} to {DATA_DIR_NAME} ({e}); still using the old folder.", old.display()),
        })
    }

    pub fn rel(&self, p: &Path) -> String {
        rel_of(&self.root, p).unwrap_or_else(|| p.to_string_lossy().into_owned())
    }

    pub fn server_root_rel(&self) -> String {
        if self.server_root == self.root { String::new() } else { self.rel(&self.server_root) }
    }

    fn find_exe(&self, names: &[&str], dirs: &[&Path]) -> Option<PathBuf> {
        let mut ordered: Vec<&str> = names.to_vec();
        if !IS_WINDOWS {  // prefer a native Linux server binary if one exists
            ordered.sort_by_key(|n| n.ends_with(".exe"));
        }
        for d in dirs {
            for n in &ordered {
                let p = ci_child(d, n);
                if p.is_file() {
                    return Some(p);
                }
            }
        }
        None
    }

    pub fn server_exe(&self) -> Option<PathBuf> {
        self.find_exe(&SERVER_EXES, &[&self.server_root, &self.root])
    }

    pub fn launcher_exe(&self) -> Option<PathBuf> {
        self.find_exe(&LAUNCHER_EXES, &[&self.root, &self.server_root])
    }

    // ------------------------------------------------------------ version
    pub fn set_version_override(&self, v: &str) {
        *self.version_override.lock().unwrap() = v.trim().to_string();
    }

    pub fn spt_version(&self) -> String {
        self.spt_version_info().0
    }

    /// (version, where it was found).
    pub fn spt_version_info(&self) -> (String, String) {
        let o = self.version_override.lock().unwrap().clone();
        if !o.trim().is_empty() {
            return (o.trim().to_string(), "set in Settings".into());
        }
        if let Some((t, v, s)) = self.cache.lock().unwrap().as_ref() {
            if t.elapsed() < Duration::from_secs(30) {
                return (v.clone(), s.clone());
            }
        }
        let (v, s) = self.detect_version();
        *self.cache.lock().unwrap() = Some((Instant::now(), v.clone(), s.clone()));
        (v, s)
    }

    pub fn detected_version_info(&self) -> (String, String) {
        self.detect_version()
    }

    fn detect_version(&self) -> (String, String) {
        for p in self.core_json_candidates() {
            if let Ok(txt) = std::fs::read_to_string(&p) {
                if let Ok(v) = serde_json::from_str::<serde_json::Value>(txt.trim_start_matches('\u{feff}')) {
                    let raw = v.get("sptVersion").or_else(|| v.get("akiVersion")).and_then(|x| x.as_str()).unwrap_or("");
                    let c = clean_spt_version(raw);
                    if !c.is_empty() {
                        return (c, self.rel(&p));
                    }
                }
            }
        }
        for p in self.binary_candidates() {
            let v = pe_product_version(&p);
            if !v.is_empty() {
                return (v, self.rel(&p));
            }
        }
        (String::new(), String::new())
    }

    pub fn core_json_candidates(&self) -> Vec<PathBuf> {
        let fixed = ["SPT_Data/Server/configs/core.json", "SPT_Data/configs/core.json",
            "Aki_Data/Server/configs/core.json", "SPT_Data/Server/core.json", "configs/core.json"];
        let mut bases = vec![self.server_root.clone(), self.root.clone()];
        for d in subdirs(&self.root) {
            if d != self.server_root {
                bases.push(d);
            }
        }
        let mut out: Vec<PathBuf> = vec![];
        for b in &bases {
            for c in fixed {
                let p = ci_path(b, c);
                if p.is_file() && !out.contains(&p) {
                    out.push(p);
                }
            }
        }
        for b in &bases {
            for dd in ["SPT_Data", "Aki_Data"] {
                let d = ci_child(b, dd);
                if !d.is_dir() {
                    continue;
                }
                let walker = walkdir::WalkDir::new(&d).max_depth(4).into_iter().filter_entry(|e| {
                    let n = e.file_name().to_string_lossy().to_lowercase();
                    !(e.file_type().is_dir() && matches!(n.as_str(), "database" | "images" | "locales"))
                });
                for e in walker.flatten() {
                    if e.file_type().is_file() && e.file_name().to_string_lossy().eq_ignore_ascii_case("core.json") {
                        let p = e.path().to_path_buf();
                        if !out.contains(&p) {
                            out.push(p);
                        }
                    }
                }
            }
        }
        out
    }

    pub fn binary_candidates(&self) -> Vec<PathBuf> {
        let names = ["SPTarkov.Server.Core.dll", "SPTarkov.Server.dll", "SPT.Server.dll", "SPT.Server.exe",
            "Aki.Server.exe", "SPT.Launcher.exe", "SPT.Launcher.dll", "Aki.Launcher.exe"];
        let mut out = vec![];
        let mut bases = vec![self.server_root.clone(), self.root.clone()];
        bases.extend(subdirs(&self.root));
        for b in &bases {
            for n in names {
                let p = ci_child(b, n);
                if p.is_file() && !out.contains(&p) {
                    out.push(p);
                }
            }
        }
        for d in [ci_child(&self.plugins_dir(), "spt"), self.plugins_dir()] {
            for n in ["spt-core.dll", "spt-common.dll", "spt-reflection.dll", "aki-core.dll"] {
                let p = ci_child(&d, n);
                if p.is_file() && !out.contains(&p) {
                    out.push(p);
                }
            }
        }
        // SPT's client modules under another name (e.g. Tushonka builds): <x>-core.dll in their folder
        if let Ok(rd) = std::fs::read_dir(self.plugins_dir()) {
            for e in rd.flatten() {
                let d = e.path();
                if !d.is_dir() || !crate::manager::is_core_dir(&d) {
                    continue;
                }
                if let Ok(files) = std::fs::read_dir(&d) {
                    for f in files.flatten() {
                        let n = f.file_name().to_string_lossy().to_lowercase();
                        let p = f.path();
                        if (n.ends_with("-core.dll") || n.ends_with(".core.dll")) && !out.contains(&p) {
                            out.push(p);
                        }
                    }
                }
            }
        }
        out
    }
}

pub fn has_mod_folders(path: &Path) -> bool {
    path.is_dir()
        && (ci_child(path, "BepInEx").is_dir()
            || ci_path(path, "user/mods").is_dir()
            || ci_path(path, "SPT/user/mods").is_dir()
            || ci_child(path, "EscapeFromTarkov.exe").is_file())
}

pub fn looks_like_spt(path: &Path) -> bool {
    if !path.is_dir() {
        return false;
    }
    let has_eft = ci_child(path, "EscapeFromTarkov.exe").is_file();
    let mut markers = SERVER_EXES.iter().chain(LAUNCHER_EXES.iter()).any(|n| ci_child(path, n).exists());
    let spt_sub = ci_child(path, "SPT");
    markers |= spt_sub.is_dir() && SERVER_EXES.iter().any(|n| ci_child(&spt_sub, n).exists());
    markers |= ci_path(path, "user/mods").is_dir() || ci_path(path, "SPT/user/mods").is_dir();
    markers |= SptInstall::new(path).server_exe().is_some();
    (has_eft || ci_child(path, "BepInEx").is_dir()) && markers
}

fn candidate_dirs() -> Vec<PathBuf> {
    let names = ["SPT", "SPTarkov", "SPT-AKI", "SPT_AKI", "spt", "sptarkov", "Tarkov", "EFT", "SPTAKI"];
    let home = dirs::home_dir().unwrap_or_default();
    let mut c: Vec<PathBuf> = vec![];
    if IS_WINDOWS {
        for letter in b'C'..=b'Z' {
            let drive = PathBuf::from(format!("{}:\\", letter as char));
            if !drive.exists() {
                continue;
            }
            for n in names {
                c.push(drive.join(n));
                c.push(drive.join("Games").join(n));
                c.push(drive.join("Program Files").join(n));
            }
            if let Ok(rd) = std::fs::read_dir(&drive) {
                c.extend(rd.flatten().map(|e| e.path()).filter(|p| p.is_dir()));
            }
        }
        for sub in ["Desktop", "Documents", "Games", "Downloads"] {
            for n in names {
                c.push(home.join(sub).join(n));
            }
        }
    } else {
        let mut roots = vec![home.clone(), home.join("Games"), home.join(".wine/drive_c"), home.join(".wine/drive_c/Games")];
        let globs = [("Games", vec!["", "drive_c", "drive_c/Games", "drive_c/Program Files"]),
            (".local/share/Steam/steamapps/compatdata", vec!["pfx/drive_c"]),
            (".steam/steam/steamapps/compatdata", vec!["pfx/drive_c"]),
            (".local/share/bottles/bottles", vec!["drive_c"]),
            (".var/app/com.usebottles.bottles/data/bottles/bottles", vec!["drive_c"])];
        for (base, subs) in globs {
            if let Ok(rd) = std::fs::read_dir(home.join(base)) {
                for e in rd.flatten() {
                    for s in &subs {
                        roots.push(if s.is_empty() { e.path() } else { e.path().join(s) });
                    }
                }
            }
        }
        let user = std::env::var("USER").unwrap_or_default();
        for media in [PathBuf::from("/run/media").join(&user), PathBuf::from("/media").join(&user), PathBuf::from("/mnt")] {
            if let Ok(rd) = std::fs::read_dir(&media) {
                for e in rd.flatten() {
                    roots.push(e.path());
                    roots.push(e.path().join("Games"));
                }
            }
        }
        for r in roots {
            c.push(r.clone());
            for n in names {
                c.push(r.join(n));
            }
        }
    }
    let mut seen = std::collections::HashSet::new();
    c.into_iter().filter(|p| seen.insert(p.to_string_lossy().to_lowercase())).collect()
}

pub fn autodetect() -> Option<PathBuf> {
    candidate_dirs().into_iter().find(|p| looks_like_spt(p))
}
