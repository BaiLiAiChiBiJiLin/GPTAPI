# Windows 原生客户端更新

登录页选择「检查更新」，也可以按 Ctrl + Shift + U。2.0.1 起首次启动默认从 [BaiLiAiChiBiJiLin/GPTAPI](https://github.com/BaiLiAiChiBiJiLin/GPTAPI/releases) 检查更新。已保存的自定义仓库、手动关停或清空设置均保留。2.0.0 仍需先填写上述仓库名，或从发布页手动安装 2.0.2 或更新版本。

1. 点「恢复默认」会填入团队仓库。确认自动检查开关后点「保存设置」。也可手动填写经过核实的公开仓库名 `owner/name`、HTTPS 仓库地址或 GitHub HTTPS 克隆地址。
2. 默认启用自动检查。首次启动和切换仓库后自动检查，运行中每隔 24 小时再次检查。为避免频繁访问，启动或保存同一仓库时，1 小时内不重复自动检查。手动检查不受此限制。电脑休眠期间不会唤醒设备。取消勾选并保存后，仍可使用「立即检查」。留空并保存会清除仓库和检查记录。
3. 检测到新版会显示版本号。选择「打开发布页」可在默认浏览器中访问该仓库的 GitHub Releases 页面。程序不会自动下载或安装。网络、仓库或版本异常时保留上次成功记录，并显示原因。遇到访问频率限制时可直接点「打开发布页」查看。

设置保存在当前 Windows 用户的 `%LOCALAPPDATA%\GPT-API\updates.json`，包含仓库标识、自动检查开关、尝试与成功检查时间和可用版本。同一 Windows 用户下的工作台账号共享这些设置。保存时先写入同目录临时文件，再原子替换。检查使用 Rust 引擎匿名请求公开的最新正式发布信息，不传团队账号、对话或 API Key。

## 发布要求

2.1.0 起团队仓库公开经检查的源码与示例配置，正式版附 MSI 和校验文件。不要提交本地数据、生产配置或密钥。客户端匿名读取发布信息，需要仓库保持公开。上传前检查 MSI 内置站点地址可公开，核验安装包及同名校验文件。

检查使用 [GitHub 最新正式发布接口](https://docs.github.com/en/rest/releases/releases#get-the-latest-release)。仓库的最新正式 Release 使用三段版本号，如 `v2.1.1` 或 `2.1.1`。发布时需要同时上传 `GPT-API-2.1.1-x64.msi` 和 `GPT-API-2.1.1-x64.msi.sha256`，每个文件仅一份且已上传完成。程序按数字比较版本并忽略预发布版，拒绝重定向。收到更新提示后仍需核对发布者，并在手动安装前核实 SHA-256。

```powershell
$msi = '.\GPT-API-2.1.1-x64.msi'
$hash = ((Get-Content -LiteralPath "$msi.sha256" -Raw) -split '\s+')[0]
if ((Get-FileHash -LiteralPath $msi -Algorithm SHA256).Hash -ne $hash) {
    throw 'SHA-256 mismatch'
}
```

## 发布后验证

在项目根目录运行以下命令，版本号使用已发布的最新版本。脚本匿名核对 GitHub 上的发布类型、版本、文件名、大小和摘要。加上 `-Download` 会在 `output/release-check-<随机标识>/` 中下载两个文件并与本地发布物比对，不执行安装。

```powershell
.\scripts\check-github-release.ps1 -Version 2.1.1 -Download
```

[2.0.2 修复版](https://github.com/BaiLiAiChiBiJiLin/GPTAPI/releases/tag/v2.0.2) 的 MSI SHA-256 为 `cf1e5eda5c329c044bafa3771c5ce628bbdd1e63be959de8f4492af31bbe8e11`。安装出现 2228 时请停止使用 2.0.0 和 2.0.1 的旧安装包。
