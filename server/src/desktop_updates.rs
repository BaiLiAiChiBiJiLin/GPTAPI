mod github;

pub(super) fn check(repo: &str, check: bool) -> Result<serde_json::Value, String> {
    let repo = github::repository(repo)?;
    let version = option_env!("GPT_API_MSI_VERSION").unwrap_or("0.0.0");
    let latest = if check {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|_| "无法启动更新检查")?
            .block_on(github::check(&repo, version))?
    } else {
        None
    };
    Ok(serde_json::json!({"repo":repo,"latest":latest,"version":version}))
}
