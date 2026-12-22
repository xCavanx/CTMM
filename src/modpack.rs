//! Mod packs: a .zip laid out like an SPT folder (unzip it into another SPT folder) plus a manifest
//! so the manager can restore every mod as its own entry with versions, on/off state and profiles.
//!
//!   BepInEx/…                    client mods and their settings
//!   SPT_Runtime/user/mods/…      server mods (or SPT/user/mods/…, or user/mods/…)
//!   _disabled/…                  mods that were switched off
//!   README.txt, cavan-modpack.json (file names kept from earlier versions, so old and new read each other's packs)
//!
//! Format 1 packs (mods/<key>/game|server/…) made by older versions can still be imported.

use crate::manager::{InstallPlan, ModManager};
use crate::util::*;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

pub const MANIFEST: &str = "cavan-modpack.json";
pub const FORMAT: &str = "cavan-spt-modpack";
pub const FORMAT_VERSION: u64 = 2;
pub const DISABLED_DIR: &str = "_disabled";
const STORE_EXTS: [&str; 16] = [".bundle", ".zip", ".7z", ".rar", ".png", ".jpg", ".jpeg", ".dds", ".ogg", ".wav", ".mp3",
    ".mp4", ".webm", ".gz", ".assets", ".resource"];

fn safe_parts(path: &str) -> Option<Vec<String>> {
    let parts: Vec<String> = path.replace('\\', "/").split('/').map(String::from).collect();
    if parts.is_empty() || parts.iter().any(|p| p.is_empty() || p == "..") || parts[0].contains(':') {
        return None;
    }
    Some(parts)
}

/// SPT-relative path on this install -> path inside a pack.
fn zip_name(mgr: &ModManager, rel: &str, server_folder: &str, disabled: bool) -> String {
    let srv = mgr.spt.server_root_rel();
    let low = rel.to_lowercase();
    let mut out = rel.to_string();
    if !srv.is_empty() && low.starts_with(&(srv.to_lowercase() + "/")) {
        let rest = &rel[srv.len() + 1..];
        out = if server_folder.is_empty() { rest.to_string() } else { format!("{server_folder}/{rest}") };
    } else if srv.is_empty() && low.starts_with("user/") && !server_folder.is_empty() {
        out = format!("{server_folder}/{rel}");
    }
    if disabled { format!("{DISABLED_DIR}/{out}") } else { out }
}

/// Path inside a (format 2) pack -> SPT-relative path on THIS install.
fn dest_from_zip(mgr: &ModManager, name: &str, src_server: &str) -> Option<String> {
    let mut parts = safe_parts(name)?;
    if parts[0] == DISABLED_DIR {
        parts.remove(0);
        if parts.is_empty() {
            return None;
        }
    }
    let rel = parts.join("/");
    let low = rel.to_lowercase();
    let dst = mgr.spt.server_root_rel();
    let rest = if !src_server.is_empty() && low.starts_with(&(src_server.to_lowercase() + "/")) {
        rel[src_server.len() + 1..].to_string()
    } else if src_server.is_empty() && low.starts_with("user/") {
        rel.clone()
    } else {
        return Some(rel); // BepInEx/… and anything else game-relative
    };
    Some(if dst.is_empty() { rest } else { format!("{dst}/{rest}") })
}

/// Format 1: 'game/…' / 'server/…' -> SPT-relative path.
fn unpacked_v1(mgr: &ModManager, packed: &str) -> Option<String> {
    let parts = safe_parts(packed)?;
    if parts.len() < 2 {
        return None;
    }
    let rest = parts[1..].join("/");
    match parts[0].as_str() {
        "game" => Some(rest),
        "server" => {
            let srv = mgr.spt.server_root_rel();
            Some(if srv.is_empty() { rest } else { format!("{srv}/{rest}") })
        }
        _ => None,
    }
}

/// Mod settings in BepInEx/config (not BepInEx's own BepInEx.cfg).
pub fn config_files(mgr: &ModManager) -> Vec<String> {
    let cfg = mgr.spt.bepinex_dir().join("config");
    let mut v: Vec<String> = walkdir::WalkDir::new(&cfg).into_iter().flatten()
        .filter(|e| e.file_type().is_file() && !e.file_name().to_string_lossy().eq_ignore_ascii_case("bepinex.cfg"))
        .map(|e| mgr.spt.rel(e.path())).collect();
    v.sort_by_key(|s| s.to_lowercase());
    v
}

/// (bytes, files) a pack of these mods would contain before compression.
pub fn pack_size(mgr: &ModManager, ids: &[String]) -> (u64, usize) {
    let (mut total, mut count) = (0, 0);
    for id in ids {
        if let Some(m) = mgr.get(id) {
            for f in &m.files {
                if let Ok(md) = std::fs::metadata(mgr.current_path(m, f)) {
                    total += md.len();
                    count += 1;
                }
            }
        }
    }
    (total, count)
}

pub struct ExportOptions {
    pub title: String,
    pub include_profiles: bool,
    pub include_configs: bool,
    /// Server folder name inside the zip ("SPT_Runtime", "SPT", "" = user/mods at the top); None = same as this install.
    pub server_folder: Option<String>,
}

pub fn export_modpack(mgr: &ModManager, ids: &[String], out: &Path, opts: &ExportOptions,
                      progress: &dyn Fn(u64, u64), cancel: &Arc<AtomicBool>) -> Result<PathBuf> {
    let mut mods: Vec<&crate::manager::Mod> = ids.iter().filter_map(|i| mgr.get(i)).collect();
    if mods.is_empty() {
        return err("There are no mods to put in the pack.");
    }
    let ids_in: HashSet<&String> = mods.iter().map(|m| &m.id).collect();
    mods.sort_by_key(|m| !m.parent_id.is_empty() && ids_in.contains(&m.parent_id)); // main mods first
    let mut out = out.to_path_buf();
    if ext_lower(&out) != ".zip" {
        out = PathBuf::from(format!("{}.zip", out.display()));
    }
    if let Some(p) = out.parent() {
        std::fs::create_dir_all(p)?;
    }
    let srv_out = opts.server_folder.clone().unwrap_or_else(|| mgr.spt.server_root_rel()).trim_matches(['/', '\\', ' ']).to_string();
    if !srv_out.is_empty() && safe_parts(&srv_out).is_none() {
        return err(format!("'{srv_out}' isn't a usable folder name."));
    }
    let cfgs = if opts.include_configs { config_files(mgr) } else { vec![] };
    let mut total = pack_size(mgr, &mods.iter().map(|m| m.id.clone()).collect::<Vec<_>>()).0;
    total += cfgs.iter().filter_map(|c| std::fs::metadata(mgr.root().join(c)).ok()).map(|m| m.len()).sum::<u64>();
    if let Some(free) = crate::forge::free_space(out.parent().unwrap_or(Path::new("."))) {
        if free < total + 50 * 1024 * 1024 {
            return err(format!("Not enough free space for the pack: it needs up to {}, but only {} is free.", human_size(total), human_size(free)));
        }
    }
    let keys: HashMap<String, String> = mods.iter().enumerate()
        .map(|(i, m)| (m.id.clone(), format!("{:03}-{}", i + 1, safe_folder_name(&m.name).chars().take(40).collect::<String>().replace(' ', "_")))).collect();
    let tmp = PathBuf::from(format!("{}.part", out.display()));
    let result: Result<Value> = (|| {
        let f = std::fs::File::create(&tmp)?;
        let mut zw = zip::ZipWriter::new(f);
        let mut written: HashSet<String> = HashSet::new();
        let mut done: u64 = 0;
        let mut add = |zw: &mut zip::ZipWriter<std::fs::File>, src: &Path, name: &str| -> Result<bool> {
            if !written.insert(name.to_lowercase()) {
                return Ok(false); // shared by two mods: stored once
            }
            let method = if STORE_EXTS.contains(&ext_lower(src).as_str()) { zip::CompressionMethod::Stored } else { zip::CompressionMethod::Deflated };
            let opt = zip::write::SimpleFileOptions::default().compression_method(method).large_file(true);
            zw.start_file(name, opt).map_err(|e| MmError(e.to_string()))?;
            let mut fin = std::fs::File::open(src)?;
            let mut buf = vec![0u8; 1024 * 1024];
            loop {
                let k = fin.read(&mut buf)?;
                if k == 0 { break; }
                zw.write_all(&buf[..k])?;
                done += k as u64;
                progress(done, total);
                if cancel.load(Ordering::Relaxed) {
                    return err("Export cancelled.");
                }
            }
            Ok(true)
        };
        let mut mods_json = vec![];
        for m in &mods {
            let mut names = vec![];
            for f in &m.files {
                let src = mgr.current_path(m, f);
                if !src.is_file() {
                    continue;
                }
                let name = zip_name(mgr, f, &srv_out, !m.enabled);
                add(&mut zw, &src, &name)?;
                names.push(name);
            }
            mods_json.push(json!({
                "key": keys[&m.id], "name": m.name, "version": m.version, "author": m.author,
                "spt_version": m.spt_version, "description": m.description, "enabled": m.enabled,
                "forge_id": m.forge_id, "forge_url": m.forge_url, "archive": m.archive,
                "forge_addon_id": m.forge_addon_id, "parent_key": keys.get(&m.parent_id).cloned().unwrap_or_default(),
                "files": names,
            }));
        }
        let mut extra = vec![];
        for c in &cfgs {
            let src = mgr.root().join(c);
            if src.is_file() && add(&mut zw, &src, c)? {
                extra.push(c.clone());
            }
        }
        let mut profiles = serde_json::Map::new();
        let mut active = String::new();
        if opts.include_profiles {
            for (name, pids) in &mgr.presets {
                let inside: Vec<String> = pids.iter().filter_map(|i| keys.get(i).cloned()).collect();
                if !inside.is_empty() {
                    profiles.insert(name.clone(), json!(inside));
                }
            }
            if profiles.contains_key(&mgr.active_preset) {
                active = mgr.active_preset.clone();
            }
        }
        let title = if opts.title.is_empty() { "Mod pack".to_string() } else { opts.title.clone() };
        let manifest = json!({
            "format": FORMAT, "format_version": FORMAT_VERSION, "layout": "spt-folder", "server_root": srv_out,
            "title": title, "created": now_iso(), "created_with": format!("{APP_NAME} {APP_VERSION}"),
            "spt_version": mgr.spt.spt_version(), "mods": mods_json, "extra_files": extra,
            "profiles": profiles, "active_profile": active,
        });
        zw.start_file("README.txt", zip::write::SimpleFileOptions::default()).map_err(|e| MmError(e.to_string()))?;
        zw.write_all(readme(&manifest, &mods, &srv_out).replace('\n', "\r\n").as_bytes())?;
        zw.start_file(MANIFEST, zip::write::SimpleFileOptions::default()).map_err(|e| MmError(e.to_string()))?;
        zw.write_all(serde_json::to_string_pretty(&manifest).unwrap_or_default().as_bytes())?;
        zw.finish().map_err(|e| MmError(e.to_string()))?;
        Ok(manifest)
    })();
    match result {
        Ok(_) => {
            std::fs::rename(&tmp, &out)?;
            (mgr.log)(&format!("Exported {} mods to {}", mods.len(), out.display()), Level::Ok);
            Ok(out)
        }
        Err(e) => {
            let _ = std::fs::remove_file(&tmp);
            Err(e)
        }
    }
}

fn readme(man: &Value, mods: &[&crate::manager::Mod], srv_out: &str) -> String {
    let title = man["title"].as_str().unwrap_or("Mod pack");
    let here = if srv_out.is_empty() { "user/mods/".to_string() } else { format!("{srv_out}/user/mods/") };
    let others: Vec<&str> = ["SPT_Runtime/user/mods", "SPT/user/mods", "user/mods"].into_iter().filter(|x| format!("{x}/") != here).collect();
    let width = "BepInEx/".len().max(here.len()).max(DISABLED_DIR.len() + 1) + 2;
    let off = mods.iter().filter(|m| !m.enabled).count();
    let spt = man["spt_version"].as_str().unwrap_or("");
    let mut s = format!("{title}\n{}\nMade with {APP_NAME} on {}{}.\n\n", "=".repeat(title.chars().count()),
        &man["created"].as_str().unwrap_or("")[..10.min(man["created"].as_str().unwrap_or("").len())],
        if spt.is_empty() { String::new() } else { format!(" for SPT {spt}") });
    s += "HOW TO INSTALL\nOption 1 - easiest: open CTMM (Cavan Tushonka Mod Manager) and choose Add mods -> Mod pack (or just\n\
          pick this .zip in Add mods). Everything goes to the right place automatically, and each mod\n\
          shows up separately with its version.\n\n\
          Option 2 - by hand: unzip this file straight into your SPT folder (the one with\n\
          EscapeFromTarkov.exe), merging the folders:\n";
    s += &format!("  {:width$}-> client mods (and their settings in BepInEx/config)\n", "BepInEx/");
    s += &format!("  {here:width$}-> server mods. If your server's mods folder is elsewhere\n  {:width$}   (e.g. {}), copy what's inside {here} there.\n", "", others.join(" or "));
    if off > 0 {
        s += &format!("  {:width$}-> {off} mod(s) that were switched off. Leave this out unless you want them.\n", format!("{DISABLED_DIR}/"));
    }
    s += &format!("\nMods: {}\n", mods.len());
    let mut sorted: Vec<&&crate::manager::Mod> = mods.iter().collect();
    sorted.sort_by_key(|m| !m.enabled);
    for m in sorted {
        s += &format!("  - {}{}{}\n", m.name, if m.version.is_empty() { String::new() } else { format!(" {}", m.version) }, if m.enabled { "" } else { "  (off)" });
    }
    s
}

pub fn read_manifest(path: &Path) -> Option<Value> {
    let f = std::fs::File::open(path).ok()?;
    let mut za = zip::ZipArchive::new(std::io::BufReader::new(f)).ok()?;
    let mut entry = za.by_name(MANIFEST).ok()?;
    let mut s = String::new();
    entry.read_to_string(&mut s).ok()?;
    let v: Value = serde_json::from_str(&s).ok()?;
    if v.get("format").and_then(|f| f.as_str()) != Some(FORMAT) || !v.get("mods").map(|m| m.is_array()).unwrap_or(false) {
        return None;
    }
    Some(v)
}

pub struct ImportResult {
    pub installed: Vec<String>,
    pub skipped: Vec<String>,
    pub profiles: Vec<String>,
}

pub fn import_modpack(mgr: &mut ModManager, path: &Path, replace_existing: bool, import_profiles: bool,
                      progress: &dyn Fn(u64, u64), cancel: &Arc<AtomicBool>) -> Result<ImportResult> {
    let Some(man) = read_manifest(path) else {
        return err(format!("{} isn't a mod pack made by {APP_NAME}.", file_name(path)));
    };
    if man["format_version"].as_u64().unwrap_or(1) > FORMAT_VERSION {
        return err("This mod pack was made by a newer version of the manager. Please update it.");
    }
    let v2 = man["format_version"].as_u64().unwrap_or(1) >= 2;
    let src_server = man["server_root"].as_str().unwrap_or("").trim_matches('/').to_string();
    let f = std::fs::File::open(path)?;
    let mut za = zip::ZipArchive::new(std::io::BufReader::new(f)).map_err(|e| MmError(e.to_string()))?;
    let sizes: HashMap<String, u64> = (0..za.len()).filter_map(|i| {
        let e = za.by_index(i).ok()?;
        Some((e.name().ok()?.into_owned(), e.size()))
    }).collect();
    let total: u64 = sizes.iter().filter(|(n, _)| n.as_str() != MANIFEST && n.as_str() != "README.txt").map(|(_, s)| *s).sum::<u64>().max(1);
    let mut done = 0u64;
    let (mut installed, mut skipped) = (vec![], vec![]);
    let mut key_to_id: HashMap<String, String> = HashMap::new();
    let mut this_run: HashSet<String> = HashSet::new();
    std::fs::create_dir_all(mgr.work_dir())?;
    for entry in man["mods"].as_array().cloned().unwrap_or_default() {
        if cancel.load(Ordering::Relaxed) {
            return err("Import cancelled.");
        }
        let key = entry["key"].as_str().unwrap_or("").to_string();
        let name = entry["name"].as_str().unwrap_or("Mod").to_string();
        let tmp = tempfile::Builder::new().prefix("pack_").tempdir_in(mgr.work_dir())?.keep();
        let mut plan = InstallPlan::default();
        plan.source = path.to_path_buf();
        plan.name = name.clone();
        plan.version = entry["version"].as_str().unwrap_or("").into();
        plan.author = entry["author"].as_str().unwrap_or("").into();
        plan.spt_version = entry["spt_version"].as_str().unwrap_or("").into();
        plan.description = entry["description"].as_str().unwrap_or("").into();
        plan.temp_dir = Some(tmp.clone());
        plan.forge_id = entry["forge_id"].as_u64().unwrap_or(0);
        plan.forge_url = entry["forge_url"].as_str().unwrap_or("").into();
        plan.forge_addon_id = entry["forge_addon_id"].as_u64().unwrap_or(0);
        for packed in entry["files"].as_array().cloned().unwrap_or_default() {
            let packed = packed.as_str().unwrap_or("").to_string();
            let (dest, zname) = if v2 {
                (dest_from_zip(mgr, &packed, &src_server), packed.clone())
            } else {
                (unpacked_v1(mgr, &packed), format!("mods/{key}/{packed}"))
            };
            let Some(dest) = dest else { continue };
            let Ok(mut zf) = za.by_name(&zname) else { continue };
            let target = tmp.join("x").join(&dest);
            std::fs::create_dir_all(target.parent().unwrap())?;
            let mut out = std::fs::File::create(&target)?;
            std::io::copy(&mut zf, &mut out)?;
            done += zf.size();
            progress(done, total);
            plan.entries.push((target, dest));
        }
        if plan.entries.is_empty() {
            skipped.push(name);
            continue;
        }
        mgr.finish_plan(&mut plan)?;
        let replace: Vec<String> = if replace_existing { plan.overlapping.iter().filter(|i| !this_run.contains(*i)).cloned().collect() } else { vec![] };
        let m = mgr.execute_install(&mut plan, Some(&name), &replace, false)?;
        let mid = m.id.clone();
        if let Some(a) = entry["archive"].as_str().filter(|a| !a.is_empty()) {
            if let Some(x) = mgr.mods.iter_mut().find(|x| x.id == mid) { x.archive = a.to_string(); }
        }
        if let Some(pid) = key_to_id.get(entry["parent_key"].as_str().unwrap_or("")).cloned() {
            if let Some(x) = mgr.mods.iter_mut().find(|x| x.id == mid) { x.parent_id = pid; }
        }
        if !entry["enabled"].as_bool().unwrap_or(true) {
            mgr.set_enabled(&mid, false)?;
        }
        this_run.insert(mid.clone());
        key_to_id.insert(key, mid.clone());
        installed.push(mid);
    }
    // mod settings (BepInEx/config) that came with the pack
    let mut configs = 0;
    for name in man["extra_files"].as_array().cloned().unwrap_or_default() {
        let name = name.as_str().unwrap_or("").to_string();
        let Some(dest) = (if v2 { dest_from_zip(mgr, &name, &src_server) } else { None }) else { continue };
        if !dest.to_lowercase().starts_with("bepinex/config/") {
            continue;
        }
        let Ok(mut zf) = za.by_name(&name) else { continue };
        let target = ci_path(mgr.root(), &dest);
        std::fs::create_dir_all(target.parent().unwrap())?;
        let mut out = std::fs::File::create(&target)?;
        std::io::copy(&mut zf, &mut out)?;
        configs += 1;
    }
    if configs > 0 {
        (mgr.log)(&format!("Restored {configs} mod settings file(s) in BepInEx/config."), Level::Info);
    }
    let mut profiles = vec![];
    if import_profiles {
        if let Some(obj) = man["profiles"].as_object() {
            for (pname, keys) in obj {
                let ids: Vec<String> = keys.as_array().map(|a| a.iter().filter_map(|k| k.as_str().and_then(|k| key_to_id.get(k).cloned())).collect()).unwrap_or_default();
                if ids.is_empty() {
                    continue;
                }
                let (mut fin, mut n) = (pname.clone(), 2);
                while mgr.presets.contains_key(&fin) {
                    fin = if n > 2 { format!("{pname} (pack {n})") } else { format!("{pname} (pack)") };
                    n += 1;
                }
                mgr.presets.insert(fin.clone(), ids);
                profiles.push(fin);
            }
        }
    }
    mgr.save();
    (mgr.log)(&format!("Imported mod pack: {} mods{}{}.", installed.len(),
        if profiles.is_empty() { String::new() } else { format!(", {} profiles", profiles.len()) },
        if skipped.is_empty() { String::new() } else { format!(", skipped {}", skipped.len()) }), Level::Ok);
    Ok(ImportResult { installed, skipped, profiles })
}
