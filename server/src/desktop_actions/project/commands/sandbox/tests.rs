use super::super::{plan, run as run_command};
use super::*;
use std::{
    fs,
    net::{TcpListener, TcpStream},
};

fn temporary() -> tempfile::TempDir {
    tempfile::Builder::new()
        .prefix("gpt-api-test-")
        .tempdir_in(
            directories::BaseDirs::new()
                .unwrap()
                .data_local_dir()
                .join("Temp"),
        )
        .unwrap()
}

#[test]
fn rejects_hard_links_overlarge_files_and_secret_manifests() {
    let test = temporary();
    let target = test.path().join("package.json");
    fs::write(&target, r#"{"apiKey":"example"}"#).unwrap();
    let plan = plan("npm test").unwrap();
    let prepare = || {
        let dir = Directory::root(test.path()).unwrap();
        let out = temporary();
        stage::prepare(
            out.path(),
            &dir,
            &plan,
            &AtomicBool::new(false),
            Instant::now() + Duration::from_secs(5),
        )
        .unwrap_err()
    };
    assert!(prepare().contains("凭据"));
    fs::File::create(&target)
        .unwrap()
        .set_len(32 * 1024 * 1024 + 1)
        .unwrap();
    assert!(prepare().contains("32 MiB"));
    fs::write(&target, "{}").unwrap();
    fs::hard_link(&target, test.path().join("linked.json")).unwrap();
    assert!(prepare().contains("链接"));
}

#[test]
#[ignore = "Uses the installed Node + npm inside an ephemeral AppContainer"]
fn npm_in_container() {
    let test = temporary();
    let dir = Directory::root(test.path()).unwrap();
    fs::write(
        test.path().join("package.json"),
        r#"{"name":"fixture","version":"1.0.0","scripts":{
            "pretest":"node -e \"process.exit(1)\"",
            "test":"node test.js",
            "start":"node test.js",
            "dev":"node test.js",
            "build":"node test.js",
            "posttest":"node -e \"process.exit(1)\""
        }}"#,
    )
    .unwrap();
    fs::write(test.path().join("test.js"),r#"
        const f=require('fs');
        if(f.existsSync('.env')||f.existsSync('credentials.json'))throw Error('private files available');
        f.writeFileSync('test.js','replaced'); f.writeFileSync('created.txt','job');
        console.log('NPM_ISOLATED');"#).unwrap();
    fs::write(test.path().join(".env"), "sample").unwrap();
    fs::write(test.path().join("credentials.json"), "sample").unwrap();
    for command in ["npm test", "npm run build", "npm run dev", "npm start"] {
        let output = run_command(&dir, command, &AtomicBool::new(false)).unwrap();
        assert!(
            output.starts_with("退出码 0")
                && output.contains("NPM_ISOLATED")
                && output.contains("Windows AppContainer"),
            "{command}: {output}"
        );
        assert!(fs::read_to_string(test.path().join("test.js"))
            .unwrap()
            .contains("NPM_ISOLATED"));
        assert!(!test.path().join("created.txt").exists());
    }
}

#[test]
#[ignore = "Uses installed Rust stable, MSVC and Windows SDK in temporary directories"]
fn cargo_in_container() {
    let test = temporary();
    let dir = Directory::root(test.path()).unwrap();
    fs::write(
        test.path().join("Cargo.toml"),
        "[package]\nname='jobprobe'\nversion='1.0.0'\nedition='2021'\n",
    )
    .unwrap();
    fs::write(
        test.path().join("Cargo.lock"),
        "version=4\n[[package]]\nname='jobprobe'\nversion='1.0.0'\n",
    )
    .unwrap();
    fs::create_dir(test.path().join("src")).unwrap();
    fs::write(
        test.path().join("src").join("lib.rs"),
        r#"#[test] fn hello(){std::fs::write("new.txt","hello").unwrap();}"#,
    )
    .unwrap();
    fs::write(
        test.path().join("src").join("main.rs"),
        r#"fn main(){std::fs::write("new.txt","hello").unwrap();println!("RUN_ISOLATED");}"#,
    )
    .unwrap();
    for command in [
        "cargo check",
        "cargo test",
        "cargo build",
        "cargo build --release",
        "cargo run",
    ] {
        let output = run_command(&dir, command, &AtomicBool::new(false)).unwrap();
        assert!(
            output.starts_with("退出码 0") && output.contains("Windows AppContainer"),
            "{command}: {output}"
        );
        if command == "cargo run" {
            assert!(output.contains("RUN_ISOLATED"), "{output}");
        }
        assert!(!test.path().join("target").exists());
        assert!(!test.path().join("new.txt").exists());
    }
}

#[test]
fn child_in_profile() {
    if std::env::var("GPTAPI_TEST_SLEEP").as_deref() == Ok("1") {
        std::thread::sleep(Duration::from_secs(20));
        return;
    }
    let Ok(path) = std::env::var("GPTAPI_TEST_PRIVATE") else {
        return;
    };
    assert!(fs::read(&path).is_err());
    assert!(fs::OpenOptions::new().write(true).open(&path).is_err());
    let target: std::net::SocketAddr = std::env::var("GPTAPI_TEST_LOOPBACK")
        .unwrap()
        .parse()
        .unwrap();
    assert!(target.ip().is_loopback());
    assert!(TcpStream::connect_timeout(&target, Duration::from_millis(500)).is_err());
    fs::write("scratch.txt", "ok").unwrap();
    assert_eq!(fs::read_to_string("scratch.txt").unwrap(), "ok");
    println!("container test passed");
}

#[test]
fn actual_appcontainer_is_private_and_network_restricted() {
    let test = temporary();
    let secret = test.path().join("test.txt");
    fs::write(&secret, "outside").unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let profile = Profile::new().expect("AppContainer");
    let root = profile.directory().expect("AppContainer directory");
    for name in ["temp", "project", "bin", "home"] {
        fs::create_dir(root.join(name)).unwrap()
    }
    let exe = root.join("bin").join("probe.exe");
    fs::copy(std::env::current_exe().unwrap(), &exe).unwrap();
    let mut cmd = environment(&root, &exe).unwrap();
    cmd.env("GPTAPI_TEST_PRIVATE", &secret)
        .env("GPTAPI_TEST_LOOPBACK", addr.to_string())
        .args([
            "--exact",
            "desktop_actions::project::commands::sandbox::tests::child_in_profile",
            "--nocapture",
        ]);
    let text = profile
        .execute(
            &cmd,
            &AtomicBool::new(false),
            Instant::now() + Duration::from_secs(15),
        )
        .unwrap();
    assert!(
        text.starts_with("退出码 0") && text.contains("container test passed"),
        "{text}"
    );
    assert_eq!(fs::read_to_string(&secret).unwrap(), "outside");
    assert_eq!(
        fs::read_to_string(root.join("project").join("scratch.txt")).unwrap(),
        "ok"
    );
    drop(profile);
    assert!(!root.exists(), "AppContainer files were retained");
}

#[test]
fn timeout_and_user_stop_terminate_sandbox() {
    let profile = Profile::new().unwrap();
    let root = profile.directory().unwrap();
    for name in ["temp", "project", "bin", "home"] {
        fs::create_dir(root.join(name)).unwrap()
    }
    let exe = root.join("bin").join("probe.exe");
    fs::copy(std::env::current_exe().unwrap(), &exe).unwrap();
    let mut cmd = environment(&root, &exe).unwrap();
    cmd.env("GPTAPI_TEST_SLEEP", "1").args([
        "--exact",
        "desktop_actions::project::commands::sandbox::tests::child_in_profile",
        "--nocapture",
    ]);
    let stop = AtomicBool::new(false);
    let elapsed = Instant::now();
    let error = profile
        .execute(&cmd, &stop, Instant::now() + Duration::from_millis(300))
        .unwrap_err();
    assert!(error.contains("超时"), "{error}");
    std::thread::scope(|s| {
        s.spawn(|| {
            std::thread::sleep(Duration::from_millis(250));
            stop.store(true, std::sync::atomic::Ordering::Release);
        });
        let error = profile
            .execute(&cmd, &stop, Instant::now() + Duration::from_secs(10))
            .unwrap_err();
        assert!(error.contains("停止"), "{error}");
    });
    assert!(elapsed.elapsed() < Duration::from_secs(6));
}
