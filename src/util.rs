//! Small helpers shared by the whole crate.

use regex::Regex;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

pub const APP_NAME: &str = "CTMM";
pub const APP_FULL_NAME: &str = "Cavan Tushonka Mod Manager";
pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");
/// GitHub repository (`owner/name`) this program was built from; set by build.rs in GitHub Actions
/// builds, empty in local builds.
pub const APP_REPO: &str = env!("CTMM_REPO");
pub const DATA_DIR_NAME: &str = "CTMM";
/// The data folder's name before the rename (versions up to 2.0); moved to `DATA_DIR_NAME` on start.
pub const OLD_DATA_DIR_NAME: &str = "CavanModManager";
pub const IS_WINDOWS: bool = cfg!(windows);

/// An error meant to be shown to the user as-is.
#[derive(Debug, Clone)]
pub struct MmError(pub String);

impl std::fmt::Display for MmError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for MmError {}
impl From<std::io::Error> for MmError {
    fn from(e: std::io::Error) -> Self {
        MmError(e.to_string())
    }
}
impl From<String> for MmError {
    fn from(s: String) -> Self {
        MmError(s)
    }
}
impl From<&str> for MmError {
    fn from(s: &str) -> Self {
        MmError(s.to_string())
    }
}

pub type Result<T> = std::result::Result<T, MmError>;

pub fn err<T>(msg: impl Into<String>) -> Result<T> {
    Err(MmError(msg.into()))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {
    Info,
    Ok,
    Warn,
    Error,
}

/// Thread-safe log sink.
pub type LogFn = std::sync::Arc<dyn Fn(&str, Level) + Send + Sync>;

pub fn null_log() -> LogFn {
    std::sync::Arc::new(|_, _| {})
}

pub fn now_iso() -> String {
    chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string()
}

fn re(cell: &'static OnceLock<Regex>, pat: &str) -> &'static Regex {
    cell.get_or_init(|| Regex::new(pat).expect("valid regex"))
}

/// parent/name, re-using an existing entry whose name differs only by case.
/// Windows is case-insensitive already; Linux (Wine/Proton installs) is not.
/// `parent/name`, using the real spelling of an existing entry whose name differs only in case
/// (Linux: so `bepinex/Plugins` lands in `BepInEx/plugins`; Windows: so the real name is recorded).
pub fn ci_child(parent: &Path, name: &str) -> PathBuf {
    let exact = parent.join(name);
    if !IS_WINDOWS && exact.exists() {
        return exact;
    }
    let low = name.to_lowercase();
    if let Ok(rd) = std::fs::read_dir(parent) {
        for e in rd.flatten() {
            if e.file_name().to_string_lossy().to_lowercase() == low {
                return parent.join(e.file_name());
            }
        }
    }
    exact
}

pub fn ci_path(base: &Path, rel: &str) -> PathBuf {
    let mut p = base.to_path_buf();
    for part in rel.split('/').filter(|s| !s.is_empty()) {
        p = ci_child(&p, part);
    }
    p
}

/// A path as text for comparing: forward slashes, lower case, no trailing slash. (On Windows a path
/// can mix `\` and `/`, so comparing the plain text would miss equal paths.)
pub fn path_key(p: &Path) -> String {
    p.to_string_lossy().replace('\\', "/").to_lowercase().trim_end_matches('/').to_string()
}

/// Path relative to `root`, with forward slashes.
pub fn rel_of(root: &Path, p: &Path) -> Option<String> {
    p.strip_prefix(root).ok().map(|r| {
        r.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect::<Vec<_>>().join("/")
    })
}

/// 'SAIN-3.2.1-beta' -> 'SAIN', 'Cool Mod v1.0' -> 'Cool Mod'.
pub fn strip_version(name: &str) -> String {
    static R: OnceLock<Regex> = OnceLock::new();
    let r = re(&R, r"(?i)[\s._-]*v?\d+(?:[._]\d+)+.*$");
    let cleaned = r.replace(name, "").trim_matches(|c| c == ' ' || c == '.' || c == '_' || c == '-').to_string();
    if cleaned.is_empty() { name.to_string() } else { cleaned }
}

pub fn guess_version(name: &str) -> String {
    static R: OnceLock<Regex> = OnceLock::new();
    let r = re(&R, r"v?(\d+(?:\.\d+){1,3}(?:[-+][0-9A-Za-z.]+)?)");
    r.captures(name).map(|c| c[1].to_string()).unwrap_or_default()
}

pub fn safe_folder_name(name: &str) -> String {
    static R: OnceLock<Regex> = OnceLock::new();
    let r = re(&R, r#"[<>:"/\\|?*\x00-\x1f]"#);
    let s = r.replace_all(name, "_").trim_matches(|c| c == ' ' || c == '.').to_string();
    if s.is_empty() { "Mod".into() } else { s }
}

pub fn file_name(p: &Path) -> String {
    p.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
}

pub fn archive_stem(p: &Path) -> String {
    let name = file_name(p);
    let low = name.to_lowercase();
    for ext in [".tar.gz", ".tar.xz", ".tar.bz2"] {
        if low.ends_with(ext) {
            return name[..name.len() - ext.len()].to_string();
        }
    }
    p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or(name)
}

pub fn ext_lower(p: &Path) -> String {
    p.extension().map(|e| format!(".{}", e.to_string_lossy().to_lowercase())).unwrap_or_default()
}

const CONFIG_EXTS: [&str; 9] = [".cfg", ".json", ".json5", ".jsonc", ".ini", ".yaml", ".yml", ".toml", ".xml"];

/// Is this a user-tunable config file worth preserving on update?
pub fn is_config_file(rel: &str) -> bool {
    let low = rel.to_lowercase();
    let parts: Vec<&str> = low.split('/').collect();
    let name = *parts.last().unwrap_or(&"");
    if name == "package.json" || !CONFIG_EXTS.iter().any(|e| name.ends_with(e)) {
        return false;
    }
    if name.ends_with(".cfg") {
        return true;
    }
    if parts[..parts.len() - 1].iter().any(|p| matches!(*p, "config" | "configs" | "settings")) {
        return true;
    }
    let stem = name.rsplit_once('.').map(|(a, _)| a).unwrap_or(name);
    matches!(stem, "config" | "settings" | "configuration")
}

/// "Looting Bots" == "LootingBots" == "looting-bots".
pub fn norm_name(s: &str) -> String {
    s.to_lowercase().chars().filter(|c| c.is_ascii_alphanumeric()).collect()
}

/// '4.1.6+1a2b3c' / 'v3.11.3' -> '4.1.6'; '' if it doesn't look like an SPT version.
pub fn clean_spt_version(v: &str) -> String {
    static R: OnceLock<Regex> = OnceLock::new();
    let r = re(&R, r"(\d+)\.(\d+)\.(\d+)");
    if let Some(c) = r.captures(v) {
        let major: u32 = c[1].parse().unwrap_or(0);
        if (3..=9).contains(&major) {
            return format!("{}.{}.{}", &c[1], &c[2], &c[3]);
        }
    }
    String::new()
}

/// ProductVersion/FileVersion from a Windows .exe/.dll version resource (plain UTF-16 search).
pub fn pe_product_version(path: &Path) -> String {
    let Ok(meta) = std::fs::metadata(path) else { return String::new() };
    if meta.len() > 96 * 1024 * 1024 {
        return String::new();
    }
    let Ok(data) = std::fs::read(path) else { return String::new() };
    for key in ["ProductVersion", "FileVersion"] {
        let mut pat: Vec<u8> = key.encode_utf16().flat_map(|u| u.to_le_bytes()).collect();
        pat.extend_from_slice(&[0, 0]);
        let mut start = 0;
        while let Some(off) = find_bytes(&data[start..], &pat) {
            let i = start + off;
            start = i + 2;
            let mut j = i + pat.len();
            while j + 1 < data.len() && data[j] == 0 && data[j + 1] == 0 && j < i + pat.len() + 8 {
                j += 2;
            }
            let mut k = j;
            while k + 1 < data.len() && k < j + 128 && !(data[k] == 0 && data[k + 1] == 0) {
                k += 2;
            }
            let units: Vec<u16> = data[j..k.min(data.len())]
                .chunks_exact(2)
                .map(|c| u16::from_le_bytes([c[0], c[1]]))
                .collect();
            let v = clean_spt_version(&String::from_utf16_lossy(&units));
            if !v.is_empty() {
                return v;
            }
        }
    }
    String::new()
}

pub fn find_bytes(hay: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || hay.len() < needle.len() {
        return None;
    }
    hay.windows(needle.len()).position(|w| w == needle)
}

/// Shorten a long path in the middle: /mnt/Cachy…/Games/SPT
pub fn short_path(p: &str, limit: usize) -> String {
    let chars: Vec<char> = p.chars().collect();
    if chars.len() <= limit {
        return p.to_string();
    }
    let keep = (limit - 1) / 2;
    let a: String = chars[..keep].iter().collect();
    let b: String = chars[chars.len() - keep..].iter().collect();
    format!("{a}…{b}")
}

pub fn human_size(n: u64) -> String {
    if n == 0 {
        return "—".into();
    }
    let mut f = n as f64;
    for unit in ["B", "KB", "MB", "GB"] {
        if f < 1024.0 || unit == "GB" {
            return if unit == "B" { format!("{f:.0} B") } else { format!("{f:.1} {unit}") };
        }
        f /= 1024.0;
    }
    format!("{f:.1} GB")
}

pub fn human_count(n: u64) -> String {
    if n >= 1_000_000 {
        format!("{:.1}M", n as f64 / 1e6)
    } else if n >= 1_000 {
        format!("{:.1}k", n as f64 / 1e3)
    } else {
        n.to_string()
    }
}

/// Open a file or folder in the OS file manager / default app.
pub fn open_path(p: &Path) -> Result<()> {
    open::that_detached(p).map_err(|e| MmError(format!("Couldn't open {}: {e}", p.display())))
}

pub fn open_url(url: &str) -> Result<()> {
    open::that_detached(url).map_err(|e| MmError(format!("Couldn't open {url}: {e}")))
}

/// Move a file, replacing the destination; falls back to copy+delete across drives.
pub fn move_file(src: &Path, dst: &Path) -> std::io::Result<()> {
    if let Some(parent) = dst.parent() {
        std::fs::create_dir_all(parent)?;
    }
    if dst.is_dir() && !dst.is_symlink() {
        std::fs::remove_dir_all(dst)?;
    } else if dst.exists() || dst.is_symlink() {
        std::fs::remove_file(dst)?;
    }
    match std::fs::rename(src, dst) {
        Ok(()) => Ok(()),
        Err(_) => {
            if src.is_dir() {
                copy_dir(src, dst)?;
                std::fs::remove_dir_all(src)
            } else {
                std::fs::copy(src, dst)?;
                std::fs::remove_file(src)
            }
        }
    }
}

pub fn copy_dir(src: &Path, dst: &Path) -> std::io::Result<()> {
    for e in walkdir::WalkDir::new(src).into_iter().flatten() {
        let rel = e.path().strip_prefix(src).unwrap();
        let t = dst.join(rel);
        if e.file_type().is_dir() {
            std::fs::create_dir_all(&t)?;
        } else if e.file_type().is_file() {
            if let Some(p) = t.parent() {
                std::fs::create_dir_all(p)?;
            }
            std::fs::copy(e.path(), &t)?;
        }
    }
    Ok(())
}

pub fn copy_file(src: &Path, dst: &Path) -> std::io::Result<()> {
    if let Some(parent) = dst.parent() {
        std::fs::create_dir_all(parent)?;
    }
    if dst.is_dir() && !dst.is_symlink() {
        std::fs::remove_dir_all(dst)?;
    }
    std::fs::copy(src, dst).map(|_| ())
}

/// Write JSON atomically (write a temp file, then rename).
pub fn write_json_atomic(path: &Path, value: &serde_json::Value) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, serde_json::to_string_pretty(value).unwrap_or_default())?;
    std::fs::rename(&tmp, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions() {
        assert_eq!(strip_version("SAIN-3.2.1-beta"), "SAIN");
        assert_eq!(strip_version("Cool Mod v1.0"), "Cool Mod");
        assert_eq!(guess_version("SAIN-3.2.1.zip"), "3.2.1");
        assert_eq!(guess_version("NoVersion.zip"), "");
        assert_eq!(clean_spt_version("4.1.6+abc"), "4.1.6");
        assert_eq!(clean_spt_version("1.0.0"), "");
    }

    #[test]
    fn configs() {
        assert!(is_config_file("user/mods/X/config/config.json"));
        assert!(is_config_file("BepInEx/config/com.x.cfg"));
        assert!(is_config_file("user/mods/X/config.json5"));
        assert!(!is_config_file("user/mods/X/package.json"));
        assert!(!is_config_file("user/mods/X/db/items.json"));
    }

    #[test]
    fn misc() {
        assert_eq!(norm_name("Looting Bots"), "lootingbots");
        assert_eq!(safe_folder_name("a/b:c"), "a_b_c");
        assert_eq!(human_size(541623), "528.9 KB");
        assert_eq!(human_count(1344515), "1.3M");
        assert_eq!(archive_stem(Path::new("x/Mod-1.0.tar.gz")), "Mod-1.0");
    }
}
