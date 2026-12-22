//! The mod manager: what's installed, installing/updating, enabling/disabling, add-ons, profiles.
//!
//! Keeps the same `<SPT>/CTMM/manifest.json` format as earlier versions (`<SPT>/CavanModManager/`), so both read each
//! other's data.

use crate::archive::extract_archive;
use crate::spt::SptInstall;
use crate::util::*;
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

const JUNK_NAMES: [&str; 3] = [".ds_store", "thumbs.db", "desktop.ini"];
const JUNK_DIRS: [&str; 1] = ["__macosx"];
const GENERIC_TOKENS: [&str; 15] = ["servermod", "server", "client", "clientmod", "mod", "mods", "plugin", "plugins",
    "spt", "bepinex", "core", "sptarkov", "aki", "dll", "main"];

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
#[serde(default)]
pub struct Mod {
    pub id: String,
    pub name: String,
    pub version: String,
    pub author: String,
    pub spt_version: String,
    pub description: String,
    pub enabled: bool,
    pub source: String, // "installed" (via this app) or "detected"
    pub archive: String,
    pub installed_at: String,
    pub files: Vec<String>, // relative to the SPT folder
    pub forge_id: u64,
    pub forge_url: String,
    pub forge_addon_id: u64,
    pub parent_id: String,      // add-ons: the installed mod this adds on to
    pub overrides: Vec<String>, // files of other mods this replaced (originals kept)
}

/// Metadata for a file that came from the Forge.
#[derive(Debug, Clone, Default)]
pub struct ForgeMeta {
    pub id: u64,
    pub addon_id: u64,
    pub parent_forge_id: u64,
    /// Add-ons: the main mod's name, to find it when it isn't linked to the Forge.
    pub parent_name: String,
    pub url: String,
    pub name: String,
    pub version: String,
    pub author: String,
    pub download_dir: Option<PathBuf>,
}

#[derive(Debug, Default)]
pub struct InstallPlan {
    pub source: PathBuf,
    pub name: String,
    pub version: String,
    pub author: String,
    pub spt_version: String,
    pub description: String,
    pub entries: Vec<(PathBuf, String)>, // (absolute source, destination relative to the SPT folder)
    pub warnings: Vec<String>,
    pub skipped: Vec<String>,
    pub overlapping: Vec<String>, // mods this looks like an update of
    pub addon_of: Vec<String>,    // mods this sits alongside (not replaced)
    pub existing_files: Vec<String>,
    pub temp_dir: Option<PathBuf>,
    pub download_dir: Option<PathBuf>,
    pub forge_id: u64,
    pub forge_url: String,
    pub forge_addon_id: u64,
    pub parent_forge_id: u64,
    pub parent_name: String,
    /// Add-ons: the installed main mod this belongs to (worked out by `finish_plan`).
    pub parent_id: String,
    pub auto_install: bool,
}

impl InstallPlan {
    pub fn dest_rels(&self) -> Vec<String> {
        self.entries.iter().map(|(_, d)| d.clone()).collect()
    }
    pub fn cleanup(&mut self) {
        for d in [self.temp_dir.take(), self.download_dir.take()].into_iter().flatten() {
            let _ = std::fs::remove_dir_all(d);
        }
    }
}

impl Drop for InstallPlan {
    fn drop(&mut self) {
        self.cleanup();
    }
}

pub struct ModManager {
    pub spt: SptInstall,
    pub log: LogFn,
    pub mods: Vec<Mod>,
    pub presets: BTreeMap<String, Vec<String>>,
    pub active_preset: String,
}

fn new_id() -> String {
    uuid::Uuid::new_v4().simple().to_string()[..12].to_string()
}

fn lower_set<'a>(it: impl IntoIterator<Item = &'a String>) -> HashSet<String> {
    it.into_iter().map(|s| s.to_lowercase()).collect()
}

fn sort_ci(v: &mut [String]) {
    v.sort_by_key(|s| s.to_lowercase());
}

fn read_package_json(p: &Path) -> HashMap<&'static str, String> {
    let mut out = HashMap::new();
    let Ok(txt) = std::fs::read_to_string(p) else { return out };
    let Ok(v) = serde_json::from_str::<serde_json::Value>(txt.trim_start_matches('\u{feff}')) else { return out };
    let s = |k: &str| v.get(k).map(|x| match x { serde_json::Value::String(s) => s.clone(), _ => String::new() }).unwrap_or_default();
    let author = match v.get("author") {
        Some(serde_json::Value::Object(o)) => o.get("name").and_then(|n| n.as_str()).unwrap_or("").to_string(),
        Some(serde_json::Value::String(s)) => s.clone(),
        _ => String::new(),
    };
    out.insert("name", s("name"));
    out.insert("version", s("version"));
    out.insert("author", author);
    let sv = s("sptVersion");
    out.insert("spt_version", if sv.is_empty() { s("akiVersion") } else { sv });
    out.insert("description", s("description"));
    out
}

/// [`ModManager::find_installed`] over any list of mods (e.g. a copy the UI keeps).
pub fn find_installed_in<'a>(mods: &'a [Mod], forge_id: u64, names: &[&str]) -> Option<&'a Mod> {
    if forge_id != 0 {
        if let Some(m) = mods.iter().find(|m| m.forge_id == forge_id) {
            return Some(m);
        }
    }
    for n in names {
        let key = norm_name(n);
        if key.is_empty() {
            continue;
        }
        if let Some(m) = mods.iter().find(|m| m.forge_id == 0 && m.forge_addon_id == 0 && norm_name(&m.name) == key) {
            return Some(m);
        }
    }
    None
}

/// Names SPT uses for its own files: SPT / AKI, and the Tushonka builds of SPT.
pub fn is_core_name(name: &str) -> bool {
    let l = name.to_lowercase();
    let stem = l.strip_suffix(".dll").unwrap_or(&l);
    let squashed: String = stem.chars().filter(|c| c.is_ascii_alphanumeric()).collect();
    matches!(stem, "spt" | "aki" | "sptarkov")
        || ["spt-", "aki-", "spt.", "aki."].iter().any(|p| l.starts_with(p))
        || squashed.starts_with("sptushonka") || squashed.starts_with("tushonka")
}

/// A plugin folder holding SPT's own client modules (`<x>-core.dll`, `<x>-custom.dll`,
/// `<x>-singleplayer.dll`, …), whatever the folder is called.
pub fn is_core_dir(dir: &Path) -> bool {
    const PARTS: [&str; 6] = ["core", "common", "custom", "singleplayer", "reflection", "debugging"];
    let Ok(rd) = std::fs::read_dir(dir) else { return false };
    let mut found: HashSet<&str> = HashSet::new();
    for e in rd.flatten() {
        let n = e.file_name().to_string_lossy().to_lowercase();
        let Some(stem) = n.strip_suffix(".dll") else { continue };
        for p in PARTS {
            if stem.ends_with(&format!("-{p}")) || stem.ends_with(&format!(".{p}")) {
                found.insert(p);
            }
        }
    }
    found.len() >= 3 && found.contains("core")
}

impl ModManager {
    pub fn new(game_dir: impl Into<PathBuf>, log: LogFn) -> Self {
        let mut m = ModManager { spt: SptInstall::new(game_dir), log, mods: vec![], presets: BTreeMap::new(),
            active_preset: String::new() };
        if let Some(msg) = m.spt.migrate_data_dir() {
            let level = if msg.starts_with("Couldn't") { Level::Warn } else { Level::Info };
            m.log(&msg, level);
        }
        m.load();
        m
    }

    fn log(&self, msg: &str, level: Level) {
        (self.log)(msg, level)
    }

    // ------------------------------------------------------------ paths
    pub fn root(&self) -> &Path { &self.spt.root }
    pub fn data_dir(&self) -> PathBuf { self.spt.data_dir() }
    pub fn manifest_path(&self) -> PathBuf { self.data_dir().join("manifest.json") }
    pub fn work_dir(&self) -> PathBuf { self.data_dir().join("tmp") }
    pub fn disabled_dir(&self) -> PathBuf { self.data_dir().join("disabled") }
    pub fn storage(&self, id: &str) -> PathBuf { self.disabled_dir().join(id) }
    pub fn ov_store(&self, id: &str) -> PathBuf { self.data_dir().join("overridden").join(id) }
    pub fn plugins_rel(&self) -> String { self.spt.rel(&self.spt.plugins_dir()) }
    pub fn patchers_rel(&self) -> String { self.spt.rel(&self.spt.patchers_dir()) }
    pub fn server_mods_rel(&self) -> String { self.spt.rel(&self.spt.server_mods_dir()) }

    pub fn clean_work_dir(&self) {
        let _ = std::fs::remove_dir_all(self.work_dir());
    }

    // ------------------------------------------------------------ manifest
    pub fn load(&mut self) {
        self.mods.clear();
        self.presets.clear();
        self.active_preset.clear();
        let txt = match std::fs::read_to_string(self.manifest_path()) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return,
            Err(e) => {
                self.log(&format!("Manifest unreadable ({e}); starting fresh."), Level::Warn);
                return;
            }
        };
        let v: serde_json::Value = match serde_json::from_str(&txt) {
            Ok(v) => v,
            Err(e) => {
                self.log(&format!("Manifest unreadable ({e}); starting fresh."), Level::Warn);
                return;
            }
        };
        if let Some(arr) = v.get("mods").and_then(|m| m.as_array()) {
            self.mods = arr.iter().filter_map(|m| serde_json::from_value(m.clone()).ok()).collect();
        }
        if let Some(obj) = v.get("presets").and_then(|p| p.as_object()) {
            for (k, ids) in obj {
                let ids: Vec<String> = ids.as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default();
                self.presets.insert(k.clone(), ids);
            }
        }
        let ap = v.get("active_preset").and_then(|a| a.as_str()).unwrap_or("").to_string();
        if self.presets.contains_key(&ap) {
            self.active_preset = ap;
        }
    }

    pub fn save(&self) {
        let data = serde_json::json!({
            "manager": APP_NAME,
            "manifest_version": 1,
            "mods": self.mods,
            "presets": self.presets,
            "active_preset": self.active_preset,
        });
        if let Err(e) = write_json_atomic(&self.manifest_path(), &data) {
            self.log(&format!("Couldn't save the mod list: {e}"), Level::Error);
        }
    }

    pub fn get(&self, id: &str) -> Option<&Mod> {
        self.mods.iter().find(|m| m.id == id)
    }
    fn get_mut(&mut self, id: &str) -> Option<&mut Mod> {
        self.mods.iter_mut().find(|m| m.id == id)
    }

    // ------------------------------------------------------------ classify
    pub fn kind(&self, m: &Mod) -> &'static str {
        let client = m.files.iter().any(|f| f.to_lowercase().starts_with("bepinex/"));
        let srv = self.spt.server_root_rel();
        let prefixes: Vec<String> = vec![self.server_mods_rel() + "/", "user/".into(), "spt/".into(),
            if srv.is_empty() { "user/".into() } else { srv + "/" }]
            .into_iter().map(|p| p.to_lowercase()).collect();
        let server = m.files.iter().any(|f| {
            let l = f.to_lowercase();
            prefixes.iter().any(|p| l.starts_with(p))
        });
        match (client, server) {
            (true, true) => "Client + Server",
            (true, false) => "Client",
            (false, true) => "Server",
            _ => "Other",
        }
    }

    /// The folder/file directly under plugins, patchers or server mods.
    pub fn top_entry(&self, rel: &str) -> String {
        let low = rel.to_lowercase();
        for base in [self.plugins_rel(), self.patchers_rel(), self.server_mods_rel()] {
            let b = base.to_lowercase() + "/";
            if low.starts_with(&b) {
                let rest = &rel[b.len()..];
                return format!("{base}/{}", rest.split('/').next().unwrap_or(""));
            }
        }
        rel.to_string()
    }

    pub fn current_path(&self, m: &Mod, rel: &str) -> PathBuf {
        if m.enabled { self.root().join(rel) } else { self.storage(&m.id).join(rel) }
    }

    /// lower-case file -> ids of the enabled mods that own it.
    fn owners(&self, exclude: Option<&str>) -> HashMap<String, Vec<String>> {
        let mut o: HashMap<String, Vec<String>> = HashMap::new();
        for m in &self.mods {
            if Some(m.id.as_str()) == exclude || !m.enabled {
                continue;
            }
            for f in &m.files {
                o.entry(f.to_lowercase()).or_default().push(m.id.clone());
            }
        }
        o
    }

    fn override_holder(&self, low_rel: &str, exclude: Option<&str>) -> Option<String> {
        self.mods.iter()
            .find(|m| Some(m.id.as_str()) != exclude && m.enabled && m.overrides.iter().any(|o| o.to_lowercase() == low_rel))
            .map(|m| m.id.clone())
    }

    /// The installed main mod of an add-on: by Forge id, else by name.
    fn find_parent(&self, forge_id: u64, name: &str) -> Option<String> {
        if forge_id != 0 {
            if let Some(m) = self.mods.iter().find(|m| m.forge_id == forge_id) {
                return Some(m.id.clone());
            }
        }
        let n = norm_name(name);
        if n.is_empty() {
            return None;
        }
        let short = norm_name(&crate::forge::short_name(name));
        self.mods.iter()
            .find(|m| m.forge_addon_id == 0 && m.parent_id.is_empty() && { let k = norm_name(&m.name); k == n || k == short })
            .map(|m| m.id.clone())
    }

    pub fn addons_of(&self, id: &str) -> Vec<&Mod> {
        self.mods.iter().filter(|m| m.parent_id == id).collect()
    }

    /// Part of SPT itself (its client plugins and patchers), not a mod. Covers SPT/AKI and builds
    /// released under the Tushonka name ("SPTushonka", "SP-Tushonka", …).
    pub fn is_core(name: &str) -> bool {
        is_core_name(name)
    }

    // ------------------------------------------------------------ scan
    /// Re-read the manifest, drop mods whose files vanished, detect manual installs.
    pub fn refresh(&mut self) {
        self.load();
        let mut changed = false;
        let mut kept = vec![];
        for mut m in std::mem::take(&mut self.mods) {
            let base = if m.enabled { self.root().to_path_buf() } else { self.storage(&m.id) };
            let existing: Vec<String> = m.files.iter().filter(|f| base.join(f).exists()).cloned().collect();
            if existing.is_empty() {
                self.log(&format!("'{}' is no longer on disk; removed from the list.", m.name), Level::Warn);
                changed = true;
                continue;
            }
            if existing.len() != m.files.len() {
                let keep = lower_set(&existing);
                m.overrides.retain(|o| keep.contains(&o.to_lowercase()));
                m.files = existing;
                changed = true;
            }
            kept.push(m);
        }
        self.mods = kept;
        if self.drop_core_entries() {
            changed = true;
        }

        let mut owned_tops: HashSet<String> = self.mods.iter().filter(|m| m.enabled)
            .flat_map(|m| m.files.iter().map(|f| self.top_entry(f).to_lowercase())).collect();
        let patchers = self.spt.patchers_dir();
        for (folder, server) in [(self.spt.plugins_dir(), false), (patchers.clone(), false), (self.spt.server_mods_dir(), true)] {
            let Ok(rd) = std::fs::read_dir(&folder) else { continue };
            let mut entries: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
            entries.sort_by_key(|p| file_name(p).to_lowercase());
            for entry in entries {
                let name = file_name(&entry);
                if JUNK_NAMES.contains(&name.to_lowercase().as_str()) || Self::is_core(&name) || (entry.is_dir() && is_core_dir(&entry)) {
                    continue;
                }
                if server && !entry.is_dir() {
                    continue; // e.g. order.json
                }
                if folder == patchers && ext_lower(&entry) != ".dll" && !entry.is_dir() {
                    continue;
                }
                let rel = self.spt.rel(&entry);
                if owned_tops.contains(&rel.to_lowercase()) {
                    continue;
                }
                if let Some(m) = self.make_detected(&entry) {
                    owned_tops.insert(rel.to_lowercase());
                    changed = true;
                    if let Some(pid) = self.find_partner(&m) {
                        self.attach(&pid, m.files);
                        continue;
                    }
                    self.log(&format!("Detected manually installed mod: {}", m.name), Level::Info);
                    self.mods.push(m);
                }
            }
        }
        if self.merge_split_duplicates() {
            changed = true;
        }
        if changed {
            self.save();
        }
    }

    /// Earlier versions could list SPT's own files as a detected mod (e.g. "SPTushonka"). Drop such
    /// entries — after putting their files back if they had been turned off.
    fn drop_core_entries(&mut self) -> bool {
        let core_ids: Vec<String> = self.mods.iter()
            .filter(|m| m.source == "detected" && m.forge_id == 0 && m.forge_addon_id == 0 && !m.files.is_empty())
            .filter(|m| m.files.iter().all(|f| {
                let top = self.top_entry(f);
                let name = top.rsplit('/').next().unwrap_or("");
                let top_path = self.current_path(m, &top);
                is_core_name(name) || (top_path.is_dir() && is_core_dir(&top_path))
            }))
            .map(|m| m.id.clone()).collect();
        let mut changed = false;
        for id in core_ids {
            let Some(m) = self.get(&id).cloned() else { continue };
            if !m.enabled {
                if let Err(e) = self.set_enabled(&id, true) {
                    self.log(&format!("Couldn't put SPT's own files ({}) back in place: {e}", m.name), Level::Error);
                    continue;
                }
            }
            self.mods.retain(|x| x.id != id);
            for ids in self.presets.values_mut() {
                ids.retain(|i| *i != id);
            }
            self.log(&format!("'{}' is part of SPT itself, not a mod — no longer listed.", m.name), Level::Info);
            changed = true;
        }
        changed
    }

    fn merge_split_duplicates(&mut self) -> bool {
        let mut merged = false;
        let detected: Vec<String> = self.mods.iter().filter(|m| m.source == "detected" && m.forge_id == 0).map(|m| m.id.clone()).collect();
        for (i, a) in detected.iter().enumerate() {
            for b in &detected[i + 1..] {
                let (Some(ma), Some(mb)) = (self.get(a), self.get(b)) else { continue };
                if ma.enabled != mb.enabled {
                    continue;
                }
                let na = norm_name(&ma.name);
                if na.is_empty() || na != norm_name(&mb.name) {
                    continue;
                }
                if !self.areas(ma).is_disjoint(&self.areas(mb)) {
                    continue;
                }
                let name = ma.name.clone();
                if self.merge_mods(&[a.clone(), b.clone()], Some(&name)).is_ok() {
                    merged = true;
                }
            }
        }
        merged
    }

    fn name_tokens(&self, m: &Mod) -> HashSet<String> {
        static DLL: OnceLock<Regex> = OnceLock::new();
        let dll = DLL.get_or_init(|| Regex::new(r"(?i)\.dll$").unwrap());
        let mut toks = HashSet::new();
        for f in &m.files {
            let top = self.top_entry(f);
            let base = top.rsplit('/').next().unwrap_or("").to_string();
            let base = dll.replace(&base, "").to_lowercase();
            for t in base.split(|c: char| !c.is_ascii_alphanumeric()) {
                if t.len() >= 3 && !GENERIC_TOKENS.contains(&t) {
                    toks.insert(t.to_string());
                }
            }
        }
        toks
    }

    /// Which install locations a mod uses: plugins, patchers, server, other.
    fn areas(&self, m: &Mod) -> HashSet<&'static str> {
        let pl = self.plugins_rel().to_lowercase() + "/";
        let pa = self.patchers_rel().to_lowercase() + "/";
        let sv = self.server_mods_rel().to_lowercase() + "/";
        m.files.iter().map(|f| {
            let l = f.to_lowercase();
            if l.starts_with(&pl) { "plugins" } else if l.starts_with(&pa) { "patchers" } else if l.starts_with(&sv) { "server" } else { "other" }
        }).collect()
    }

    /// The other part of a freshly detected mod (client/server, plugins/patchers) so they're one entry.
    fn find_partner(&self, new: &Mod) -> Option<String> {
        let mut new_areas = self.areas(new);
        new_areas.remove("other");
        let a = self.name_tokens(new);
        if new_areas.is_empty() || a.is_empty() {
            return None;
        }
        for m in &self.mods {
            let mut ma = self.areas(m);
            if !ma.is_disjoint(&new_areas) {
                continue;
            }
            ma.remove("other");
            if ma.is_empty() {
                continue;
            }
            let b = self.name_tokens(m);
            if !b.is_empty() && (a.is_subset(&b) || b.is_subset(&a)) {
                return Some(m.id.clone());
            }
        }
        None
    }

    fn attach(&mut self, id: &str, files: Vec<String>) {
        let Some(m) = self.get(id).cloned() else { return };
        if !m.enabled {
            let st = self.storage(id);
            for f in &files {
                let src = self.root().join(f);
                if src.exists() {
                    let _ = move_file(&src, &st.join(f));
                    if let Some(p) = src.parent() {
                        self.prune(p, None);
                    }
                }
            }
            self.log(&format!("Found another part of '{}' and disabled it too, to match.", m.name), Level::Warn);
        } else {
            self.log(&format!("Linked another part of '{}' ({} file{}).", m.name, files.len(), if files.len() == 1 { "" } else { "s" }), Level::Info);
        }
        let mm = self.get_mut(id).unwrap();
        let mut all: Vec<String> = mm.files.iter().cloned().chain(files).collect::<HashSet<_>>().into_iter().collect();
        sort_ci(&mut all);
        mm.files = all;
    }

    fn make_detected(&self, path: &Path) -> Option<Mod> {
        let files: Vec<String> = if path.is_dir() {
            walkdir::WalkDir::new(path).into_iter().flatten().filter(|e| e.file_type().is_file())
                .map(|e| self.spt.rel(e.path())).collect()
        } else {
            vec![self.spt.rel(path)]
        };
        if files.is_empty() {
            return None;
        }
        let name = if path.is_file() { path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default() } else { file_name(path) };
        let meta = if path.is_dir() { read_package_json(&path.join("package.json")) } else { HashMap::new() };
        let g = |k: &str| meta.get(k).cloned().unwrap_or_default();
        let mut files = files;
        sort_ci(&mut files);
        Some(Mod {
            id: new_id(),
            name: if g("name").is_empty() { strip_version(&name) } else { g("name") },
            version: if g("version").is_empty() { guess_version(&name) } else { g("version") },
            author: g("author"),
            spt_version: g("spt_version"),
            description: g("description"),
            enabled: true,
            source: "detected".into(),
            installed_at: now_iso(),
            files,
            ..Default::default()
        })
    }

    // ------------------------------------------------------------ enable / disable
    fn protected_dirs(&self) -> HashSet<String> {
        let s = &self.spt;
        let dirs = [s.root.clone(), s.bepinex_dir(), s.plugins_dir(), s.patchers_dir(), ci_child(&s.bepinex_dir(), "config"),
            s.server_root.clone(), ci_child(&s.server_root, "user"), s.server_mods_dir(), self.data_dir(), self.disabled_dir()];
        dirs.iter().map(|d| d.to_string_lossy().to_lowercase().trim_end_matches(['/', '\\']).to_string()).collect()
    }

    /// Remove now-empty folders upwards, but never the important SPT/BepInEx ones.
    fn prune(&self, start: &Path, stop: Option<&Path>) {
        let mut protected = self.protected_dirs();
        if let Some(s) = stop {
            protected.insert(s.to_string_lossy().to_lowercase().trim_end_matches(['/', '\\']).to_string());
        }
        let root_l = self.root().to_string_lossy().to_lowercase();
        let mut p = start.to_path_buf();
        loop {
            let pl = p.to_string_lossy().to_lowercase();
            if !pl.starts_with(&root_l) || protected.contains(pl.trim_end_matches(['/', '\\'])) {
                break;
            }
            if std::fs::remove_dir(&p).is_err() {
                break;
            }
            match p.parent() {
                Some(par) => p = par.to_path_buf(),
                None => break,
            }
        }
    }

    pub fn set_enabled(&mut self, id: &str, enabled: bool) -> Result<()> {
        let Some(m) = self.get(id).cloned() else { return err("That mod isn't installed any more.") };
        if m.enabled == enabled {
            return Ok(());
        }
        let others = self.owners(Some(id));
        let st = self.storage(id);
        let ovs = lower_set(&m.overrides);
        let ov = self.ov_store(id);
        if !enabled {
            for f in &m.files {
                let (src, dst) = (self.root().join(f), st.join(f));
                if !src.exists() {
                    continue;
                }
                let low = f.to_lowercase();
                if ovs.contains(&low) && others.contains_key(&low) && ov.join(f).is_file() {
                    copy_file(&src, &dst)?;           // keep our version for later
                    move_file(&ov.join(f), &src)?;    // and put the other mod's original back
                    continue;
                }
                if others.contains_key(&low) {      // shared with another enabled mod: keep it in place
                    copy_file(&src, &dst)?;
                } else {
                    move_file(&src, &dst)?;
                    if let Some(p) = src.parent() {
                        self.prune(p, None);
                    }
                }
            }
            self.log(&format!("Disabled {}", m.name), Level::Ok);
        } else {
            for f in &m.files {
                let (src, dst) = (st.join(f), ci_path(self.root(), f));
                if !src.exists() {
                    continue;
                }
                let low = f.to_lowercase();
                if ovs.contains(&low) && dst.is_file() && others.contains_key(&low) {
                    copy_file(&dst, &ov.join(f))?;    // remember the original again
                    move_file(&src, &dst)?;
                } else if dst.exists() && others.contains_key(&low) {
                    let _ = std::fs::remove_file(&src);
                } else {
                    move_file(&src, &dst)?;
                }
                if let Some(p) = src.parent() {
                    self.prune(p, st.parent());
                }
            }
            let _ = std::fs::remove_dir_all(&st);
            self.log(&format!("Enabled {}", m.name), Level::Ok);
        }
        self.get_mut(id).unwrap().enabled = enabled;
        self.save();
        Ok(())
    }

    pub fn uninstall(&mut self, id: &str, quiet: bool) -> Result<()> {
        let Some(m) = self.get(id).cloned() else { return Ok(()) };
        if m.enabled {
            let others = self.owners(Some(id));
            let ovs = lower_set(&m.overrides);
            for f in &m.files {
                let low = f.to_lowercase();
                let orig = self.ov_store(id).join(f);
                if ovs.contains(&low) && others.contains_key(&low) && orig.is_file() {
                    let _ = move_file(&orig, &self.root().join(f)); // give the other mod its file back
                    continue;
                }
                if others.contains_key(&low) {
                    continue;
                }
                let p = self.root().join(f);
                let r = if p.is_dir() && !p.is_symlink() { std::fs::remove_dir_all(&p) } else if p.exists() || p.is_symlink() { std::fs::remove_file(&p) } else { Ok(()) };
                if let Err(e) = r {
                    self.log(&format!("Could not delete {f}: {e}"), Level::Error);
                    continue;
                }
                if let Some(par) = p.parent() {
                    self.prune(par, None);
                }
            }
        } else {
            let _ = std::fs::remove_dir_all(self.storage(id));
        }
        let _ = std::fs::remove_dir_all(self.ov_store(id));
        for x in self.mods.iter_mut() {
            if x.parent_id == id {
                x.parent_id.clear(); // its add-ons become standalone entries
            }
        }
        self.mods.retain(|x| x.id != id);
        for ids in self.presets.values_mut() {
            ids.retain(|i| i != id);
        }
        self.save();
        if !quiet {
            self.log(&format!("Uninstalled {}", m.name), Level::Ok);
        }
        Ok(())
    }

    // ------------------------------------------------------------ install
    /// Extract (if needed) and work out where every file should go.
    pub fn prepare_install(&self, source: &Path, forge: Option<&ForgeMeta>) -> Result<InstallPlan> {
        if !source.exists() {
            return err(format!("File not found: {}", source.display()));
        }
        if source.is_dir() {
            if let (Ok(a), Ok(b)) = (source.canonicalize(), self.root().canonicalize()) {
                if a.starts_with(&b) {
                    return err("Please pick a folder outside your SPT install (e.g. the extracted mod in your Downloads folder).");
                }
            }
        }
        let mut plan = InstallPlan::default();
        plan.source = source.to_path_buf();
        plan.name = strip_version(&archive_stem(source));
        plan.version = guess_version(&file_name(source));
        if let Some(f) = forge {
            plan.download_dir = f.download_dir.clone();
        }
        if source.is_file() && ext_lower(source) == ".dll" {
            plan.name = strip_version(&source.file_stem().unwrap_or_default().to_string_lossy());
            plan.entries = vec![(source.to_path_buf(), format!("{}/{}", self.plugins_rel(), file_name(source)))];
        } else {
            let base = if source.is_dir() {
                source.to_path_buf()
            } else {
                // unpack on the game's drive: /tmp is RAM-backed on CachyOS and too small for big mods
                std::fs::create_dir_all(self.work_dir())?;
                let tmp = tempfile::Builder::new().prefix("extract_").tempdir_in(self.work_dir())?.keep();
                plan.temp_dir = Some(tmp.clone());
                let base = tmp.join("x");
                std::fs::create_dir_all(&base)?;
                self.log(&format!("Extracting {}...", file_name(source)), Level::Info);
                extract_archive(source, &base, &self.log)?;
                base
            };
            self.map_files(&mut plan, &base)?;
        }
        if let Some(f) = forge {
            plan.forge_id = f.id;
            plan.forge_addon_id = f.addon_id;
            plan.parent_forge_id = f.parent_forge_id;
            plan.parent_name = f.parent_name.clone();
            plan.forge_url = f.url.clone();
            if !f.name.is_empty() { plan.name = f.name.clone(); }
            if !f.version.is_empty() { plan.version = f.version.clone(); }
            if !f.author.is_empty() { plan.author = f.author.clone(); }
        }
        self.finish_plan(&mut plan)?;
        Ok(plan)
    }

    fn list_files(base: &Path) -> Vec<Vec<String>> {
        let mut out: Vec<Vec<String>> = walkdir::WalkDir::new(base).into_iter()
            .filter_entry(|e| !(e.file_type().is_dir() && JUNK_DIRS.contains(&e.file_name().to_string_lossy().to_lowercase().as_str())))
            .flatten()
            .filter(|e| e.file_type().is_file() && !JUNK_NAMES.contains(&e.file_name().to_string_lossy().to_lowercase().as_str()))
            .filter_map(|e| e.path().strip_prefix(base).ok().map(|r| r.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect()))
            .collect();
        out.sort();
        out
    }

    fn map_files(&self, plan: &mut InstallPlan, base: &Path) -> Result<()> {
        let files = Self::list_files(base);
        if files.is_empty() {
            return err("The archive is empty.");
        }
        let srv_root = self.spt.server_root_rel();
        let srv_mods = self.server_mods_rel();
        let plugins = self.plugins_rel();
        let src = |parts: &[String]| -> PathBuf { let mut p = base.to_path_buf(); for x in parts { p.push(x); } p };
        let join = |segs: &[&str]| -> String { segs.iter().filter(|s| !s.is_empty()).cloned().collect::<Vec<_>>().join("/") };
        let lowers = |f: &[String]| -> Vec<String> { f.iter().map(|s| s.to_lowercase()).collect() };

        // 1) Strong anchors: BepInEx/..., user/mods/..., SPT/user/..., SPT_Runtime/user/...
        let srv_name = if srv_root.is_empty() { String::new() } else { file_name(&self.spt.server_root).to_lowercase() };
        static SRL: OnceLock<Regex> = OnceLock::new();
        let srl = SRL.get_or_init(|| Regex::new(r"^(spt|sptarkov|server)[ _.-]?(runtime|server|data)?$|^spt[ _.-]").unwrap());
        let server_root_like = |n: &str| n == "spt" || (!srv_name.is_empty() && n == srv_name) || srl.is_match(n);
        let strong = |pl: &[String]| -> Option<(usize, &'static str)> {
            for i in 0..pl.len().saturating_sub(1) {
                let (s, nxt) = (pl[i].as_str(), pl[i + 1].as_str());
                if s == "bepinex" && matches!(nxt, "plugins" | "patchers" | "config" | "core" | "translations") {
                    return Some((i, "bepinex"));
                }
                if s == "user" && nxt == "mods" {
                    return Some((i, "user"));
                }
                if server_root_like(s) && matches!(nxt, "user" | "spt_data") && i + 2 < pl.len() {
                    return Some((i, "server_root"));
                }
            }
            None
        };
        let anchored: Vec<(&Vec<String>, Option<(usize, &str)>)> = files.iter().map(|f| (f, strong(&lowers(f)))).collect();
        if anchored.iter().any(|(_, a)| a.is_some()) {
            let (mut v4_style, mut v3_style) = (false, false);
            for (f, anc) in &anchored {
                let Some((i, kind)) = anc else { plan.skipped.push(f.join("/")); continue };
                let rest = &f[*i..];
                let rest_s: Vec<&str> = rest.iter().map(|s| s.as_str()).collect();
                let dest = match *kind {
                    "bepinex" => { let mut v = vec!["BepInEx"]; v.extend(&rest_s[1..]); join(&v) }
                    "user" => {
                        v3_style |= rest.last().map(|x| x.to_lowercase() == "package.json").unwrap_or(false);
                        let mut v = vec![srv_root.as_str()]; v.extend(&rest_s); join(&v)
                    }
                    _ => {
                        v4_style |= rest[0].to_lowercase() == "spt";
                        let mut v = vec![srv_root.as_str()]; v.extend(&rest_s[1..]); join(&v)
                    }
                };
                plan.entries.push((src(f), dest));
            }
            if v4_style && self.spt.layout == 3 {
                plan.warnings.push("This archive uses the SPT 4.x layout (SPT/user/mods) but your install looks like SPT 3.x. The mod may not be compatible.".into());
            }
            if v3_style && self.spt.layout == 4 {
                plan.warnings.push("This looks like an SPT 3.x server mod (package.json) but your install is SPT 4.x, which only loads C# server mods.".into());
            }
            Self::warn_skipped(plan);
            self.read_meta(plan);
            return Ok(());
        }

        // 2) Server mod (SPT 3.x style) identified by package.json
        let mut pkgs: Vec<&Vec<String>> = files.iter()
            .filter(|f| f.last().map(|x| x.to_lowercase() == "package.json").unwrap_or(false) && !lowers(f).contains(&"node_modules".to_string()))
            .collect();
        pkgs.sort_by_key(|f| f.len());
        let mut mod_dirs: Vec<Vec<String>> = vec![];
        for p in pkgs {
            let d = p[..p.len() - 1].to_vec();
            if !mod_dirs.iter().any(|m| d.len() >= m.len() && d[..m.len()] == m[..]) {
                mod_dirs.push(d);
            }
        }
        if !mod_dirs.is_empty() {
            let mut used: HashSet<Vec<String>> = HashSet::new();
            for d in &mod_dirs {
                let folder = if let Some(last) = d.last() {
                    safe_folder_name(last)
                } else {
                    let mut pj = d.clone();
                    pj.push("package.json".into());
                    let meta = read_package_json(&src(&pj));
                    let n = meta.get("name").cloned().unwrap_or_default();
                    safe_folder_name(if n.is_empty() { &plan.name } else { &n })
                };
                for f in &files {
                    if f.len() > d.len() && f[..d.len()] == d[..] && !used.contains(f) {
                        used.insert(f.clone());
                        let mut v: Vec<&str> = vec![srv_mods.as_str(), folder.as_str()];
                        v.extend(f[d.len()..].iter().map(|s| s.as_str()));
                        plan.entries.push((src(f), join(&v)));
                    }
                }
            }
            plan.skipped.extend(files.iter().filter(|f| !used.contains(*f)).map(|f| f.join("/")));
            if self.spt.layout == 4 {
                plan.warnings.push("This looks like an SPT 3.x server mod (package.json) but your install is SPT 4.x, which only loads C# server mods.".into());
            }
            plan.warnings.push("No BepInEx/ or user/mods/ folder in the archive — installed as a server mod based on its package.json. Please double-check.".into());
            self.read_meta(plan);
            return Ok(());
        }

        // 3) Weak anchors: a bare plugins/ or patchers/ folder
        for (anchor, target) in [("plugins", plugins.clone()), ("patchers", self.patchers_rel())] {
            let has = files.iter().any(|f| lowers(&f[..f.len() - 1]).iter().any(|p| p == anchor));
            if has {
                for f in &files {
                    let low = lowers(&f[..f.len() - 1]);
                    if let Some(i) = low.iter().position(|p| p == anchor) {
                        let mut v: Vec<&str> = vec![target.as_str()];
                        v.extend(f[i + 1..].iter().map(|s| s.as_str()));
                        plan.entries.push((src(f), join(&v)));
                    } else {
                        plan.skipped.push(f.join("/"));
                    }
                }
                plan.warnings.push(format!("Archive has a bare '{anchor}' folder — installed into {target}."));
                self.read_meta(plan);
                return Ok(());
            }
        }

        // 4) Loose DLLs: client (BepInEx) vs server (SPT 4.x C#), by peeking at the binary
        let dlls: Vec<&Vec<String>> = files.iter().filter(|f| f.last().map(|x| x.to_lowercase().ends_with(".dll")).unwrap_or(false)).collect();
        if dlls.is_empty() {
            return err("Couldn't figure out how to install this archive: it has no BepInEx/ or user/mods/ folder, no package.json and no .dll files.\n\nExtract it manually and check the mod's install instructions.");
        }
        let (mut server_hits, mut client_hits) = (0, 0);
        for f in &dlls {
            let Ok(blob) = std::fs::read(src(f)) else { continue };
            let blob = &blob[..blob.len().min(32 * 1024 * 1024)];
            if find_bytes(blob, b"SPTarkov.Server.Core").is_some() || find_bytes(blob, b"SPTarkov.DI").is_some() {
                server_hits += 1;
            } else if find_bytes(blob, b"BepInEx").is_some() {
                client_hits += 1;
            }
        }
        let is_server = server_hits > 0 && client_hits == 0;
        let mut common: Vec<String> = dlls[0][..dlls[0].len() - 1].to_vec();
        for f in &dlls[1..] {
            let parent = &f[..f.len() - 1];
            let mut n = 0;
            while n < common.len().min(parent.len()) && common[n].to_lowercase() == parent[n].to_lowercase() {
                n += 1;
            }
            common.truncate(n);
        }
        static DOC: OnceLock<Regex> = OnceLock::new();
        let doc = DOC.get_or_init(|| Regex::new(r"(?i)^(readme|license|licence|changelog|credits)|\.(md|txt|pdf|url|html?)$").unwrap());
        let (folder, inner): (String, Vec<&Vec<String>>) = if !common.is_empty() {
            plan.skipped.extend(files.iter().filter(|f| f.len() < common.len() || f[..common.len()] != common[..]).map(|f| f.join("/")));
            (safe_folder_name(&strip_version(common.last().unwrap())),
             files.iter().filter(|f| f.len() >= common.len() && f[..common.len()] == common[..]).collect())
        } else {
            plan.skipped.extend(files.iter().filter(|f| f.len() == 1 && doc.is_match(&f[0])).map(|f| f.join("/")));
            (safe_folder_name(&plan.name), files.iter().filter(|f| !(f.len() == 1 && doc.is_match(&f[0]))).collect())
        };
        let target = if is_server {
            if self.spt.layout == 3 {
                plan.warnings.push("These DLLs reference the SPT 4.x server, but your install looks like SPT 3.x. The mod probably won't load.".into());
            }
            join(&[&srv_mods, &folder])
        } else if !common.is_empty() {
            join(&[&plugins, &folder])
        } else {
            plugins.clone()
        };
        for f in inner {
            let mut v: Vec<&str> = vec![target.as_str()];
            v.extend(f[common.len()..].iter().map(|s| s.as_str()));
            plan.entries.push((src(f), join(&v)));
        }
        let kind = if is_server { "server mod (SPT 4.x)" } else { "BepInEx client plugin" };
        plan.warnings.push(format!("No BepInEx/ or user/mods/ folder in the archive — guessed it's a {kind} and will install into {target}. Please double-check."));
        self.read_meta(plan);
        Ok(())
    }

    fn warn_skipped(plan: &mut InstallPlan) {
        static DOC: OnceLock<Regex> = OnceLock::new();
        let doc = DOC.get_or_init(|| Regex::new(r"(?i)(^|/)(readme|license|licence|changelog|credits)[^/]*$|\.(md|txt|pdf|url|html?|png|jpe?g|gif|webp)$").unwrap());
        let real: Vec<&String> = plan.skipped.iter().filter(|f| !doc.is_match(f)).collect();
        if real.is_empty() {
            return;
        }
        let mut tops: Vec<String> = real.iter().map(|f| {
            let first = f.split('/').next().unwrap_or("");
            if f.contains('/') { format!("{first}/") } else { first.to_string() }
        }).collect::<HashSet<_>>().into_iter().collect();
        tops.sort();
        let more = if tops.len() > 6 { " …" } else { "" };
        plan.warnings.push(format!("{} file(s) are in folders the manager doesn't recognise and will NOT be installed: {}{more}. Check the mod's install instructions.",
            real.len(), tops.iter().take(6).cloned().collect::<Vec<_>>().join(", ")));
    }

    fn read_meta(&self, plan: &mut InstallPlan) {
        let srv = self.server_mods_rel().to_lowercase() + "/";
        let depth = srv.matches('/').count() + 1;
        let found = plan.entries.iter().find(|(_, d)| {
            let dl = d.to_lowercase();
            dl.starts_with(&srv) && dl.matches('/').count() == depth && dl.ends_with("/package.json")
        }).map(|(s, _)| s.clone());
        if let Some(s) = found {
            let meta = read_package_json(&s);
            let g = |k: &str| meta.get(k).cloned().unwrap_or_default();
            if !g("name").is_empty() { plan.name = g("name"); }
            if !g("version").is_empty() { plan.version = g("version"); }
            plan.author = g("author");
            plan.spt_version = g("spt_version");
            plan.description = g("description");
        }
    }

    pub fn finish_plan(&self, plan: &mut InstallPlan) -> Result<()> {
        if plan.entries.is_empty() {
            return err("Nothing to install: no files in the archive map to an SPT folder.");
        }
        let mut seen = HashSet::new();
        let mut resolved = vec![];
        for (s, d) in std::mem::take(&mut plan.entries) {
            let actual = self.spt.rel(&ci_path(self.root(), &d));
            if seen.insert(actual.to_lowercase()) {
                resolved.push((s, actual));
            }
        }
        plan.entries = resolved;
        plan.existing_files = plan.dest_rels().into_iter().filter(|d| self.root().join(d).exists()).collect();

        let tops: HashSet<String> = plan.dest_rels().iter().map(|d| self.top_entry(d).to_lowercase())
            .filter(|t| !t.starts_with("bepinex/config/")).collect();
        let dests: HashSet<String> = plan.dest_rels().iter().map(|d| d.to_lowercase()).collect();
        let name_n = norm_name(&plan.name);
        let parent = self.find_parent(plan.parent_forge_id, &plan.parent_name);
        plan.parent_id = parent.clone().unwrap_or_default();
        plan.overlapping.clear();
        plan.addon_of.clear();
        for m in &self.mods {
            if Some(&m.id) == parent.as_ref() {
                plan.addon_of.push(m.id.clone()); // a Forge add-on never replaces the mod it belongs to
                continue;
            }
            let mfiles = lower_set(&m.files);
            let same_id = (plan.forge_id != 0 && m.forge_id == plan.forge_id) || (plan.forge_addon_id != 0 && m.forge_addon_id == plan.forge_addon_id);
            let same_name = !name_n.is_empty() && norm_name(&m.name) == name_n;
            let mtops: HashSet<String> = m.files.iter().map(|f| self.top_entry(f).to_lowercase()).collect();
            let shares = !tops.is_disjoint(&mtops) || !dests.is_disjoint(&mfiles);
            if same_id || (same_name && !(plan.forge_addon_id != 0 && m.forge_id != 0)) {
                plan.overlapping.push(m.id.clone());
            } else if shares && m.parent_id.is_empty() && plan.forge_addon_id == 0 && Self::brings_core_files(m, &dests) {
                plan.overlapping.push(m.id.clone()); // a new version of that mod
            } else if shares {
                plan.addon_of.push(m.id.clone()); // sits next to it (an add-on / preset): keep it
            }
        }
        Ok(())
    }

    /// Does an archive bring most of this mod's "identity" files (DLLs / package.json)?
    fn brings_core_files(m: &Mod, dests: &HashSet<String>) -> bool {
        let core: Vec<String> = m.files.iter().map(|f| f.to_lowercase())
            .filter(|f| f.ends_with(".dll") || f.ends_with(".exe") || f.rsplit('/').next() == Some("package.json")).collect();
        if !core.is_empty() {
            return core.iter().filter(|f| dests.contains(*f)).count() * 2 >= core.len();
        }
        let all: Vec<String> = m.files.iter().map(|f| f.to_lowercase()).collect();
        !all.is_empty() && all.iter().filter(|f| dests.contains(*f)).count() * 2 >= all.len()
    }

    pub fn execute_install(&mut self, plan: &mut InstallPlan, name: Option<&str>, replace_ids: &[String], keep_configs: bool) -> Result<Mod> {
        let mut backups: HashMap<String, Vec<u8>> = HashMap::new();
        let mut replaced_versions = vec![];
        let mut in_presets: HashSet<String> = HashSet::new();
        for mid in replace_ids {
            let Some(m) = self.get(mid).cloned() else { continue };
            if keep_configs {
                for f in &m.files {
                    if is_config_file(f) {
                        let p = match self.override_holder(&f.to_lowercase(), Some(mid)) {
                            Some(h) => self.ov_store(&h).join(f),
                            None => self.current_path(&m, f),
                        };
                        if let Ok(md) = std::fs::metadata(&p) {
                            if md.is_file() && md.len() < 8 * 1024 * 1024 {
                                if let Ok(b) = std::fs::read(&p) {
                                    backups.insert(f.to_lowercase(), b);
                                }
                            }
                        }
                    }
                }
            }
            replaced_versions.push(format!("{} {}", m.name, m.version).trim().to_string());
            for (k, ids) in &self.presets {
                if ids.contains(mid) {
                    in_presets.insert(k.clone());
                }
            }
            self.uninstall(mid, true)?;
        }

        let mod_id = new_id();
        let owners = self.owners(None);
        let mut overrides = vec![];
        let mut written: Vec<String> = vec![];
        let mut preserved = 0;
        let tmp_root = plan.temp_dir.as_ref().and_then(|t| t.canonicalize().ok());
        let from_temp = |s: &Path| tmp_root.as_ref().map(|t| s.canonicalize().map(|c| c.starts_with(t)).unwrap_or(false)).unwrap_or(false);
        let entries = plan.entries.clone();
        for (s, d) in &entries {
            let dst = ci_path(self.root(), d);
            let rel = self.spt.rel(&dst);
            let low = rel.to_lowercase();
            let other_owned = owners.contains_key(&low);
            if let Some(holder) = self.override_holder(&low, None) {
                // an add-on replaces this file: its version stays; this one becomes what's restored later
                if keep_configs && is_config_file(&rel) && backups.contains_key(&low) {
                    preserved += 1;
                } else {
                    let keep = self.ov_store(&holder).join(&rel);
                    if from_temp(s) { move_file(s, &keep)? } else { copy_file(s, &keep)? }
                }
                written.push(rel);
                continue;
            }
            if keep_configs && is_config_file(&rel) {
                if let Some(b) = backups.get(&low) {  // updating: keep the user's config
                    if let Some(p) = dst.parent() { std::fs::create_dir_all(p)?; }
                    std::fs::write(&dst, b)?;
                    written.push(rel);
                    preserved += 1;
                    continue;
                }
                if dst.is_file() && !other_owned {  // a config nobody else owns (e.g. made by the game)
                    written.push(rel);
                    preserved += 1;
                    continue;
                }
            }
            if other_owned && dst.is_file() {
                // overwriting another mod's file (add-ons/presets do this): keep the original
                copy_file(&dst, &self.ov_store(&mod_id).join(&rel))?;
                overrides.push(rel.clone());
            }
            if from_temp(s) { move_file(s, &dst)? } else { copy_file(s, &dst)? }
            written.push(rel);
        }

        let parent_id = if !plan.parent_id.is_empty() && plan.addon_of.contains(&plan.parent_id) && self.get(&plan.parent_id).is_some() {
            plan.parent_id.clone()
        } else if plan.addon_of.is_empty() {
            String::new()
        } else {
            plan.addon_of.iter()
                .find(|i| plan.parent_forge_id != 0 && self.get(i).map(|m| m.forge_id == plan.parent_forge_id).unwrap_or(false))
                .or_else(|| plan.addon_of.iter().find(|i| self.get(i).is_some()))
                .cloned().unwrap_or_default()
        };
        let mut files: Vec<String> = written.iter().cloned().collect::<HashSet<_>>().into_iter().collect();
        sort_ci(&mut files);
        let mut overrides: Vec<String> = overrides.into_iter().collect::<HashSet<_>>().into_iter().collect();
        sort_ci(&mut overrides);
        let nm = name.map(|n| n.trim()).filter(|n| !n.is_empty()).map(String::from).unwrap_or_else(|| plan.name.clone());
        let m = Mod {
            id: mod_id.clone(),
            name: nm,
            version: plan.version.clone(),
            author: plan.author.clone(),
            spt_version: plan.spt_version.clone(),
            description: plan.description.clone(),
            enabled: true,
            source: "installed".into(),
            archive: file_name(&plan.source),
            installed_at: now_iso(),
            files,
            forge_id: plan.forge_id,
            forge_url: plan.forge_url.clone(),
            forge_addon_id: plan.forge_addon_id,
            parent_id: parent_id.clone(),
            overrides: overrides.clone(),
        };
        // found the main mod by name: remember its Forge id too (for updates and mod lists)
        if plan.parent_forge_id != 0 && !parent_id.is_empty() && !self.mods.iter().any(|x| x.forge_id == plan.parent_forge_id) {
            if let Some(p) = self.get_mut(&parent_id) {
                if p.forge_id == 0 && p.forge_addon_id == 0 {
                    p.forge_id = plan.parent_forge_id;
                }
            }
        }
        self.mods.push(m.clone());
        for k in in_presets {
            if let Some(ids) = self.presets.get_mut(&k) {
                if !ids.contains(&mod_id) {
                    ids.push(mod_id.clone());
                }
            }
        }
        self.save();
        let verb = if replaced_versions.is_empty() { "Installed" } else { "Updated" };
        let extra = if replaced_versions.is_empty() { String::new() } else { format!(" (replaced {})", replaced_versions.join(", ")) };
        let n = written.len();
        self.log(&format!("{verb} {} {}{extra} — {n} file{}.", m.name, m.version, if n == 1 { "" } else { "s" }).replace("  ", " "), Level::Ok);
        if preserved > 0 {
            self.log(&format!("Kept {preserved} existing config file(s) for {}.", m.name), Level::Info);
        }
        if !parent_id.is_empty() {
            let pn = self.get(&parent_id).map(|p| p.name.clone()).unwrap_or_default();
            let tail = if overrides.is_empty() { ".".to_string() } else { format!(" ({} of its files replaced; originals kept).", overrides.len()) };
            self.log(&format!("{} was added alongside {pn}, which stays installed{tail}", m.name), Level::Info);
        }
        Ok(m)
    }

    // ------------------------------------------------------------ profiles
    pub fn save_preset(&mut self, name: &str, quiet: bool) {
        let ids: Vec<String> = self.mods.iter().filter(|m| m.enabled).map(|m| m.id.clone()).collect();
        let n = ids.len();
        self.presets.insert(name.to_string(), ids);
        self.active_preset = name.to_string();
        self.save();
        if !quiet {
            self.log(&format!("Saved profile '{name}' ({n} enabled mods)."), Level::Ok);
        }
    }

    /// (ids that would be enabled, ids that would be disabled) by switching to `name`.
    pub fn preset_changes(&self, name: &str) -> (Vec<String>, Vec<String>) {
        let ids: HashSet<&String> = self.presets.get(name).map(|v| v.iter().collect()).unwrap_or_default();
        let on = self.mods.iter().filter(|m| !m.enabled && ids.contains(&m.id)).map(|m| m.id.clone()).collect();
        let off = self.mods.iter().filter(|m| m.enabled && !ids.contains(&m.id)).map(|m| m.id.clone()).collect();
        (on, off)
    }

    pub fn preset_dirty(&self) -> bool {
        if self.active_preset.is_empty() {
            return false;
        }
        let (on, off) = self.preset_changes(&self.active_preset);
        !on.is_empty() || !off.is_empty()
    }

    pub fn apply_preset(&mut self, name: &str) -> Result<(usize, usize)> {
        if !self.presets.contains_key(name) {
            return err(format!("There's no profile called '{name}'."));
        }
        let (on, off) = self.preset_changes(name);
        for id in &off { self.set_enabled(id, false)?; }  // disable first so shared files stay right
        for id in &on { self.set_enabled(id, true)?; }
        self.active_preset = name.to_string();
        self.save();
        self.log(&format!("Switched to profile '{name}' (enabled {}, disabled {}).", on.len(), off.len()), Level::Ok);
        Ok((on.len(), off.len()))
    }

    pub fn rename_preset(&mut self, old: &str, new: &str) -> Result<()> {
        if !self.presets.contains_key(old) {
            return Ok(());
        }
        if new != old && self.presets.contains_key(new) {
            return err(format!("A profile called '{new}' already exists."));
        }
        if let Some(v) = self.presets.remove(old) {
            self.presets.insert(new.to_string(), v);
        }
        if self.active_preset == old {
            self.active_preset = new.to_string();
        }
        self.save();
        Ok(())
    }

    pub fn delete_preset(&mut self, name: &str) {
        self.presets.remove(name);
        if self.active_preset == name {
            self.active_preset.clear();
        }
        self.save();
    }

    // ------------------------------------------------------------ combine
    /// Combine several entries into one mod (e.g. a manual install split into two entries).
    pub fn merge_mods(&mut self, ids: &[String], name: Option<&str>) -> Result<Mod> {
        let mut mods: Vec<Mod> = ids.iter().filter_map(|i| self.get(i).cloned()).collect();
        if mods.len() < 2 {
            return err("Select at least two mods to combine.");
        }
        mods.sort_by_key(|m| (m.forge_id == 0, m.source != "installed", std::cmp::Reverse(m.files.len())));
        let target_id = mods[0].id.clone();
        let others: Vec<Mod> = mods[1..].to_vec();
        if mods.iter().any(|m| m.enabled) {
            for m in &mods {
                if !m.enabled {
                    self.set_enabled(&m.id, true)?;
                }
            }
        } else {
            let dst_root = self.storage(&target_id);
            for m in &others {
                let src_root = self.storage(&m.id);
                for f in &m.files {
                    let s = src_root.join(f);
                    if s.exists() {
                        move_file(&s, &dst_root.join(f))?;
                    }
                }
                let _ = std::fs::remove_dir_all(src_root);
            }
        }
        let mut target = self.get(&target_id).cloned().unwrap();
        let mut files: HashSet<String> = target.files.iter().cloned().collect();
        let mut ovs: HashSet<String> = target.overrides.iter().cloned().collect();
        for m in &others {
            files.extend(m.files.iter().cloned());
            ovs.extend(m.overrides.iter().cloned());
            for o in &m.overrides {
                let s = self.ov_store(&m.id).join(o);
                if s.is_file() {
                    let _ = move_file(&s, &self.ov_store(&target_id).join(o));
                }
            }
            let _ = std::fs::remove_dir_all(self.ov_store(&m.id));
            if target.version.is_empty() { target.version = m.version.clone(); }
            if target.author.is_empty() { target.author = m.author.clone(); }
            if target.spt_version.is_empty() { target.spt_version = m.spt_version.clone(); }
            if target.description.is_empty() { target.description = m.description.clone(); }
            if target.forge_url.is_empty() { target.forge_url = m.forge_url.clone(); }
            if target.archive.is_empty() { target.archive = m.archive.clone(); }
            if target.forge_id == 0 && m.forge_id != 0 { target.forge_id = m.forge_id; }
            if m.source == "installed" { target.source = "installed".into(); }
        }
        let mut fv: Vec<String> = files.into_iter().collect();
        sort_ci(&mut fv);
        target.files = fv;
        let mut ov: Vec<String> = ovs.into_iter().collect();
        sort_ci(&mut ov);
        target.overrides = ov;
        if let Some(n) = name.map(str::trim).filter(|n| !n.is_empty()) {
            target.name = n.to_string();
        }
        target.enabled = self.get(&target_id).map(|m| m.enabled).unwrap_or(target.enabled);
        let drop: HashSet<String> = others.iter().map(|m| m.id.clone()).collect();
        if drop.contains(&target.parent_id) || target.parent_id == target.id {
            target.parent_id.clear();
        }
        for m in self.mods.iter_mut() {
            if drop.contains(&m.parent_id) {
                m.parent_id = target_id.clone();
            }
        }
        self.mods.retain(|m| !drop.contains(&m.id));
        if let Some(t) = self.get_mut(&target_id) {
            *t = target.clone();
        }
        for ids in self.presets.values_mut() {
            if ids.iter().any(|i| drop.contains(i) || *i == target_id) {
                ids.retain(|i| !drop.contains(i) && *i != target_id);
                ids.push(target_id.clone());
            }
        }
        self.save();
        self.log(&format!("Combined {} entries into '{}' ({} files).", mods.len(), target.name, target.files.len()), Level::Ok);
        Ok(target)
    }

    /// The installed mod for a Forge mod: by Forge id, else by name — only among mods not linked to
    /// anything yet; the first (full) name beats later ones (shortened names).
    pub fn find_installed(&self, forge_id: u64, names: &[&str]) -> Option<&Mod> {
        find_installed_in(&self.mods, forge_id, names)
    }

    pub fn rename(&mut self, id: &str, name: &str) {
        if let Some(m) = self.get_mut(id) {
            m.name = name.trim().to_string();
        }
        self.save();
    }

    pub fn link_forge(&mut self, id: &str, forge_id: u64, url: &str) {
        if let Some(m) = self.get_mut(id) {
            if m.forge_id == 0 {
                m.forge_id = forge_id;
                m.forge_url = url.to_string();
            }
        }
    }

    // ------------------------------------------------------------ sharing
    pub fn list_entry(&self, m: &Mod) -> serde_json::Value {
        let parent = if m.parent_id.is_empty() { None } else { self.get(&m.parent_id) };
        let mut e = serde_json::json!({
            "name": m.name, "version": m.version,
            "type": if m.parent_id.is_empty() { self.kind(m) } else { "Add-on" },
            "archive": m.archive,
        });
        let o = e.as_object_mut().unwrap();
        if m.forge_id != 0 { o.insert("forge_id".into(), m.forge_id.into()); }
        if m.forge_addon_id != 0 { o.insert("forge_addon_id".into(), m.forge_addon_id.into()); }
        if !m.forge_url.is_empty() { o.insert("forge_url".into(), m.forge_url.clone().into()); }
        if let Some(p) = parent {
            o.insert("parent".into(), p.name.clone().into());
            if p.forge_id != 0 { o.insert("parent_forge_id".into(), p.forge_id.into()); }
        }
        e
    }

    /// Write a shareable mod list (names, versions, Forge links).
    pub fn export_preset(&self, name: &str, path: &Path) -> Result<PathBuf> {
        let ids: Vec<String> = if name.is_empty() {
            self.mods.iter().filter(|m| m.enabled).map(|m| m.id.clone()).collect()
        } else {
            self.presets.get(name).cloned().unwrap_or_default()
        };
        let mut mods: Vec<&Mod> = ids.iter().filter_map(|i| self.get(i)).collect();
        mods.sort_by_key(|m| (!m.parent_id.is_empty(), m.name.to_lowercase()));
        let data = serde_json::json!({
            "format": "cavan-spt-modlist",
            "format_version": 2,
            "name": if name.is_empty() { "My mods" } else { name },
            "spt_version": self.spt.spt_version(),
            "exported": now_iso(),
            "exported_with": format!("{APP_NAME} {APP_VERSION}"),
            "mods": mods.iter().map(|m| self.list_entry(m)).collect::<Vec<_>>(),
        });
        std::fs::write(path, serde_json::to_string_pretty(&data).unwrap_or_default())?;
        self.log(&format!("Exported profile '{}' to {}", data["name"].as_str().unwrap_or(""), path.display()), Level::Ok);
        Ok(path.to_path_buf())
    }

    pub fn backup_profiles(&self) -> Result<PathBuf> {
        let src = self.spt.profiles_dir();
        let has_any = std::fs::read_dir(&src).map(|mut r| r.next().is_some()).unwrap_or(false);
        if !has_any {
            return err(format!("No profiles found in {}", src.display()));
        }
        let out_dir = self.data_dir().join("backups");
        std::fs::create_dir_all(&out_dir)?;
        let out = out_dir.join(format!("profiles_{}.zip", chrono::Local::now().format("%Y-%m-%d_%H-%M-%S")));
        let f = std::fs::File::create(&out)?;
        let mut zw = zip::ZipWriter::new(f);
        let parent = src.parent().unwrap_or(&src).to_path_buf();
        for e in walkdir::WalkDir::new(&src).into_iter().flatten().filter(|e| e.file_type().is_file()) {
            let name = rel_of(&parent, e.path()).unwrap_or_default();
            zw.start_file(name, zip::write::SimpleFileOptions::default()).map_err(|e| MmError(e.to_string()))?;
            let mut fin = std::fs::File::open(e.path())?;
            std::io::copy(&mut fin, &mut zw)?;
        }
        zw.finish().map_err(|e| MmError(e.to_string()))?;
        self.log(&format!("Backed up profiles to {}", out.display()), Level::Ok);
        Ok(out)
    }

    pub fn mod_list_text(&self) -> String {
        let mut lines = vec![format!("{APP_NAME} — mod list"), format!("SPT {}", {
            let v = self.spt.spt_version();
            if v.is_empty() { "?".to_string() } else { v }
        }), String::new()];
        let mut mods: Vec<&Mod> = self.mods.iter().collect();
        mods.sort_by_key(|m| m.name.to_lowercase());
        for m in mods {
            let ver = if m.version.is_empty() { String::new() } else { format!(" v{}", m.version) };
            let state = if m.enabled { "" } else { " [disabled]" };
            lines.push(format!("- {}{ver} ({}){state}", m.name, self.kind(m)));
        }
        lines.join("\n")
    }
}
