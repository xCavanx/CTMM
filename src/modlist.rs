//! Shareable mod lists: a small .json with each mod's name, version and Forge link.
//! Importing one looks every mod up on the Forge so the app can download what's missing.

use crate::forge::{self, short_name, ForgeVersion};
use crate::manager::ModManager;
use crate::util::*;
use serde_json::Value;
use std::collections::HashSet;
use std::path::Path;

#[derive(Debug, Clone, Default)]
pub struct Entry {
    pub name: String,
    pub version: String,
    pub forge_id: u64,
    pub addon_id: u64,
    pub parent_forge_id: u64,
    pub parent_name: String,
    pub url: String,
    pub dependency_of: String,
    pub status: Status,
    pub installed_id: Option<String>,
    pub installed_version: String,
    pub target: Option<ForgeVersion>,
    pub exact: bool,
    pub note: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Status {
    Installed,
    Download,
    #[default]
    Missing,
}

impl Entry {
    pub fn is_addon(&self) -> bool {
        self.addon_id != 0
    }
}

pub fn read_list(path: &Path) -> Result<Value> {
    let txt = std::fs::read_to_string(path).map_err(|e| MmError(format!("Couldn't read {}: {e}", file_name(path))))?;
    let v: Value = serde_json::from_str(txt.trim_start_matches('\u{feff}'))
        .map_err(|e| MmError(format!("Couldn't read {}: {e}", file_name(path))))?;
    if !v.get("mods").map(|m| m.is_array()).unwrap_or(false) {
        return err(format!("{} isn't a mod list exported by {APP_NAME}.", file_name(path)));
    }
    Ok(v)
}

fn pick(vs: &[ForgeVersion], wanted: &str, fallback: &[ForgeVersion]) -> (Option<ForgeVersion>, bool) {
    if !wanted.is_empty() {
        if let Some(v) = vs.iter().find(|v| v.version == wanted) {
            return (Some(v.clone()), true);
        }
    }
    let pool = if fallback.is_empty() { vs } else { fallback };
    (pool.first().cloned(), false)
}

fn sv(v: &Value, k: &str) -> String {
    match v.get(k) { Some(Value::String(s)) => s.clone(), Some(Value::Number(n)) => n.to_string(), _ => String::new() }
}
fn nv(v: &Value, k: &str) -> u64 {
    v.get(k).and_then(|x| x.as_u64().or_else(|| x.as_str().and_then(|s| s.parse().ok()))).unwrap_or(0)
}

/// Is add-on `a` (from a mod list) an add-on of the list entry `m`?
fn belongs_to(a: &Entry, m: &Entry) -> bool {
    if a.parent_forge_id != 0 && m.forge_id != 0 {
        return a.parent_forge_id == m.forge_id;
    }
    let p = norm_name(&a.parent_name);
    !p.is_empty() && (p == norm_name(&m.name) || p == norm_name(&short_name(&m.name)) || norm_name(&short_name(&a.parent_name)) == norm_name(&m.name))
}

/// For every mod in the list: installed already, or what to download. Uses the network.
pub fn resolve(mgr: &ModManager, data: &Value, spt_version: &str) -> Vec<Entry> {
    let mut entries: Vec<Entry> = data["mods"].as_array().map(|a| a.iter()
        .filter(|r| !sv(r, "name").is_empty())
        .map(|r| Entry {
            name: sv(r, "name"), version: sv(r, "version"), forge_id: nv(r, "forge_id"), addon_id: nv(r, "forge_addon_id"),
            parent_forge_id: nv(r, "parent_forge_id"), parent_name: sv(r, "parent"), url: sv(r, "forge_url"), ..Default::default()
        }).collect()).unwrap_or_default();
    let listed: HashSet<u64> = entries.iter().map(|e| e.forge_id).filter(|i| *i != 0).collect();
    let snapshot = entries.clone();

    for e in entries.iter_mut() {
        let inst = if e.is_addon() {
            mgr.mods.iter().find(|m| m.forge_addon_id == e.addon_id)
                .or_else(|| mgr.mods.iter().find(|m| m.forge_id == 0 && m.forge_addon_id == 0 && norm_name(&m.name) == norm_name(&e.name)))
        } else {
            mgr.find_installed(e.forge_id, &[&e.name])
        };
        if let Some(m) = inst {
            e.status = Status::Installed;
            e.installed_id = Some(m.id.clone());
            e.installed_version = m.version.clone();
            if !e.version.is_empty() && !m.version.is_empty() && m.version != e.version {
                e.note = format!("you have {}", m.version);
            }
            continue;
        }
        let res: forge::FResult<()> = (|| {
            if e.is_addon() {
                let parent = if e.parent_forge_id != 0 || !e.parent_name.is_empty() { mgr.find_installed(e.parent_forge_id, &[&e.parent_name]) } else { None };
                let parent_ver = match parent {
                    Some(p) => p.version.clone(),
                    None => snapshot.iter().find(|x| x.forge_id != 0 && x.forge_id == e.parent_forge_id).map(|x| x.version.clone()).unwrap_or_default(),
                };
                let avs = forge::addon_versions(e.addon_id)?;
                let (best, _) = forge::best_addon_version(&avs, &parent_ver);
                let (t, exact) = pick(&avs, &e.version, &best.into_iter().collect::<Vec<_>>());
                e.target = t;
                e.exact = exact;
                if e.url.is_empty() { e.url = format!("{}/addon/{}", forge::FORGE_SITE, e.addon_id); }
            } else {
                if e.forge_id == 0 {  // older lists / mods installed by hand: find it by name
                    let (res, _, _) = forge::search(&e.name, "", None, 1, 8, false)?;
                    let n = norm_name(&e.name);
                    match res.into_iter().find(|f| n == norm_name(&f.name) || n == norm_name(&f.short_name()) || n == norm_name(&f.slug)) {
                        Some(hit) => { e.forge_id = hit.id; e.url = hit.detail_url; }
                        None => { e.note = "not found on the Forge".into(); return Ok(()); }
                    }
                }
                let vs = forge::versions(e.forge_id, "")?;
                let compat = if spt_version.is_empty() { vec![] } else { forge::versions(e.forge_id, spt_version)? };
                let (t, exact) = pick(&vs, &e.version, &compat);
                e.target = t;
                e.exact = exact;
                if e.url.is_empty() { e.url = format!("{}/mod/{}", forge::FORGE_SITE, e.forge_id); }
            }
            Ok(())
        })();
        if let Err(er) = res {
            e.note = er.to_string().lines().next().unwrap_or("").to_string();
            continue;
        }
        let Some(t) = &e.target else {
            if e.note.is_empty() { e.note = "no downloadable version".into(); }
            continue;
        };
        e.status = Status::Download;
        if !e.exact && !e.version.is_empty() {
            e.note = format!("{} isn't available — using {}", e.version, t.version);
        }
    }

    // dependencies of what we'll download that aren't installed and aren't in the list
    let mut extra: Vec<Entry> = vec![];
    let mut seen_dep: HashSet<u64> = HashSet::new();
    for e in &entries {
        if e.status != Status::Download || e.is_addon() {
            continue;
        }
        let Some(t) = &e.target else { continue };
        for d in &t.dependencies {
            if listed.contains(&d.mod_id) || seen_dep.contains(&d.mod_id) {
                continue;
            }
            let Some(best) = d.best() else { continue };
            if mgr.find_installed(d.mod_id, &[&d.name, &d.short_name()]).is_some() {
                continue;
            }
            seen_dep.insert(d.mod_id);
            extra.push(Entry {
                name: d.short_name(), version: best.version.clone(), forge_id: d.mod_id,
                url: if d.detail_url.is_empty() { format!("{}/mod/{}", forge::FORGE_SITE, d.mod_id) } else { d.detail_url.clone() },
                dependency_of: e.name.clone(), status: Status::Download, target: Some(best.clone()), exact: true,
                note: format!("needed by {}", e.name), ..Default::default()
            });
        }
    }
    // install order: dependencies, then each main mod followed by its add-ons (so they're listed
    // together and the main mod is in place first), then add-ons whose main mod isn't in the list
    let (mut addons, mains): (Vec<Entry>, Vec<Entry>) = entries.into_iter().partition(|e| e.is_addon());
    let mut out: Vec<Entry> = extra;
    for m in mains {
        let mine: Vec<Entry>;
        (mine, addons) = addons.into_iter().partition(|a| belongs_to(a, &m));
        out.push(m);
        out.extend(mine);
    }
    out.extend(addons);
    out
}

/// Installed mod ids for the list's mods (after downloading).
pub fn profile_ids(mgr: &ModManager, entries: &[Entry]) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    for e in entries {
        let m = if e.is_addon() {
            mgr.mods.iter().find(|x| x.forge_addon_id == e.addon_id).or_else(|| mgr.mods.iter().find(|x| norm_name(&x.name) == norm_name(&e.name)))
        } else {
            mgr.find_installed(e.forge_id, &[&e.name, &short_name(&e.name)])
        };
        if let Some(m) = m {
            if !out.contains(&m.id) {
                out.push(m.id.clone());
            }
        }
    }
    out
}
