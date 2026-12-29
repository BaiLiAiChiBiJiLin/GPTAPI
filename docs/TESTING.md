# GPT-API 验收记录

## Windows 2.1.0 原生工作台

执行 `./scripts/test-workspace.ps1`。在内存中渲染团队和个人登录页、常规与窄窗口、深色主题、定时任务和本机指令结果。使用模拟 HTTP 检查个人模式的模型过滤、鉴权头隔离、流式输出、思考档位、来源、附件、生图、断流和拒绝响应。另验证本机指令匹配和结果不会加入下一次对话上下文。测试不向 OpenAI 提交真实生成请求。MSI 验证方法及未覆盖的真实安装场景见 [MSI](MSI.md)。

## Windows 2.0.2 安装检测修复

Windows Installer 事件 10005 和两个安装日志都记录 2.0.1 查询 `Signature` 表时报 2228，外层返回 1603。原包缺表。以 `OpenPackage(path, 1)` 在 Windows Installer 受限会话中重放 `AppSearch`，2.0.1 返回 3 且检测值为空。2.0.2 检测到本机 .NET 注册表原始值 `#534296`。修复包的 FindRelatedProducts、AppSearch、LaunchConditions、ValidateProductID、CostInitialize、FileCost 和 CostFinalize 均返回 1。模拟空值、低于 4.8、刚好符合与高于阈值时的条件判定均符合预期。

打包验证已覆盖新版 Windows Installer 标准表、两个 EXE 和升级规则。Rust 的 48 项默认测试通过，7 项按设计跳过。受限会话不执行实际安装或卸载，不能覆盖所有设备策略和文件锁定情况。本机未发现可用代码签名证书，2.0.2 未签名。已验证启用签名但配置不完整时拒绝构建。详见 [MSI 安装与后续签名](MSI.md)。

[2.0.2 发布页](https://github.com/BaiLiAiChiBiJiLin/GPTAPI/releases/tag/v2.0.2) 已设为 latest。匿名网页重定向、旧版安装提示和两份下载的 SHA-256 均通过核验。发布时 GitHub 匿名 REST 接口返回限流，客户端实时联网检查未完成。此时可使用公开发布页获取更新。

## Windows 2.0.1 更新源与发布

- 仅对 [BaiLiAiChiBiJiLin/GPTAPI](https://github.com/BaiLiAiChiBiJiLin/GPTAPI) 发布说明和桌面版安装文件。复核主分支树只有 README.md。匿名获取最新版本为 v2.0.1，下载的两份文件与本地构建 SHA-256 一致。
- Rust 引擎通过 48 项常规测试。一次并行运行的 Git 文件状态测试失败，单独复测四次和整套串行复测通过，未能确定单次失败的原因。另行运行 live_team_public_update，使用与桌面相同的匿名请求和校验逻辑，从 2.0.0 成功检测到 2.0.1。
- 单独运行更新设置测试通过，覆盖首次使用、老版本关停和清空、自定义源、检查间隔及损坏文件。自动审批拦截了测试版桌面程序启动，本次没有完成完整界面回归。MSI 模拟升级及内容检查通过，未执行真实安装，未做代码签名。

## Windows 2.0 原生桌面与 Web 1.1

- WPF 测试版离屏渲染登录页、对话和五套主题。以本机模拟服务验证 Rust 管道通信、流式多轮、附件、模拟生图、DPAPI 恢复、管理员与员工切换、首次改密和越权拒绝。未发起收费请求。
- 原生 Rust 构建测试 47 项通过，6 项默认跳过。独立的 Windows 沙箱专项测试 11 项通过。真实团队 HTTPS 公开会话预检通过。GitHub Releases 更新检测使用本机测试数据。
- 正式包已校验 MSI 表结构、图标、快捷方式、升级条件和两个 EXE 的内容。未安装，尚需在隔离环境验证完整安装与回滚。旧版 JSON 迁移已核对导出格式，未读取个人历史。
- [Windows 使用与迁移说明](WINDOWS.md) · [MSI 构建与验证](MSI.md) · [GitHub 更新](NATIVE-UPDATE.md)

以下为前期版本验收记录。

## 专属 Key 工具验证

本机模拟上游和两个独立 Chrome 会话已验证员工默认工具授权。以平台模式同时上传 PNG 和 PDF，开启联网搜索后得到示例引用。选择横向、高质量并确认生图后得到可下载的内置示例图。刷新后保留附件、引用、图片和尺寸偏好。账本分别记录 10,030 和 3,050 微美元，合计 13,080 微美元，均为测试数据。

前端 57 项、Rust 库 50 项、独立进程 5 项、通用桌面 5 项和团队桌面 3 项自动测试通过。包括转发前权限撤销、月度预留不足、去重、图片缺用量待核对和账本隐私。未调用真实 API，未执行公网预检。

## 员工专属 Key 本地验证

本次改动在 Windows x64 隔离测试环境完成，未更新公网服务器或团队发布包。测试入口见[模拟工作台与管理员流程](MEMBER_KEYS.md)。

- 前端 50 项、Rust 库 45 项、独立服务 5 项、通用桌面 6 项（含单独运行的 WebView2 测试）、团队桌面 3 项通过。Vue 类型检查、生产构建、Rust 格式检查和 Clippy 通过。未运行生产 HTTPS 预检。
- 两个隔离的 Chrome 会话分别登录管理员与员工。创建员工、生成模拟专属 Key、首次改密、授权模型筛选、流式应答、模型切换和刷新恢复通过。两轮已知费用合计 287 微美元，模拟断流后只有一笔待核对。手工核对 500 微美元后合计 787 微美元。模拟平台 Key 限额拒绝后统计仍为 787 微美元。
- 临时服务进程重启后保留加密绑定，数据库和预写日志未检出虚拟 Key 或主密钥明文。另验证重复绑定回滚、未授权操作、并发预留、重复请求、重复核对、断流与恢复。未验证真实 OpenAI 扣费、真实项目限额及 Linux 上的主密钥文件权限。

## 早期版本验证记录

2026-12-29 在 Windows x64 上验证。Rust 1.100.1、Cargo 1.100.1、Node 24.22.3、npm 11.19.1、WebView2 159。覆盖本机浏览器、Windows 桌面和生产团队入口的匿名 HTTPS 检查。所有上游响应联调用隔离的 HTTP 模拟服务，无真实 Key、真实项目授权或付费消费。

## 本次发布验证

共 74 项测试通过。下表按测试用例去重，独立服务的 Debug 和 Release 两轮只计算一次。

| 检查 | 结果 | 主要覆盖 |
|---|---|---|
| Rust 库 | 23 通过，另有 1 个手动联调入口 | 数据库升级保留实例、版本冲突、首次初始化码、来源校验、唯一管理员竞争、登录限速、CSRF、改密、越权、重置与停用、零额度、最后一次并发竞争、UTC 跨月、同请求 ID 去重、图片上限和重启回收 |
| Rust 网关（计入上行） | 通过 | 真实本地 HTTP、逐字节 UTF-8 和 CRLF、引用索引、断流、取消、未知统计、权限、附件超限、密钥不回退、价目变更、费用与 SQLite 隐私标记检查 |
| Windows 桌面 | 6 通过 | 限定 HTTPS 根地址、隔离服务配置、验证页面与主题参数、实际启动隐藏的 WebView2 验证选择器 IPC，含 1 项单独启用的交互环境测试 |
| Windows 团队专版 | 4 通过 | 固定团队地址，禁止切换到其他服务，离线和管理员尚未初始化时不会回退到本机。另显式执行生产 HTTPS 预检，验证实际客户端的证书校验和初次设置状态 |
| 独立 Web 服务进程 | 4 通过，另以 release 重复验证 | 随机本机端口及临时数据库，初始化、无 Key 拒绝且不扣次数、注销后旧 Cookie 失效。模拟 HTTPS 代理校验 Host、Origin、初始化码和 Secure Cookie。两个管理员会话与一个成员会话验证权限变化、停用后立即撤销、重新启用不会恢复旧会话、重启后保留配额与权限 |
| Vitest | 37 通过 | 主题和旧备份兼容、错误初始化码不复用、账号与实例分区、草稿、回复状态、附件与历史截断、跨包事件、停用工具、导入校验、恢复图像、恶意 Markdown 与 PDF 组件 |
| 构建 | 通过 | cargo fmt、cargo check、严格 Clippy、vue-tsc、Vite、Windows x64 发布版两个 EXE 与 ZIP、Linux x86_64 静态程序与 tar.gz |

Rust 中的 mock_ui 是保持监听的手动联调入口。测试时手动运行了它，正常自动测试跳过，不计入通过项。早期构建中出现的随机数依赖缺失和 Markdown 外链属性过滤问题已修正。Vite 报告 Zod 源码两处 PURE 注释位置不合适，Rollup 已在构建时移除相应注释。npm 对当前图标包 lucide-vue-next 有弃用提示，升级时可迁移到 @lucide/vue。

## 新版界面与发布包

- **团队员工版**　2026-12-29 已在管理员首装后核对正式站点和匿名会话。构建前后的实例标识一致，Windows Rust HTTPS 预检识别到管理员已初始化。校验清单与正式 ZIP、EXE 一致。ZIP 内只有一个 Windows x64 GUI 程序，解压后与构建产物逐字节一致。实际启动解压后的 EXE，窗口显示「团队工作台」及目标 HTTPS 地址，直接进入「登录 GPT-API」，无切换服务器或创建管理员入口。生产环境未输入员工凭据。首登改密、额度、权限与停用使用本机隔离测试验证。
- **Windows 桌面**　启动 `release/GPT-API.exe`，核对窗口标题、应用图标、初音绿插画和首装页面。点击右上角“本机服务”实际打开独立的“切换服务器”窗口，关闭后原窗口仍可使用。正式实例未代设账号、密码或 Key。
- **独立服务**　以专用临时目录启动 `GPT-API-server.exe`，Chrome 访问 19153 上的内嵌 Web。错误初始化码返回 403，正确码能创建测试管理员。临时实例已清理。
- **主题**　Chrome 1360 × 840 选择樱花粉后创建账号，进入工作台仍为粉色。依次测试黑、白、蓝、粉、初音绿和刷新恢复。核对 390 × 760 窄屏布局、消息气泡、模拟流式回复及弹窗。
- **管理同步**　两个隔离的浏览器会话在同一模拟服务中以同一管理员登录。第二个会话未显示第一个会话的本机聊天。两个会话同时从 120 编辑同一个成员的月额度，先保存 130，另一端保存 125 时提示冲突。核对、合并并保存后首端自动显示 125。全程使用模拟上游。
- **Linux 部署包**　静态 ELF 已核对打包文件、权限、资源字节、哈希、安装脚本的地址校验和隔离模拟的更新备份回滚。部署进度单独记录在开发机的 `release/baota-preview/README.md`。
- Windows 原生文件对话框、外链跳转、下载策略与登录后的全部流程未逐一做桌面专项测试。

## 前一版流程回归基线

以下保留最初开发阶段的验收范围。
- **正式 Web**　访问桌面端提供的 http://127.0.0.1:9151/，HTTP 200，生产页面浏览器控制台无报错，未配置共享 Key 的全新实例可打开初始化页。
- **模拟上游 + Chrome 1360 × 840**　经 Vite 代理完成管理员初始化、联网开关、真实 SSE 分片转发、引用、Markdown 表格与代码、切换模型追问、停止、刷新重开、添加成员和用量页。核对 2 次请求、其中 1 次中断、1 次费用未知。测试 PDF 实际渲染到 canvas，PNG、Markdown、PDF 同轮上传，模拟生图确认和结果展示、JSON 备份和冲突合并。刷新后原件和导入副本都存在。
- **窄屏浏览器 390 × 844**　完成成员登录、首次改密、查看独立空历史、抽屉切换、聊天、切换模型、追问、停止和刷新恢复。未生成移动端应用。
- 浏览器检查截图在本地 output/playwright/ 中，不随发布包分发。临时模拟服务与预览服务测试结束后已关闭。

## 复现

从项目根目录运行。端口占用时请先关闭旧实例。测试集不会读取真实用户的聊天数据。

```powershell
powershell.exe -NoProfile -ExecutionPolicy Bypass -File .\scripts\check.ps1
cargo clippy --locked --all-targets --features desktop -- -D warnings
cargo test --locked --features desktop --bin Baili -- --include-ignored
cargo test --locked --release --features desktop --test standalone
powershell.exe -NoProfile -ExecutionPolicy Bypass -File .\scripts\build-team.ps1 -OfflineTest
powershell.exe -NoProfile -ExecutionPolicy Bypass -File .\scripts\build.ps1
powershell.exe -NoProfile -ExecutionPolicy Bypass -File .\scripts\build-linux.ps1 -SkipWeb
cargo test --locked --lib mock_ui -- --ignored --nocapture
```

最后一条会阻塞运行，访问 http://127.0.0.1:19151/，用临时账号测试，Ctrl+C 停止。不要填写真实密钥。异常样例见 PROVIDER.md。

## 待真实环境验证

真实 OpenAI 模型访问权限、联网和生成图片的返回内容、实际费用、生产代理上的模型流式请求、其他 Windows 机器和商业代码签名均未验证。离线测试无法替代真实项目的计费核对。签名证书、安装向导与自动更新未纳入此次便携版交付。
