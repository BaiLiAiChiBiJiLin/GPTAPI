//! Exercise the built server in a throwaway directory without using a model key.
use anyhow::{ensure, Context};
use reqwest::StatusCode;
use serde_json::{json, Value};
use std::{
    net::TcpListener,
    process::{Child, Command, Stdio},
    time::Duration,
};

struct Running(Child);
impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

async fn run(
    temp: &tempfile::TempDir,
    origin: Option<&str>,
    setup_code: Option<&str>,
) -> anyhow::Result<(Running, reqwest::Client, String)> {
    let port = TcpListener::bind("127.0.0.1:0")?.local_addr()?.port();
    let base = format!("http://127.0.0.1:{port}");
    let exe = option_env!("CARGO_BIN_EXE_baili-server").context("Missing service binary")?;
    let mut command = Command::new(exe);
    command
        .env_remove("OPENAI_API_KEY")
        .env_remove("GPT_API_VAULT_KEY_FILE")
        .env_remove("GPT_API_OPENAI_ADMIN_KEY_FILE")
        .env_remove("GPT_API_OPENAI_PROJECT_ID")
        .env_remove("GPT_API_SETUP_CODE")
        .env_remove("BAILI_ORIGIN")
        .env_remove("BAILI_MODELS")
        .env("BAILI_ENV_FILE", temp.path().join("absent.env"))
        .env("BAILI_DATA_DIR", temp.path())
        .env("BAILI_PORT", port.to_string())
        .stdout(Stdio::null());
    if let Some(origin) = origin {
        command.env("BAILI_ORIGIN", origin);
    }
    if let Some(setup_code) = setup_code {
        command.env("GPT_API_SETUP_CODE", setup_code);
    }
    let isolated_key = temp.path().join("synthetic.key");
    if isolated_key.is_file() {
        command.env("GPT_API_VAULT_KEY_FILE", isolated_key);
    }
    let admin_key = temp.path().join("fake-admin.key");
    if admin_key.is_file() {
        command
            .env("GPT_API_OPENAI_ADMIN_KEY_FILE", admin_key)
            .env("GPT_API_OPENAI_PROJECT_ID", "proj_test_only");
    }
    let mut service = Running(command.spawn()?);
    let http = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(8))
        .build()?;
    for _ in 0..100 {
        ensure!(
            service.0.try_wait()?.is_none(),
            "server exited during startup"
        );
        if http.get(format!("{base}/api/session")).send().await.is_ok() {
            return Ok((service, http, base));
        }
        tokio::time::sleep(Duration::from_millis(60)).await;
    }
    anyhow::bail!("server did not start")
}

async fn sign_in(request: reqwest::RequestBuilder) -> anyhow::Result<(String, Value)> {
    let response = request.send().await?.error_for_status()?;
    let cookie = response.headers()["set-cookie"]
        .to_str()?
        .split(';')
        .next()
        .unwrap()
        .to_owned();
    Ok((cookie, response.json().await?))
}

#[tokio::test]
async fn local_server_without_keys() -> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    let (_service, http, base) = run(&temp, None, None).await?;
    let init: Value = http
        .get(format!("{base}/api/session"))
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    ensure!(
        init["initialized"] == false
            && init["team_available"] == false
            && init["setup_code_required"] == false
    );
    let (cookie, user) = sign_in(
        http.post(format!("{base}/api/setup"))
            .header("Origin", &base)
            .json(&json!({"username":"qa","password":uuid::Uuid::new_v4().to_string()})),
    )
    .await?;
    ensure!(user["user"]["role"] == "admin");
    ensure!(user["openai_admin"] == false);
    ensure!(user["user"]["budget_mode"] == "platform" && user["team_available"] == false);
    ensure!(user["user"].get("quota").is_none() && user["user"].get("image_quota").is_none());
    let post = |endpoint: &str| {
        http.post(format!("{base}/api/{endpoint}"))
            .header("Origin", &base)
            .header("Cookie", &cookie)
            .header("X-CSRF-Token", user["csrf"].as_str().unwrap())
    };
    let no_key=post("chat").json(&json!({
        "source":"team","model":user["models"][0]["id"],"request_id":uuid::Uuid::new_v4().to_string(),
        "instructions":"","search":false,"messages":[{"role":"user","content":"offline"}],"attachments":[]
    })).send().await?;
    ensure!(no_key.status() == StatusCode::FORBIDDEN && no_key.text().await?.contains("Key"));
    let session = || {
        http.get(format!("{base}/api/session"))
            .header("Cookie", &cookie)
    };
    ensure!(session().send().await?.json::<Value>().await?["user"]["used"] == 0);
    post("logout")
        .json(&json!({}))
        .send()
        .await?
        .error_for_status()?;
    ensure!(session().send().await?.json::<Value>().await?["user"].is_null());
    Ok(())
}

// Exercise the actual server's opt-in and credential separation. No upstream
// operations are triggered. Even the generated test Admin Key must stay local.
#[tokio::test]
async fn project_admin_file_only_enables_initialized_https_server() -> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    let host = "192.0.2.27:8443";
    let origin = format!("https://{host}");
    let admin_key = format!("sk-admin-fake-{}", uuid::Uuid::new_v4());
    let creds = json!({"username":"test_owner","password":uuid::Uuid::new_v4().to_string()});
    let (first, http, base) = run(&temp, None, None).await?;
    sign_in(http.post(format!("{base}/api/setup")).json(&creds)).await?;
    drop(first);
    for (name, value) in [
        ("synthetic.key", "2a".repeat(32)),
        ("fake-admin.key", admin_key.clone()),
    ] {
        let path = temp.path().join(name);
        std::fs::write(&path, value)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
        }
    }
    ensure!(run(&temp, None, None).await.is_err());
    let (_service, http, base) = run(&temp, Some(&origin), None).await?;
    let anon: Value = http
        .get(format!("{base}/api/session"))
        .header("host", host)
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    ensure!(anon["openai_admin"] == false);
    let post = |endpoint: &str| {
        http.post(format!("{base}/api/{endpoint}"))
            .header("host", host)
            .header("origin", &origin)
    };
    let (cookie, owner) = sign_in(post("login").json(&creds)).await?;
    ensure!(owner["openai_admin"] == true && !owner.to_string().contains(&admin_key));
    let denied = post("users")
        .header("Cookie", cookie)
        .header("X-CSRF-Token", owner["csrf"].as_str().unwrap())
        .json(
            &json!({"username":"alice","password":uuid::Uuid::new_v4().to_string(),
            "budget_mode":"platform","member_key":admin_key,"models":[],
            "images":false,"search":false}),
        )
        .send()
        .await?;
    ensure!(
        denied.status() == StatusCode::BAD_REQUEST && !denied.text().await?.contains(&admin_key)
    );
    Ok(())
}

// Exercise the non-test vault loader using only a throwaway secret and dummy
// credentials. There is deliberately no chat request to a real endpoint.
#[tokio::test]
async fn admin_binding_survives_restart_without_plaintext_in_sqlite() -> anyhow::Result<()> {
    use std::fs;
    let temp = tempfile::tempdir()?;
    let path = temp.path().join("synthetic.key");
    let master = format!(
        "{}{}",
        uuid::Uuid::new_v4().simple(),
        uuid::Uuid::new_v4().simple()
    );
    fs::write(&path, &master)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600))?;
    }
    let (service, http, base) = run(&temp, None, None).await?;
    let creds = json!({"username":"admin","password":uuid::Uuid::new_v4().to_string()});
    let (cookie, admin) = sign_in(http.post(format!("{base}/api/setup")).json(&creds)).await?;
    ensure!(admin["key_management"] == true && admin["mock"] == false);
    let dummy = format!("sk-local-invalid-{}", uuid::Uuid::new_v4());
    let input = json!({
        "username":"editor","password":uuid::Uuid::new_v4().to_string(),
        "budget_mode":"platform","member_key":dummy,"models":[admin["models"][0]["id"]],
        "images":false,"search":false
    });
    let response = http
        .post(format!("{base}/api/users"))
        .header("Cookie", &cookie)
        .header("X-CSRF-Token", admin["csrf"].as_str().unwrap())
        .json(&input)
        .send()
        .await?
        .error_for_status()?
        .json::<Value>()
        .await?;
    ensure!(response == json!({"ok":true}));
    drop(service);
    let (_service, http, base) = run(&temp, None, None).await?;
    let (cookie, _) = sign_in(http.post(format!("{base}/api/login")).json(&creds)).await?;
    let users = http
        .get(format!("{base}/api/users"))
        .header("Cookie", cookie)
        .send()
        .await?
        .error_for_status()?
        .json::<Value>()
        .await?;
    ensure!(users[1]["key_bound"] == true && users[1]["budget_mode"] == "platform");
    ensure!(!users.to_string().contains(&dummy));
    for entry in fs::read_dir(temp.path())? {
        let entry = entry?;
        if entry.file_name().to_string_lossy().starts_with("baili.db") {
            let bytes = fs::read(entry.path())?;
            for value in [&dummy, &master] {
                ensure!(
                    !bytes
                        .windows(value.len())
                        .any(|chunk| chunk == value.as_bytes()),
                    "unexpected plaintext"
                );
            }
        }
    }
    Ok(())
}

#[tokio::test]
async fn remote_team_changes_reach_live_sessions_and_survive_restart() -> anyhow::Result<()> {
    async fn member(request: reqwest::RequestBuilder) -> anyhow::Result<Value> {
        request
            .send()
            .await?
            .error_for_status()?
            .json::<Vec<Value>>()
            .await?
            .into_iter()
            .find(|u| u["username"] == "alice")
            .context("missing member")
    }

    let temp = tempfile::tempdir()?;
    let host = "192.0.2.27:8443";
    let origin = format!("https://{host}");
    let code = "ab".repeat(24);
    let master = temp.path().join("synthetic.key");
    std::fs::write(&master, "b4".repeat(32))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(master, std::fs::Permissions::from_mode(0o600))?;
    }
    let (service, http, base) = run(&temp, Some(&origin), Some(&code)).await?;
    let post = |path: &str| {
        http.post(format!("{base}/api/{path}"))
            .header("host", host)
            .header("origin", &origin)
    };
    let get = |path: &str, cookie: &str| {
        http.get(format!("{base}/api/{path}"))
            .header("host", host)
            .header("cookie", cookie)
    };
    let write = |path: &str, session: &(String, Value)| {
        post(path)
            .header("cookie", &session.0)
            .header("x-csrf-token", session.1["csrf"].as_str().unwrap())
    };
    let owner = json!({"username":"owner","password":uuid::Uuid::new_v4().to_string()});
    let first = sign_in(post("setup").header("x-setup-code", &code).json(&owner)).await?;
    let second = sign_in(post("login").json(&owner)).await?;
    ensure!(first.0 != second.0);

    let password = uuid::Uuid::new_v4().to_string();
    write("users", &first)
        .json(&json!({
            "username":"alice","password":password,"member_key":"sk-synthetic-test-only-alice",
            "models":[],"search":false,"images":false
        }))
        .send()
        .await?
        .error_for_status()?;
    let initial =
        sign_in(post("login").json(&json!({"username":"alice","password":password}))).await?;
    let (alice, _) = sign_in(write("password", &initial).json(&json!({
        "old_password":password,"new_password":uuid::Uuid::new_v4().to_string()
    })))
    .await?;
    let before = member(get("users", &second.0)).await?;
    ensure!(
        before["budget_mode"] == "platform"
            && before["key_bound"] == true
            && before["must_change"] == false
    );
    let path = format!("users/{}", before["id"].as_str().unwrap());
    let mut edit = json!({
        "revision":before["revision"],"enabled":true,"budget_mode":"monthly","monthly_micros":77_000_000,
        "models":[second.1["models"][0]["id"]],"search":true,"images":true
    });
    let update = |admin: &(String, Value), edit: &Value| write(&path, admin).json(edit).send();
    update(&second, &edit).await?.error_for_status()?;
    let updated = member(get("users", &first.0)).await?;
    for key in [
        "budget_mode",
        "monthly_micros",
        "models",
        "search",
        "images",
    ] {
        assert_eq!(updated[key], edit[key], "{key}");
    }
    let live: Value = get("session", &alice)
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    assert_eq!(live["user"], updated);

    edit["enabled"] = json!(false);
    edit["revision"] = updated["revision"].clone();
    update(&first, &edit).await?.error_for_status()?;
    ensure!(get("usage", &alice).send().await?.status() == StatusCode::UNAUTHORIZED);
    let disabled = member(get("users", &second.0)).await?;
    ensure!(disabled["enabled"] == false);

    // Re-enabling the account must never revive its old session.
    edit["enabled"] = json!(true);
    edit["revision"] = disabled["revision"].clone();
    update(&second, &edit).await?.error_for_status()?;
    ensure!(get("usage", &alice).send().await?.status() == StatusCode::UNAUTHORIZED);
    drop(service);

    let (_service, http, base) = run(&temp, Some(&origin), None).await?;
    let users = http
        .get(format!("{base}/api/users"))
        .header("host", host)
        .header("cookie", &second.0);
    let mut expected = updated;
    expected["revision"] = json!(expected["revision"].as_i64().unwrap() + 2);
    assert_eq!(member(users).await?, expected);
    Ok(())
}

#[tokio::test]
async fn first_remote_admin_requires_code_and_exact_host() -> anyhow::Result<()> {
    // Only the loopback child process is contacted. Host and Origin simulate
    // requests arriving through a TLS-terminating proxy at a custom port.
    let temp = tempfile::tempdir()?;
    let host = "192.0.2.27:8443";
    let origin = format!("https://{host}");
    let code = "ab".repeat(24);
    let body = json!({"username":"owner","password":uuid::Uuid::new_v4().to_string()});
    let (_service, http, base) = run(&temp, Some(&origin), Some(&code)).await?;
    let session = || http.get(format!("{base}/api/session")).header("host", host);
    let setup = || {
        http.post(format!("{base}/api/setup"))
            .header("host", host)
            .header("origin", &origin)
            .header("x-forwarded-proto", "https")
            .json(&body)
    };
    let state: Value = session().send().await?.error_for_status()?.json().await?;
    ensure!(state["initialized"] == false && state["setup_code_required"] == true);
    ensure!(!state.to_string().contains(&code));
    ensure!(
        http.get(format!("{base}/api/session"))
            .send()
            .await?
            .status()
            == StatusCode::FORBIDDEN
    );
    ensure!(setup().send().await?.status() == StatusCode::FORBIDDEN);
    let bad = setup()
        .header("x-setup-code", "cd".repeat(24))
        .send()
        .await?;
    ensure!(bad.status() == StatusCode::FORBIDDEN && !bad.text().await?.contains(&code));
    let success = setup()
        .header("x-setup-code", &code)
        .send()
        .await?
        .error_for_status()?;
    ensure!(success.headers()["set-cookie"]
        .to_str()?
        .contains("; Secure"));
    let login: Value = success.json().await?;
    ensure!(login["user"]["role"] == "admin" && login["setup_code_required"] == false);
    ensure!(setup().header("x-setup-code", &code).send().await?.status() == StatusCode::CONFLICT);
    let state: Value = session().send().await?.error_for_status()?.json().await?;
    ensure!(state["initialized"] == true && state["setup_code_required"] == false);
    Ok(())
}

#[tokio::test]
async fn loopback_cannot_bypass_setup_code() -> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    let code = "0e".repeat(24);
    let (_service, http, base) = run(&temp, None, Some(&code)).await?;
    let setup = || {
        http.post(format!("{base}/api/setup"))
            .header("origin", &base)
            .json(&json!({"username":"owner","password":uuid::Uuid::new_v4().to_string()}))
    };
    ensure!(setup().send().await?.status() == StatusCode::FORBIDDEN);
    setup()
        .header("x-setup-code", &code)
        .send()
        .await?
        .error_for_status()?;
    Ok(())
}
