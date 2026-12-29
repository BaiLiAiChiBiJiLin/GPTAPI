use baili::startup;

fn main() -> anyhow::Result<()> {
    startup::configure()?;
    tokio::runtime::Runtime::new()?.block_on(async {
        let service = startup::launch(false).await?;
        println!(
            "GPT-API  {}\n首次打开请设置管理员账号与密码。\n本机数据目录  {}\n按 Ctrl+C 结束服务。",
            service.url,
            service.directory.display()
        );
        if let Some(task) = service.local {
            task.await??;
        }
        anyhow::Ok(())
    })
}
