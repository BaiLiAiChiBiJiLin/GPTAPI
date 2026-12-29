use reqwest::StatusCode;
use serde::Deserialize;
use std::time::Duration;

const MAX_RESPONSE: usize = 1024 * 1024;
const TOO_LARGE: &str = "GitHub 发布信息超过 1 MiB，已停止检查。";

pub(super) fn repository(input: &str) -> Result<String, String> {
    const BAD: &str = "请填写 GitHub 公开仓库 owner/name 或 https://github.com/owner/name。";
    // Validate literal segments before URL construction. URL parsing could normalize traversal.
    let path = match input.strip_prefix("https://github.com/") {
        Some(url) => {
            let path = url.strip_suffix('/').unwrap_or(url);
            path.strip_suffix(".git").unwrap_or(path)
        }
        None => input.strip_suffix('/').unwrap_or(input),
    };
    let (owner, name) = path.split_once('/').ok_or(BAD)?;
    if !(1..=39).contains(&owner.len())
        || !owner
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        || owner.starts_with('-')
        || owner.ends_with('-')
        || owner.contains("--")
        || !(1..=100).contains(&name.len())
        || matches!(name, "." | "..")
        || name.to_ascii_lowercase().ends_with(".git")
        || !name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
    {
        return Err(BAD.into());
    }
    Ok(path.to_owned())
}

type Version = (u8, u8, u16);

fn version(tag: &str) -> Result<Version, String> {
    const BAD: &str = "版本必须是 0.0.1 至 255.255.65534 之间的三段正式 MSI 版本。";
    let raw = tag.strip_prefix('v').unwrap_or(tag);
    let mut parts = raw.split('.');
    let mut next = || parts.next().ok_or(BAD);
    let v: Version = (
        next()?.parse().map_err(|_| BAD)?,
        next()?.parse().map_err(|_| BAD)?,
        next()?.parse().map_err(|_| BAD)?,
    );
    if v == (0, 0, 0) || v.2 == u16::MAX || format!("{}.{}.{}", v.0, v.1, v.2) != raw {
        return Err(BAD.into());
    }
    Ok(v)
}

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    draft: bool,
    prerelease: bool,
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    state: String,
    size: u64,
}

fn available(body: &[u8], current: Version) -> Result<Option<String>, String> {
    let release: Release = serde_json::from_slice(body).map_err(|_| "GitHub 发布信息格式异常。")?;
    if release.draft || release.prerelease {
        return Err("GitHub 返回的版本不是正式发布版。".into());
    }
    let latest = version(&release.tag_name)?;
    if latest <= current {
        return Ok(None);
    }
    let number = release.tag_name.trim_start_matches('v');
    let msi = format!("GPT-API-{number}-x64.msi");
    for filename in [&msi, &format!("{msi}.sha256")] {
        let mut matching = release.assets.iter().filter(|a| &a.name == filename);
        if !matching
            .next()
            .is_some_and(|a| a.state == "uploaded" && a.size > 0)
            || matching.next().is_some()
        {
            return Err(format!(
                "GitHub 发布文件缺失、重复或上传未完成，请检查 {filename}。"
            ));
        }
    }
    Ok(Some(number.to_owned()))
}

fn check_status(status: StatusCode) -> Result<(), String> {
    match status {
        StatusCode::OK => Ok(()),
        StatusCode::NOT_FOUND => Err("尚未找到正式版本，请确认仓库公开且已发布正式版。".into()),
        StatusCode::FORBIDDEN | StatusCode::TOO_MANY_REQUESTS => {
            Err("GitHub 暂时限制了访问。可打开发布页查看，或稍后重试。".into())
        }
        s if s.is_redirection() => Err("GitHub 返回重定向，请检查仓库地址。".into()),
        s => Err(format!("检查 GitHub 更新失败（HTTP {}）。", s.as_u16())),
    }
}

fn network_error(error: reqwest::Error) -> String {
    if error.is_timeout() {
        "检查 GitHub 更新超时，请稍后重试。"
    } else {
        "无法读取 GitHub 发布信息，请检查网络。"
    }
    .into()
}

pub(super) async fn check(repo: &str, current: &str) -> Result<Option<String>, String> {
    let repo = repository(repo)?;
    let current = version(current)?;
    let client = reqwest::Client::builder()
        .https_only(true)
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .retry(reqwest::retry::never())
        .connect_timeout(Duration::from_secs(4))
        .timeout(Duration::from_secs(12))
        .user_agent("GPT-API-Updater")
        .build()
        .map_err(network_error)?;
    let mut response = client
        .get(format!(
            "https://api.github.com/repos/{repo}/releases/latest"
        ))
        .header(reqwest::header::ACCEPT, "application/vnd.github+json")
        .send()
        .await
        .map_err(network_error)?;
    check_status(response.status())?;
    if response
        .content_length()
        .is_some_and(|size| size > MAX_RESPONSE as u64)
    {
        return Err(TOO_LARGE.into());
    }
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(network_error)? {
        if chunk.len() > MAX_RESPONSE - body.len() {
            return Err(TOO_LARGE.into());
        }
        body.extend_from_slice(&chunk);
    }
    available(&body, current)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};

    fn release() -> Value {
        json!({
            "tag_name":"v1.10.3", "draft":false, "prerelease":false,
            "assets":[
                {"name":"GPT-API-1.10.3-x64.msi","state":"uploaded","size":24000,
                 "browser_download_url":"https://other.invalid/arbitrary"},
                {"name":"GPT-API-1.10.3-x64.msi.sha256","state":"uploaded","size":90}
            ]
        })
    }

    #[test]
    fn literal_repository_only() {
        let id = "my-org/GPT_API.2";
        assert_eq!(repository(id).unwrap(), id);
        assert_eq!(
            repository(&format!("https://github.com/{id}/")).unwrap(),
            id
        );
        assert_eq!(
            repository("https://github.com/BaiLiAiChiBiJiLin/GPTAPI.git").unwrap(),
            "BaiLiAiChiBiJiLin/GPTAPI"
        );
        for invalid in [
            "https://github.com.evil.test/org/app",
            "http://github.com/org/app",
            "https://github.com@evil.test/org/app",
            "https://me@github.com/org/app",
            "https://github.com:443/org/app",
            "git@github.com:org/app",
            "org/app.git",
            "https://github.com/org/app.git.git",
            "https://github.com/org/..git",
            "https://github.com/org/app.git/releases",
            "org/",
            "/app",
            "org/..",
            "org/.",
            "org/%2e%2e",
            "org/x/../y",
            "org/x//",
            "org/x?ref=y",
            "org/x#main",
            "org/x\\y",
            "org/x\r\n",
        ] {
            assert!(repository(invalid).is_err(), "{invalid}");
        }
    }

    #[test]
    fn windows_version_bounds_and_order() {
        assert_eq!(version("v255.255.65534").unwrap(), (255, 255, 65534));
        for bad in [
            "0.0.0",
            "256.1.1",
            "1.256.1",
            "1.1.65536",
            "1.1.65535",
            "01.2.3",
            "+1.2.3",
            "1.2.3.4",
            "1.2",
            "vv1.2.3",
            "1.2.3-beta",
            "1.2.3+build",
            "1.2.3 ",
        ] {
            assert!(version(bad).is_err(), "{bad}");
        }
        let body = release().to_string();
        assert_eq!(
            available(body.as_bytes(), (1, 9, 999)).unwrap().as_deref(),
            Some("1.10.3")
        );
        assert_eq!(available(body.as_bytes(), (1, 10, 3)).unwrap(), None);
        assert_eq!(available(body.as_bytes(), (2, 0, 0)).unwrap(), None);
    }

    #[test]
    fn team_release_is_visible_to_older_clients_only() {
        let body = json!({
            "tag_name":"v2.0.1", "draft":false, "prerelease":false,
            "assets":[
                {"name":"GPT-API-2.0.1-x64.msi","state":"uploaded","size":4124672},
                {"name":"GPT-API-2.0.1-x64.msi.sha256","state":"uploaded","size":89}
            ]
        })
        .to_string();
        assert_eq!(
            available(body.as_bytes(), (2, 0, 0)).unwrap().as_deref(),
            Some("2.0.1")
        );
        assert_eq!(available(body.as_bytes(), (2, 0, 1)).unwrap(), None);
        assert_eq!(available(body.as_bytes(), (2, 0, 2)).unwrap(), None);
        assert_ne!(
            check_status(StatusCode::NOT_FOUND),
            check_status(StatusCode::FORBIDDEN)
        );
    }

    // Explicit opt-in only. A fresh install and an existing 2.0.0 user both
    // use this public release feed. No authenticated GitHub session required.
    #[tokio::test]
    #[ignore = "requires live GitHub access after publishing the release"]
    async fn live_team_public_update() {
        let expected = std::env::var("GPT_API_MSI_VERSION").expect("set the published version");
        let found = check("BaiLiAiChiBiJiLin/GPTAPI", "2.0.0").await.unwrap();
        assert_eq!(found.as_deref(), Some(expected.as_str()));
    }

    #[test]
    fn stable_release_requires_both_complete_assets() {
        let rejected = |r: Value| assert!(available(r.to_string().as_bytes(), (1, 0, 0)).is_err());
        for field in ["draft", "prerelease"] {
            let mut r = release();
            r[field] = json!(true);
            rejected(r);
        }
        for i in 0..2 {
            for (field, value) in [
                ("state", json!("starter")),
                ("size", json!(0)),
                ("name", json!("other")),
            ] {
                let mut r = release();
                r["assets"][i][field] = value;
                rejected(r);
            }
            let mut r = release();
            r["assets"]
                .as_array_mut()
                .unwrap()
                .push(release()["assets"][i].clone());
            rejected(r);
        }
        assert!(available(b"{}", (1, 0, 0)).is_err());
    }

    #[test]
    fn reject_redirects_and_errors() {
        for code in [204, 301, 302, 307, 308, 403, 404, 429, 500] {
            assert!(check_status(StatusCode::from_u16(code).unwrap()).is_err());
        }
        assert!(check_status(StatusCode::OK).is_ok());
    }
}
