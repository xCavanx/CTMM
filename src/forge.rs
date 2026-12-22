//! Client for The Forge (https://sp-mod.com) — the public, read-only JSON API (no key needed).

use crate::util::*;
use regex::Regex;
use ureq::ResponseExt;
use serde_json::Value;
use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

pub const FORGE_SITE: &str = "https://sp-mod.com";
pub const API_BASE: &str = "https://sp-mod.com/api/v0";
pub const MAX_DOWNLOAD: u64 = 10 * 1024 * 1024 * 1024; // 10 GB (e.g. Content Backport is several GB)

pub const SORTS: [(&str, Option<&str>); 6] = [("Best match", None), ("Most downloaded", Some("-downloads")),
    ("Recently updated", Some("-updated_at")), ("Newest", Some("-published_at")),
    ("Most favourited", Some("-favourites_count")), ("Name", Some("name"))];

#[derive(Debug, Clone)]
pub enum ForgeError {
    Msg(String),
    /// The download link leads to a web page (external host / login), not a file.
    NeedsBrowser(String, String),
    Cancelled,
}

impl std::fmt::Display for ForgeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ForgeError::Msg(m) => f.write_str(m),
            ForgeError::NeedsBrowser(m, _) => f.write_str(m),
            ForgeError::Cancelled => f.write_str("Download cancelled."),
        }
    }
}

impl From<ForgeError> for MmError {
    fn from(e: ForgeError) -> Self {
        MmError(e.to_string())
    }
}

pub type FResult<T> = std::result::Result<T, ForgeError>;

fn msg<T>(m: impl Into<String>) -> FResult<T> {
    Err(ForgeError::Msg(m.into()))
}

pub(crate) fn agent(timeout: u64) -> ureq::Agent {
    let tls = ureq::tls::TlsConfig::builder().root_certs(ureq::tls::RootCerts::PlatformVerifier).build();
    let cfg = ureq::config::Config::builder()
        .tls_config(tls)
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs(timeout)))
        .user_agent(format!("CTMM/{APP_VERSION} (desktop SPT mod manager)"))
        .build();
    ureq::Agent::new_with_config(cfg)
}

fn net_err(e: ureq::Error) -> ForgeError {
    let s = e.to_string();
    if s.to_lowercase().contains("certificate") || s.to_lowercase().contains("tls") {
        ForgeError::Msg(format!("Secure connection to the Forge failed ({s}). Check that your system's CA certificates are installed (ca-certificates)."))
    } else {
        ForgeError::Msg(format!("Couldn't reach the Forge ({s}). Check your internet connection."))
    }
}

pub fn api_get(path: &str, params: &[(&str, String)]) -> FResult<Value> {
    let mut req = agent(25).get(format!("{API_BASE}{path}")).header("Accept", "application/json");
    for (k, v) in params {
        if !v.is_empty() {
            req = req.query(*k, v);
        }
    }
    let mut resp = req.call().map_err(net_err)?;
    let status = resp.status().as_u16();
    let body = resp.body_mut().with_config().limit(50 * 1024 * 1024).read_to_string().map_err(net_err)?;
    if status == 429 {
        return msg("The Forge is rate-limiting requests. Wait a minute and try again.");
    }
    let data: Value = serde_json::from_str(&body).unwrap_or(Value::Null);
    if status >= 400 {
        let detail = data.get("message").and_then(|m| m.as_str()).unwrap_or("");
        return msg(format!("The Forge returned an error ({status}){}.", if detail.is_empty() { String::new() } else { format!(": {detail}") }));
    }
    if data.is_null() {
        return msg("The Forge sent a response that isn't valid JSON.");
    }
    if data.get("success") == Some(&Value::Bool(false)) {
        return msg(data.get("message").and_then(|m| m.as_str()).unwrap_or("The Forge request failed.").to_string());
    }
    Ok(data)
}

fn s(v: &Value, k: &str) -> String {
    match v.get(k) {
        Some(Value::String(x)) => x.clone(),
        Some(Value::Number(n)) => n.to_string(),
        _ => String::new(),
    }
}
fn n(v: &Value, k: &str) -> u64 {
    v.get(k).and_then(|x| x.as_u64().or_else(|| x.as_str().and_then(|s| s.parse().ok()))).unwrap_or(0)
}

/// Very small HTML -> text for changelogs/descriptions.
pub fn html_to_text(html: &str) -> String {
    static TAG: OnceLock<Regex> = OnceLock::new();
    static NL: OnceLock<Regex> = OnceLock::new();
    let tag = TAG.get_or_init(|| Regex::new(r"(?is)<(/?)([a-z0-9]+)[^>]*>").unwrap());
    let nl = NL.get_or_init(|| Regex::new(r"\n\s*\n\s*\n+").unwrap());
    let out = tag.replace_all(html, |c: &regex::Captures| {
        let closing = &c[1] == "/";
        match (c[2].to_lowercase().as_str(), closing) {
            ("li", false) => "\n • ".to_string(),
            ("br" | "p" | "div" | "h1" | "h2" | "h3" | "h4" | "tr", false) => "\n".to_string(),
            ("p" | "h1" | "h2" | "h3" | "h4" | "ul" | "ol", true) => "\n".to_string(),
            _ => String::new(),
        }
    });
    let out = out.replace("&amp;", "&").replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"")
        .replace("&#39;", "'").replace("&nbsp;", " ");
    let out: String = out.lines().map(|l| l.split_whitespace().collect::<Vec<_>>().join(" ")).collect::<Vec<_>>().join("\n");
    nl.replace_all(&out, "\n\n").trim().to_string()
}

#[derive(Debug, Clone, Default)]
pub struct ForgeVersion {
    pub id: u64,
    pub version: String,
    pub link: String,
    pub size: u64,
    /// SPT constraint for mods; the *main mod* version constraint for add-ons.
    pub constraint: String,
    pub fika: String,
    pub published_at: String,
    pub downloads: u64,
    pub changelog: String,
    pub dependencies: Vec<ForgeDependency>,
}

impl ForgeVersion {
    pub fn from_api(d: &Value) -> Self {
        let deps = d.get("dependencies").and_then(|x| x.as_array()).map(|a| a.iter().map(ForgeDependency::from_api).collect()).unwrap_or_default();
        let fika = s(d, "fika_compatibility");
        ForgeVersion {
            id: n(d, "id"),
            version: s(d, "version"),
            link: s(d, "link"),
            size: n(d, "content_length"),
            constraint: s(d, "spt_version_constraint"),
            fika: if fika.is_empty() { "unknown".into() } else { fika },
            published_at: s(d, "published_at"),
            downloads: n(d, "downloads"),
            changelog: html_to_text(&s(d, "description")),
            dependencies: deps,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct ForgeDependency {
    pub mod_id: u64,
    pub name: String,
    pub detail_url: String,
    pub versions: Vec<ForgeVersion>,
}

impl ForgeDependency {
    fn from_api(d: &Value) -> Self {
        let id = n(d, "id");
        let name = s(d, "name");
        ForgeDependency {
            mod_id: id,
            name: if name.is_empty() { format!("Mod #{id}") } else { name },
            detail_url: s(d, "detail_url"),
            versions: d.get("versions").and_then(|x| x.as_array()).map(|a| a.iter().map(ForgeVersion::from_api).collect()).unwrap_or_default(),
        }
    }
    pub fn best(&self) -> Option<&ForgeVersion> {
        self.versions.first()
    }
    pub fn short_name(&self) -> String {
        short_name(&self.name)
    }
}

/// 'SAIN - Solarint's AI Modifications - Full AI …' -> 'SAIN' for the installed list.
pub fn short_name(name: &str) -> String {
    if name.chars().count() > 40 {
        if let Some((head, _)) = name.split_once(" - ") {
            if head.trim().len() >= 3 {
                return head.trim().to_string();
            }
        }
    }
    name.to_string()
}

#[derive(Debug, Clone, Default)]
pub struct ForgeMod {
    pub id: u64,
    pub name: String,
    pub slug: String,
    pub teaser: String,
    pub detail_url: String,
    pub downloads: u64,
    pub favourites: u64,
    pub fika: bool,
    pub featured: bool,
    pub contains_ads: bool,
    pub cheat_notice: bool,
    pub author: String,
    pub authors: Vec<String>,
    pub updated_at: String,
}

impl ForgeMod {
    pub fn from_api(d: &Value) -> Self {
        let id = n(d, "id");
        let name = s(d, "name");
        let url = s(d, "detail_url");
        ForgeMod {
            id,
            name: if name.is_empty() { format!("Mod #{id}") } else { name },
            slug: s(d, "slug"),
            teaser: s(d, "teaser"),
            detail_url: if url.is_empty() { format!("{FORGE_SITE}/mod/{id}") } else { url },
            downloads: n(d, "downloads"),
            favourites: n(d, "favourites_count"),
            fika: d.get("fika_compatibility").and_then(|x| x.as_bool()).unwrap_or(false),
            featured: d.get("featured").and_then(|x| x.as_bool()).unwrap_or(false),
            contains_ads: d.get("contains_ads").and_then(|x| x.as_bool()).unwrap_or(false),
            cheat_notice: d.get("cheat_notice").and_then(|x| x.as_bool()).unwrap_or(false),
            author: d.get("owner").map(|o| s(o, "name")).unwrap_or_default(),
            authors: d.get("additional_authors").and_then(|a| a.as_array())
                .map(|a| a.iter().map(|x| s(x, "name")).filter(|x| !x.is_empty()).collect()).unwrap_or_default(),
            updated_at: s(d, "updated_at"),
        }
    }
    pub fn short_name(&self) -> String {
        short_name(&self.name)
    }
}

fn data_array(v: &Value) -> Vec<Value> {
    v.get("data").and_then(|d| d.as_array()).cloned().unwrap_or_default()
}

/// Search mods. Returns (mods, has_more, total).
pub fn search(query: &str, spt_version: &str, sort: Option<&str>, page: u32, per_page: u32, fika_only: bool) -> FResult<(Vec<ForgeMod>, bool, u64)> {
    let q = query.trim();
    let mut params: Vec<(&str, String)> = vec![("page", page.to_string()), ("per_page", per_page.clamp(1, 50).to_string())];
    if !q.is_empty() {
        params.push(("query", q.to_string()));
    }
    match (sort, q.is_empty()) {
        (Some(s), _) => params.push(("sort", s.to_string())),
        (None, true) => params.push(("sort", "-downloads".into())),
        _ => {}
    }
    if !spt_version.is_empty() {
        params.push(("filter[spt_version]", spt_version.to_string()));
    }
    if fika_only {
        params.push(("filter[fika_compatibility]", "true".into()));
    }
    let data = api_get("/mods", &params)?;
    let mut mods: Vec<ForgeMod> = data_array(&data).iter().map(ForgeMod::from_api).collect();
    if !q.is_empty() && page == 1 {
        // full-text search misses spelling variants ("unity toolkit" vs "UnityToolkit"): also match names
        let nq = norm_name(q);
        let mut variants = vec![q.to_string()];
        let joined: String = q.split(|c: char| c.is_whitespace() || c == '_' || c == '-').collect();
        if joined != q {
            variants.push(joined);
        }
        let mut seen: std::collections::HashSet<u64> = mods.iter().map(|m| m.id).collect();
        for v in variants {
            let mut p2: Vec<(&str, String)> = vec![("filter[name]", v), ("per_page", "10".into()), ("sort", "-downloads".into())];
            for (k, val) in &params {
                if k.starts_with("filter[") {
                    p2.push((k, val.clone()));
                }
            }
            if let Ok(d) = api_get("/mods", &p2) {
                for m in data_array(&d).iter().map(ForgeMod::from_api) {
                    if !nq.is_empty() && norm_name(&m.name).contains(&nq) && seen.insert(m.id) {
                        mods.push(m);
                    }
                }
            }
        }
        let exact = |m: &ForgeMod| nq == norm_name(&m.name) || nq == norm_name(&m.short_name()) || nq == norm_name(&m.slug);
        mods.sort_by_key(|m| !exact(m)); // stable: exact name first, otherwise relevance order
    }
    let meta = data.get("meta").cloned().unwrap_or(Value::Null);
    let has_more = data.get("links").and_then(|l| l.get("next")).map(|x| !x.is_null()).unwrap_or(false)
        || n(&meta, "last_page") > page as u64;
    let total = n(&meta, "total").max(mods.len() as u64);
    Ok((mods, has_more, total))
}

pub fn get_mod(mod_id: u64) -> FResult<ForgeMod> {
    let d = api_get(&format!("/mod/{mod_id}"), &[])?;
    Ok(ForgeMod::from_api(d.get("data").unwrap_or(&d)))
}

/// Versions of a mod, newest first, with their dependencies.
pub fn versions(mod_id: u64, spt_version: &str) -> FResult<Vec<ForgeVersion>> {
    let mut p: Vec<(&str, String)> = vec![("sort", "-published_at".into()), ("per_page", "50".into()), ("include", "dependencies".into())];
    if !spt_version.is_empty() {
        p.push(("filter[spt_version]", spt_version.to_string()));
    }
    Ok(data_array(&api_get(&format!("/mod/{mod_id}/versions"), &p)?).iter().map(ForgeVersion::from_api).collect())
}

// ---------------------------------------------------------------- SPT versions
/// An SPT release the Forge knows, with how many mods are marked for it.
#[derive(Debug, Clone, Default)]
pub struct SptVersion {
    pub version: String,
    pub mod_count: u64,
}

/// All SPT versions on the Forge, newest first.
pub fn spt_versions() -> FResult<Vec<SptVersion>> {
    let mut out: Vec<SptVersion> = vec![];
    for page in 1..=10u32 {
        let d = api_get("/spt/versions", &[("per_page", "50".into()), ("page", page.to_string())])?;
        let items = data_array(&d);
        for v in &items {
            let version = s(v, "version");
            if !version.is_empty() && parse_version(&version).is_some() && !out.iter().any(|x| x.version == version) {
                out.push(SptVersion { version, mod_count: n(v, "mod_count") });
            }
        }
        let last = d.get("meta").and_then(|m| m.get("last_page")).and_then(|x| x.as_u64()).unwrap_or(1);
        if items.is_empty() || u64::from(page) >= last {
            break;
        }
    }
    out.sort_by(|a, b| parse_version(&b.version).cmp(&parse_version(&a.version)));
    Ok(out)
}

// ---------------------------------------------------------------- add-ons
#[derive(Debug, Clone, Default)]
pub struct ForgeAddon {
    pub id: u64,
    pub name: String,
    pub mod_id: u64,
    pub teaser: String,
    pub author: String,
    pub downloads: u64,
    pub detail_url: String,
}

pub fn addons(mod_id: u64) -> FResult<Vec<ForgeAddon>> {
    let d = api_get("/addons", &[("filter[mod_id]", mod_id.to_string()), ("per_page", "50".into()), ("sort", "-downloads".into())])?;
    Ok(data_array(&d).iter().map(|a| {
        let id = n(a, "id");
        let url = s(a, "detail_url");
        ForgeAddon {
            id,
            name: { let x = s(a, "name"); if x.is_empty() { format!("Add-on #{id}") } else { x } },
            mod_id: n(a, "mod_id"),
            teaser: s(a, "teaser"),
            author: a.get("owner").map(|o| s(o, "name")).unwrap_or_default(),
            downloads: n(a, "downloads"),
            detail_url: if url.is_empty() { format!("{FORGE_SITE}/addon/{id}") } else { url },
        }
    }).collect())
}

/// Newest first; `constraint` holds the *main mod* version constraint.
pub fn addon_versions(addon_id: u64) -> FResult<Vec<ForgeVersion>> {
    let d = api_get(&format!("/addon/{addon_id}/versions"), &[("sort", "-published_at".into()), ("per_page", "30".into())])?;
    Ok(data_array(&d).iter().map(|v| {
        let mut fv = ForgeVersion::from_api(v);
        fv.constraint = s(v, "mod_version_constraint");
        fv
    }).collect())
}

/// (version to install, whether it matches the installed main mod's version).
pub fn best_addon_version(vs: &[ForgeVersion], parent_version: &str) -> (Option<ForgeVersion>, bool) {
    if vs.is_empty() {
        return (None, false);
    }
    if !parent_version.is_empty() {
        if let Some(v) = vs.iter().find(|v| satisfies(parent_version, &v.constraint)) {
            return (Some(v.clone()), true);
        }
    }
    (Some(vs[0].clone()), parent_version.is_empty())
}

// ---------------------------------------------------------------- version constraints
pub fn parse_version(v: &str) -> Option<(u64, u64, u64)> {
    static R: OnceLock<Regex> = OnceLock::new();
    let r = R.get_or_init(|| Regex::new(r"^\s*v?(\d+)(?:\.(\d+))?(?:\.(\d+))?").unwrap());
    let c = r.captures(v)?;
    let g = |i: usize| c.get(i).and_then(|m| m.as_str().parse().ok()).unwrap_or(0);
    Some((g(1), g(2), g(3)))
}

fn cmp_ok(ver: (u64, u64, u64), token: &str) -> bool {
    static R: OnceLock<Regex> = OnceLock::new();
    let r = R.get_or_init(|| Regex::new(r"^(>=|<=|>|<|=|~|\^)?\s*v?([0-9xX*]+(?:\.[0-9xX*]+){0,2})").unwrap());
    let t = token.trim();
    if t.is_empty() || t == "*" || t.eq_ignore_ascii_case("x") {
        return true;
    }
    let Some(c) = r.captures(t) else { return true };
    let mut op = c.get(1).map(|m| m.as_str()).unwrap_or("").to_string();
    let parts: Vec<&str> = c[2].split('.').collect();
    let wild = parts.iter().position(|p| matches!(*p, "x" | "X" | "*"));
    let nums: Vec<u64> = parts[..wild.unwrap_or(parts.len())].iter().filter_map(|p| p.parse().ok()).collect();
    let given = nums.len();
    let base = (nums.first().copied().unwrap_or(0), nums.get(1).copied().unwrap_or(0), nums.get(2).copied().unwrap_or(0));
    if (op.is_empty() || op == "=") && (wild.is_some() || given < 3) {
        op = if given >= 2 { "~".into() } else { "^".into() };
    }
    match op.as_str() {
        "~" => {
            let hi = if given >= 2 { (base.0, base.1 + 1, 0) } else { (base.0 + 1, 0, 0) };
            base <= ver && ver < hi
        }
        "^" => {
            let hi = if base.0 > 0 { (base.0 + 1, 0, 0) } else if base.1 > 0 { (0, base.1 + 1, 0) } else { (0, 0, base.2 + 1) };
            base <= ver && ver < hi
        }
        ">=" => ver >= base,
        "<=" => ver <= base,
        ">" => ver > base,
        "<" => ver < base,
        _ => ver == base,
    }
}

/// Does version (e.g. '3.0.2') meet constraint (e.g. '~3.0', '>=4.0.0 <4.1.0')? Empty = yes.
pub fn satisfies(version: &str, constraint: &str) -> bool {
    static TOK: OnceLock<Regex> = OnceLock::new();
    let tok = TOK.get_or_init(|| Regex::new(r"(?:>=|<=|>|<|=|~|\^)?\s*v?[0-9xX*]+(?:\.[0-9xX*]+)*").unwrap());
    let Some(ver) = parse_version(version) else { return true };
    if constraint.trim().is_empty() {
        return true;
    }
    constraint.split("||").any(|alt| tok.find_iter(alt).all(|t| cmp_ok(ver, t.as_str())))
}

pub fn newer(a: &str, b: &str) -> bool {
    matches!((parse_version(a), parse_version(b)), (Some(x), Some(y)) if x > y)
}

// ---------------------------------------------------------------- updates
#[derive(Debug, Clone)]
pub struct UpdateInfo {
    pub current: String,
    pub latest: ForgeVersion,
}

/// installed = [(forge mod id, installed version)] -> {mod id: update}.
pub fn check_updates(installed: &[(u64, String)], spt_version: &str) -> FResult<HashMap<u64, UpdateInfo>> {
    let pairs: Vec<String> = installed.iter().filter(|(i, v)| *i != 0 && !v.is_empty()).map(|(i, v)| format!("{i}:{v}")).collect();
    let mut out = HashMap::new();
    for chunk in pairs.chunks(40) {
        let mut p: Vec<(&str, String)> = vec![("mods", chunk.join(","))];
        if !spt_version.is_empty() {
            p.push(("spt_version", spt_version.to_string()));
        }
        let d = api_get("/mods/updates", &p)?;
        let ups = d.get("data").and_then(|x| x.get("updates")).and_then(|x| x.as_array()).cloned().unwrap_or_default();
        for u in ups {
            let cur = u.get("current_version").cloned().unwrap_or(Value::Null);
            let rec = u.get("recommended_version").cloned().unwrap_or(Value::Null);
            let mid = n(&cur, "mod_id");
            if mid != 0 && !s(&rec, "link").is_empty() {
                out.insert(mid, UpdateInfo { current: s(&cur, "version"), latest: ForgeVersion::from_api(&rec) });
            }
        }
    }
    Ok(out)
}

// ---------------------------------------------------------------- download
const ARCHIVE_MAGIC: [&[u8]; 5] = [b"PK\x03\x04", b"7z\xbc\xaf\x27\x1c", b"Rar!\x1a\x07", b"\x1f\x8b", b"MZ"];

fn filename_from(cd: &str, url: &str, fallback: &str) -> String {
    static FN: OnceLock<Regex> = OnceLock::new();
    let r = FN.get_or_init(|| Regex::new(r#"(?i)filename\*?=(?:UTF-8'')?"?([^";]+)"?"#).unwrap());
    let mut name = r.captures(cd).map(|c| c[1].to_string()).unwrap_or_default();
    if name.is_empty() {
        name = url.split('?').next().unwrap_or("").rsplit('/').next().unwrap_or("").to_string();
    }
    name = percent_decode(&name);
    let name = safe_folder_name(&name);
    static EXT: OnceLock<Regex> = OnceLock::new();
    let ext = EXT.get_or_init(|| Regex::new(r"(?i)\.(zip|7z|rar|tar|gz|tgz|xz|dll)$").unwrap());
    if ext.is_match(&name) { name } else { fallback.to_string() }
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Free space on the drive holding `p` (None if unknown).
pub fn free_space(p: &Path) -> Option<u64> {
    #[cfg(unix)]
    {
        use std::ffi::CString;
        use std::os::unix::ffi::OsStrExt;
        let c = CString::new(p.as_os_str().as_bytes()).ok()?;
        let mut st: libc::statvfs = unsafe { std::mem::zeroed() };
        if unsafe { libc::statvfs(c.as_ptr(), &mut st) } == 0 {
            return Some(st.f_bavail as u64 * st.f_frsize as u64);
        }
        None
    }
    #[cfg(windows)]
    {
        let _ = p;
        None
    }
}

/// Download a mod file into `dest_dir`. Progress gets (done, total).
pub fn download(url: &str, dest_dir: &Path, fallback: &str, progress: &dyn Fn(u64, u64), cancel: &Arc<AtomicBool>) -> FResult<PathBuf> {
    std::fs::create_dir_all(dest_dir).map_err(|e| ForgeError::Msg(e.to_string()))?;
    if cancel.load(Ordering::Relaxed) {
        return Err(ForgeError::Cancelled);
    }
    let resp = agent(3600).get(url).header("Accept", "*/*").call().map_err(net_err)?;
    let status = resp.status().as_u16();
    if status >= 400 {
        return msg(format!("The download failed ({status})."));
    }
    let final_url = resp.get_uri().to_string();
    let header = |k: &str| resp.headers().get(k).and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
    let ctype = header("content-type").to_lowercase();
    let total: u64 = header("content-length").parse().unwrap_or(0);
    let cd = header("content-disposition");
    if total > MAX_DOWNLOAD {
        return msg(format!("That download is {}, over the {} limit.", human_size(total), human_size(MAX_DOWNLOAD)));
    }
    if total > 0 {
        let need = (total as f64 * 2.2) as u64 + 200 * 1024 * 1024; // archive + its unpacked copy
        if let Some(free) = free_space(dest_dir) {
            if free < need {
                return msg(format!("Not enough free disk space for this mod: it needs about {} (download + unpacking) but only {} is free on the drive holding {}.",
                    human_size(need), human_size(free), dest_dir.display()));
            }
        }
    }
    let mut reader = resp.into_body().into_with_config().limit(MAX_DOWNLOAD + 1).reader();
    let cut_off = |done: u64, e: std::io::Error| -> ForgeError {
        if total > 0 && done < total {
            ForgeError::Msg(format!("The download was cut off ({} of {}). Check your connection and try again.",
                human_size(done), human_size(total)))
        } else {
            ForgeError::Msg(format!("Download failed: {e}"))
        }
    };
    let mut first = vec![0u8; 64 * 1024];
    let mut got = 0;
    while got < first.len() {
        let k = reader.read(&mut first[got..]).map_err(|e| cut_off(got as u64, e))?;
        if k == 0 {
            break;
        }
        got += k;
    }
    first.truncate(got);
    let looks_html = ctype.contains("text/html") || {
        let t = String::from_utf8_lossy(&first[..first.len().min(64)]).trim_start().to_lowercase();
        t.starts_with("<!doctype") || t.starts_with("<html")
    };
    if looks_html && !ARCHIVE_MAGIC.iter().any(|m| first.starts_with(m)) {
        return Err(ForgeError::NeedsBrowser("This mod's download is hosted on another website (or needs you to be logged in), so it has to be downloaded in your browser.".into(), final_url));
    }
    let target = dest_dir.join(filename_from(&cd, &final_url, fallback));
    let mut out = std::fs::File::create(&target).map_err(|e| ForgeError::Msg(e.to_string()))?;
    let mut done: u64 = 0;
    let mut buf = vec![0u8; 1024 * 1024];
    let mut chunk = first;
    loop {
        if chunk.is_empty() {
            break;
        }
        out.write_all(&chunk).map_err(|e| ForgeError::Msg(format!("Couldn't save the download: {e}")))?;
        done += chunk.len() as u64;
        if done > MAX_DOWNLOAD {
            return msg(format!("That download went over the {} limit; stopped.", human_size(MAX_DOWNLOAD)));
        }
        progress(done, total);
        if cancel.load(Ordering::Relaxed) {
            return Err(ForgeError::Cancelled);
        }
        let k = reader.read(&mut buf).map_err(|e| cut_off(done, e))?;
        chunk = buf[..k].to_vec();
    }
    if done == 0 {
        return msg("The download was empty.");
    }
    if total > 0 && done < total {
        return msg(format!("The download was cut off ({} of {}). Check your connection and try again.", human_size(done), human_size(total)));
    }
    Ok(target)
}

/// Download into a fresh folder under `base_dir` (on the game's drive — /tmp is RAM on CachyOS).
pub fn download_to_temp(url: &str, fallback: &str, base_dir: &Path, progress: &dyn Fn(u64, u64), cancel: &Arc<AtomicBool>) -> FResult<PathBuf> {
    std::fs::create_dir_all(base_dir).map_err(|e| ForgeError::Msg(e.to_string()))?;
    let tmp = tempfile::Builder::new().prefix("dl_").tempdir_in(base_dir).map_err(|e| ForgeError::Msg(e.to_string()))?.keep();
    match download(url, &tmp, fallback, progress, cancel) {
        Ok(p) => Ok(p),
        Err(e) => {
            let _ = std::fs::remove_dir_all(&tmp);
            Err(e)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn constraints() {
        assert!(satisfies("3.0.2", "~3.0"));
        assert!(!satisfies("3.1.0", "~3.0"));
        assert!(satisfies("4.0.5", ">=4.0.0 <4.1.0"));
        assert!(!satisfies("4.1.0", ">=4.0.0 <4.1.0"));
        assert!(satisfies("4.1.6", "~4.1.3"));
        assert!(!satisfies("4.1.2", "~4.1.3"));
        assert!(satisfies("3.5.0", "^3.0.0"));
        assert!(!satisfies("4.0.0", "^3.0.0"));
        assert!(satisfies("3.0.9", "3.0.x"));
        assert!(satisfies("3.0", "3.0"));
        assert!(satisfies("2.0.0", "1.x || 2.x"));
        assert!(satisfies("3.0.0", "~3."));
        assert!(satisfies("1.0.0", ""));
        assert!(newer("4.5.1", "4.3.1"));
        assert!(!newer("4.3.1", "4.3.1"));
        let vs = vec![ForgeVersion { version: "2.0".into(), constraint: "~4.0".into(), ..Default::default() },
            ForgeVersion { version: "1.4".into(), constraint: "~3.0".into(), ..Default::default() }];
        let (b, ok) = best_addon_version(&vs, "3.0.1");
        assert_eq!((b.unwrap().version, ok), ("1.4".to_string(), true));
        let (b, ok) = best_addon_version(&vs, "9.0");
        assert_eq!((b.unwrap().version, ok), ("2.0".to_string(), false));
    }

    #[test]
    fn helpers() {
        assert_eq!(short_name("SAIN - Solarint's AI Modifications - Full AI Combat System Replacement"), "SAIN");
        assert_eq!(short_name("Short"), "Short");
        assert_eq!(html_to_text("<p>Hello</p><ul><li>One</li><li>Two &amp; three</li></ul>"), "Hello\n\n• One\n• Two & three");
        assert_eq!(filename_from("attachment; filename=\"Fake Mod 1.2.0.zip\"", "x", "f.zip"), "Fake Mod 1.2.0.zip");
        assert_eq!(filename_from("", "https://h/x/My%20Mod.7z?a=1", "f.zip"), "My Mod.7z");
        assert_eq!(filename_from("", "https://h/download/3", "f.zip"), "f.zip");
    }
}
