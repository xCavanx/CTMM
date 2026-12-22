//! "Is there a newer CTMM?" — looks at the latest release of the GitHub repository the program was
//! built from. The repository is only known in builds made by GitHub Actions (see build.rs).

use crate::forge::{self, ForgeError, FResult};
use crate::util::*;
use serde_json::Value;

/// A CTMM release on GitHub.
#[derive(Debug, Clone, Default)]
pub struct Release {
    /// e.g. "2.3.0" (the tag without its leading "v")
    pub version: String,
    pub tag: String,
    /// The release page.
    pub url: String,
    /// The release notes (Markdown).
    pub notes: String,
}

/// `owner/name` of the GitHub repository this program was built from ("" for local builds).
pub fn repo() -> &'static str {
    APP_REPO
}

/// Link to the repository's releases page, if known.
pub fn releases_url() -> Option<String> {
    (!APP_REPO.is_empty()).then(|| format!("https://github.com/{APP_REPO}/releases"))
}

/// Read GitHub's "latest release" answer.
pub fn parse_release(v: &Value) -> Option<Release> {
    let tag = v.get("tag_name")?.as_str()?.to_string();
    if v.get("draft").and_then(Value::as_bool).unwrap_or(false) || v.get("prerelease").and_then(Value::as_bool).unwrap_or(false) {
        return None;
    }
    Some(Release {
        version: tag.trim_start_matches(['v', 'V']).to_string(),
        url: v.get("html_url").and_then(Value::as_str).unwrap_or_default().to_string(),
        notes: v.get("body").and_then(Value::as_str).unwrap_or_default().to_string(),
        tag,
    })
}

/// Is `latest` newer than this program?
pub fn is_newer(latest: &Release) -> bool {
    forge::newer(&latest.version, APP_VERSION)
}

/// The latest release, if it's newer than this program. Ok(None) when up to date, when the
/// repository has no releases yet, or when this build doesn't know its repository.
pub fn check() -> FResult<Option<Release>> {
    if APP_REPO.is_empty() {
        return Ok(None);
    }
    #[cfg(debug_assertions)] // debug builds only: a local test server can stand in for GitHub
    let api = std::env::var("CTMM_TEST_UPDATE_API").unwrap_or_else(|_| "https://api.github.com".to_string());
    #[cfg(not(debug_assertions))]
    let api = "https://api.github.com".to_string();
    let url = format!("{api}/repos/{APP_REPO}/releases/latest");
    let mut resp = forge::agent(15).get(&url).header("Accept", "application/vnd.github+json").call()
        .map_err(|e| ForgeError::Msg(format!("Couldn't check for CTMM updates ({e}).")))?;
    let status = resp.status().as_u16();
    if status == 404 {
        return Ok(None); // no release yet
    }
    let body = resp.body_mut().read_to_string().map_err(|e| ForgeError::Msg(format!("Couldn't check for CTMM updates ({e}).")))?;
    if status >= 400 {
        return Err(ForgeError::Msg(format!("Couldn't check for CTMM updates (GitHub answered {status}).")));
    }
    let v: Value = serde_json::from_str(&body).unwrap_or(Value::Null);
    Ok(parse_release(&v).filter(is_newer))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_github_release() {
        let v = serde_json::json!({"tag_name": "v9.1.0", "html_url": "https://github.com/a/b/releases/tag/v9.1.0",
                                   "body": "### Added\n- x", "draft": false, "prerelease": false});
        let r = parse_release(&v).unwrap();
        assert_eq!((r.version.as_str(), r.tag.as_str()), ("9.1.0", "v9.1.0"));
        assert!(is_newer(&r));
        let old = Release { version: "1.0.0".into(), ..Default::default() };
        assert!(!is_newer(&old));
        let same = Release { version: APP_VERSION.into(), ..Default::default() };
        assert!(!is_newer(&same));
        assert!(parse_release(&serde_json::json!({"tag_name": "v9.9.9", "prerelease": true})).is_none());
        assert!(parse_release(&serde_json::json!({"message": "Not Found"})).is_none());
    }
}
