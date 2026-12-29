use crate::{accounts, database, gateway::Gateway, router, AppState};
use anyhow::{bail, Context, Result};
use std::{
    env,
    fs::{self, File},
    path::PathBuf,
    time::Duration,
};
use tokio::net::TcpListener;

pub struct Service {
    pub url: String,
    pub directory: PathBuf,
    pub local: Option<tokio::task::JoinHandle<std::io::Result<()>>>,
}

pub fn directory() -> Result<PathBuf> {
    if let Some(value) = env::var_os("BAILI_DATA_DIR").filter(|v| !v.is_empty()) {
        return Ok(value.into());
    }
    Ok(directories::BaseDirs::new()
        .context("找不到用户目录")?
        .data_local_dir()
        .join("Baili"))
}

pub fn configure() -> Result<()> {
    // 只从 EXE 旁或开发脚本指定的路径读取，避免受任意工作目录影响。
    let file = match env::var_os("BAILI_ENV_FILE") {
        Some(v) => PathBuf::from(v),
        None => env::current_exe()?.with_file_name(".env"),
    };
    if file.is_file() {
        dotenvy::from_path(file).map_err(|_| anyhow::anyhow!("无法解析 .env，请检查配置格式"))?;
    }
    // Avoid passing a leftover environment secret to WebView subprocesses.
    env::remove_var("OPENAI_API_KEY");
    Ok(())
}

/// Start or attach to a local service. The desktop selector handles remote
/// connections separately so network sites never receive local credentials.
pub async fn launch(desktop: bool) -> Result<Service> {
    let directory = directory()?;
    fs::create_dir_all(&directory).context("无法创建 GPT-API 数据目录")?;
    let port: u16 = env::var("BAILI_PORT")
        .unwrap_or_else(|_| "9151".into())
        .parse()
        .context("BAILI_PORT 应为有效端口")?;
    if port == 0 {
        bail!("请设置非零端口")
    }
    let url = format!("http://127.0.0.1:{port}");
    let lock = File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(directory.join("service.lock"))?;
    let marker = directory.join("instance");
    if lock.try_lock().is_err() {
        if desktop {
            // 只复用已锁定同一数据目录、同一实例的本机服务。
            let expected = fs::read_to_string(marker)?;
            let client = reqwest::Client::builder()
                .no_proxy()
                .redirect(reqwest::redirect::Policy::none())
                .timeout(Duration::from_secs(3))
                .build()?;
            let info = client
                .get(format!("{url}/api/session"))
                .send()
                .await?
                .json::<serde_json::Value>()
                .await?;
            if info["instance_id"] == expected {
                let page = client
                    .get(format!("{url}/"))
                    .send()
                    .await?
                    .error_for_status()?
                    .text()
                    .await?;
                if page.contains("<title>白莉工作台</title>") {
                    bail!("旧版工作台仍在运行。请先保存编辑，退出旧版 Baili.exe 或 baili-server.exe，再选择本机服务。")
                }
                return Ok(Service {
                    url,
                    directory,
                    local: None,
                });
            }
        }
        bail!("当前数据目录已有服务在运行，请检查 {url} 或先关闭已有实例。");
    }
    let listener = TcpListener::bind(("127.0.0.1", port))
        .await
        .context("本机端口被占用，请检查 BAILI_PORT 设置")?;
    let db = database(directory.join("baili.db")).await?;
    let instance_id = accounts::init(&db).await.context("无法迁移本机数据库")?;
    let mut gateway = Gateway::new().context("请检查模型目录和价格配置")?;
    if !desktop {
        gateway.platform = accounts::platform::Manager::configured(&db, &gateway.vault)
            .await?
            .into();
    }
    fs::write(marker, &instance_id)?;
    let app = router(AppState {
        db,
        instance_id,
        gateway,
    });
    let local = Some(tokio::spawn(async move {
        let _lock = lock;
        axum::serve(listener, app).await
    }));
    Ok(Service {
        url,
        directory,
        local,
    })
}
