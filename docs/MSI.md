# GPT-API 团队客户端 · Windows x64 MSI

给员工分发同一版本的 `GPT-API-2.1.0-x64.msi` 和 `GPT-API-2.1.0-x64.msi.sha256`。安装包内含原生 WPF 客户端 `GPT-API.exe`、Rust 引擎 `GPT-API.Engine.exe` 和产品图标。升级旧版前请先[导出本机聊天](WINDOWS.md)。服务端、数据库、密钥、浏览器扩展和其他文件都留在包外。请保留原始 MSI，便于以后修复。

## 安装遇到 2228

2.0.0 和 2.0.1 的依赖检查缺少标准 `Signature` 表。请使用 [2.0.2 修复版](https://github.com/BaiLiAiChiBiJiLin/GPTAPI/releases/tag/v2.0.2) 或更新版本。若旧版安装失败，关闭错误窗口，使用新安装包重新安装，无需手动删除聊天数据或清理注册表。若仍有错误，记下 Windows「事件查看器 → Windows 日志 → 应用程序」中 GPT-API 的 MsiInstaller 事件号、时间及报错表名。不要对外公开完整日志。

## 构建与交付

在 Windows x64 的项目根目录运行 PowerShell 5.1 或 7。需要 .NET Framework 4.8、MSVC、Rust 的 `x86_64-pc-windows-msvc` 工具链、本地已缓存的 Cargo.lock 依赖和项目图标 `server/icon.ico`。打包使用 Windows 自带的 Installer COM、MakeCab 和 Expand，无需安装打包工具。

先在本地演练。此步骤不访问站点，只将结果保存在本次独立的 `output/native-msi-<随机标识>/`。

```powershell
$site = 'https://203.0.113.10:8443'
.\scripts\build-msi.ps1 -TeamUrl $site -Version 2.1.1 -PrepareOnly
```

站点检查可单独运行。该命令只向所指定的站点发起无凭据的 HTTPS 请求，检查证书与 `/api/session` 公开会话状态。确认提示管理员已经初始化后，再生成正式包。构建命令本身离线运行，无法判断站点是否已上线。

```powershell
.\scripts\build-team.ps1 -TeamUrl $site -CheckOnly
.\scripts\build-msi.ps1 -TeamUrl $site -Version 2.1.1
```

- 发布目录只新增 `release/GPT-API-2.1.1-x64.msi` 和同名 `.msi.sha256`。旧发布保持原样，`output/` 下所有 EXE、临时包和验证目录均不用于交付。
- `build-msi.ps1` 调用 `package-native.ps1`，后者由 `build-native.ps1` 编译界面和引擎。构建文件放在 `output/native-build-<随机标识>/`，不依赖网页构建产物。
- `-TeamUrl` 只接受根地址。登录、账号与授权由团队站点管理。更换站点需重新构建并递增版本。每个 Windows 用户只安装一个 GPT-API 团队端，不能并排安装多套站点。
- `-Version` 是 MSI 的三段产品版本，从 `0.0.1` 到 `255.255.65534`。正式构建拒绝覆盖已有成品或发布更低版本。下一版例如 `2.1.1`。两个 EXE 的文件版本都在三段版本后追加 `.0`。
- 每次生成新的 ProductCode 和 PackageCode。请为同一版本保留并分发同一份包，不要混用演练和正式包。重新构建会产生不同的摘要。
- 2.1.0 是未签名构建。SHA-256 仅用于核对文件完整性。若安全软件明确报告威胁或组织策略阻止安装，请停止安装并交给管理员核查。不要关闭保护或将下载目录加入排除列表。

## 后续版本的代码签名

[Windows Installer 的 AppSearch](https://learn.microsoft.com/en-us/windows/win32/msi/appsearch-action) 要求存在 `Signature` 表。本项目查询注册表原始值，因此这张表应保持为空。发布者身份通过 [Authenticode 代码签名](https://learn.microsoft.com/en-us/windows/win32/seccrypto/signtool) 验证，两项检查独立执行。

有可信的 Windows 代码签名证书后，在已安装 Windows SDK 的构建机上指定证书指纹和证书机构提供的 HTTPS RFC 3161 时间戳地址。使用带私钥的现有证书。硬件密钥需要相应驱动。操作员明确选择证书，私钥和口令均无需写入项目。

```powershell
.\scripts\build-msi.ps1 -TeamUrl $site -Version 2.1.1 `
    -SigningThumbprint $thumbprint -TimestampUrl $timestampUrl
```

脚本先签名并验证两个 EXE，再压入 CAB，最后签署 MSI 并生成签名后文件的校验值。签名模式需要访问证书吊销与时间戳服务。证书、时间戳或签名验证失败即停止。本次仅验证了拒绝无效配置的路径，正式签名仍需使用授权证书验证。可信签名可显示签发的发布者名称，[SmartScreen 仍可能对新文件或新发布者发出提示](https://learn.microsoft.com/en-us/windows/apps/package-and-deploy/smartscreen-reputation)。

## 员工安装与维护

使用个人 Windows 账号，在安装前关闭正在运行的 GPT-API。需要 64 位 Windows 和 .NET Framework 4.8 或更高版本。可选的外部网页浏览工具需要 Microsoft Edge WebView2 Runtime。将同名校验文件与安装包放在一个目录，在该目录的 PowerShell 中核验。

```powershell
$file = '.\GPT-API-2.1.0-x64.msi'
$expected = ((Get-Content -LiteralPath "$file.sha256" -Raw) -split '\s+')[0]
if ((Get-FileHash -LiteralPath $file -Algorithm SHA256).Hash -ne $expected) {
    throw 'SHA-256 mismatch'
}
```

核验成功后双击 MSI。包采用[当前用户安装](https://learn.microsoft.com/en-us/windows/win32/msi/authoring-packages-without-the-uac-dialog-box)，程序位置为 `%LOCALAPPDATA%\Programs\GPT-API\GPT-API.exe`，开始菜单和桌面各建一个 GPT-API 快捷方式。安装完成后由员工自行打开应用。组织策略仍可能限制安装。

- **升级**。退出旧客户端后打开更高版本的 MSI。安装包通过固定 UpgradeCode 检测旧版，在安装事务中移除旧版并复制新文件。检测到其他同版本包或更高版本时阻止安装。先前手工保存的便携版 EXE 不在 MSI 管理范围内，升级后请使用新快捷方式。[Windows Installer 大版本升级规则](https://learn.microsoft.com/en-us/windows/win32/msi/major-upgrades)
- **修复**。在“控制面板 → 程序和功能”中选择 GPT-API，使用修复选项。也可在原始安装包所在目录运行 `msiexec.exe /faus ".\GPT-API-2.1.0-x64.msi" /norestart`，文件名须对应已安装版本。[Windows Installer 修复参数](https://learn.microsoft.com/en-us/windows-server/administration/windows-commands/msiexec)
- **卸载**。在“设置 → 应用 → 已安装的应用”中卸载 GPT-API。仅移除该应用程序、两个快捷方式、当前用户的安装路径记录和空的安装目录。保留本机的 `GPT-API` 配置与历史、旧版 `Baili` 数据、项目文件和服务端数据。共用设备交接前请先退出账号，卸载不会清除既有登录资料。

## 离线验证范围

脚本以只读方式重新打开成品，对照生成模板核验安装表、摘要信息和流清单，包括 x64、当前用户安装标志、组件和快捷方式归属、注册表路径、升级条件、执行顺序以及卸载范围。包中没有自定义安装动作。快捷方式使用目标 EXE 自带的图标，系统应用列表使用独立的 `server/icon.ico`。客户端和引擎分别使用独立的 HKCU 路径记录，快捷方式属于客户端组件，符合[当前用户组件路径要求](https://learn.microsoft.com/en-us/windows/win32/msi/ice38)。

脚本将回读的图标和 CAB 与原文件核对 SHA-256，确认无误后仅解压固定条目 `ClientExe` 和 `EngineExe`，再次与编译产物逐字节摘要比对。每次演练目录下的 `verify/` 保留回读表格和解包结果，可供复核。

脚本还会创建 [Windows Installer 受限会话](https://learn.microsoft.com/en-us/windows/win32/msi/installer-openpackage)，仅执行查找旧版、注册表搜索、启动条件、产品 ID 和安装成本计算。使用实际安装引擎核验 .NET 检测及版本边界，不执行文件复制、快捷方式创建、注册或卸载。

另外在内存中按升级表和动作顺序模拟旧版升级、同版及新版拦截、文件缺失修复、卸载和用户数据保留。整个过程不调用 `msiexec`，不执行解包后的客户端，不写入用户注册表或桌面。真实系统策略、锁定文件、运行时加载和升级回滚效果仍需在隔离 Windows 测试环境进行安装验证。
