// Embeds the icon and version info in the Windows .exe, and records the GitHub repository.
fn main() {
    println!("cargo:rerun-if-changed=assets/icon.ico");
    // Builds made by GitHub Actions know their repository, so the app can check it for new releases.
    println!("cargo:rerun-if-env-changed=GITHUB_REPOSITORY");
    let repo = std::env::var("GITHUB_REPOSITORY").unwrap_or_default();
    let repo = if repo.chars().all(|c| c.is_ascii_alphanumeric() || "-_./".contains(c)) { repo } else { String::new() };
    println!("cargo:rustc-env=CTMM_REPO={repo}");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/icon.ico");
        res.set("ProductName", "CTMM - Cavan Tushonka Mod Manager");
        res.set("FileDescription", "CTMM - Cavan Tushonka Mod Manager");
        res.set("CompanyName", "Cavan Tushonka");
        if let Err(e) = res.compile() {
            println!("cargo:warning=couldn't embed the Windows icon: {e}");
        }
    }
}
