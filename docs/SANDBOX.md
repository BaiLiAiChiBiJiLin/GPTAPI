# Windows 项目命令沙箱

Windows 桌面端执行下表中的命令时，会临时复制项目，并在新的 Windows AppContainer 中执行。命令输出含退出码和隔离标记，修改、编译产物和依赖缓存都不会回写原项目。使用带沙箱的 Windows 团队 MSI 即可，客户端独立更新。

| 支持的命令 | 本机条件 |
| --- | --- |
| `npm test`、`npm run build`、`npm run dev`、`npm start` | 默认安装目录中的 Node.js 和 npm。项目需已备好依赖。npm 使用离线模式，只允许显式指定的任务，禁用自动 pre/post 脚本。 |
| `cargo check`、`cargo build`、`cargo build --release`、`cargo test`、`cargo run` | rustup 默认路径中的 stable x64 MSVC 工具链、有效的 Cargo.lock。链接需要默认位置中的 Visual Studio C++ 工具和 Windows SDK。使用 `--locked --offline` 与空的 CARGO_HOME，适合无外部依赖或仅依赖项目内路径的项目。 |

这是一次性执行环境。开发服务器无法提供持久预览，依赖外部网络、用户配置、外部路径或本机依赖缓存的任务可能失败。系统无法建立或验证隔离时，命令会直接中止。程序不会自动安装工具、修改源目录访问权限或降级为普通进程。

## 执行与数据边界

1. 在指定项目根目录检查清单。只复制允许的源码、资源和部分 `node_modules`。排除 Git 元数据、常见密钥文件、隐藏配置、项目根目录下的生成文件等，检查链接和重解析点。文件名和内容识别可能漏检机密，执行前应从项目中移出敏感数据。项目副本限制为 40,000 个条目、32 层、512 MiB，单个文件最多 32 MiB。工具链副本另占临时空间。
2. 为每次执行创建唯一的 AppContainer 配置文件。使用独立主目录、临时目录和环境变量白名单，仅传入标准流管道。创建进程时同时加入 Windows Job Object。主线程挂起期间核对容器标识、令牌类型和零能力列表，再恢复运行。
3. 不授予网络能力。作业限制剪贴板、窗口及桌面交互，所有进程共用 2 GiB 内存和 32 个活动进程的上限。准备和运行共用 120 秒时限，复制期间在文件之间检查取消与超时。程序终止剩余子进程，限制结果长度并检查疑似凭据。聊天中显示的命令结果仍可能包含项目内容。
4. 退出时等待程序文件释放，按 Microsoft 的[配置文件清理指引](https://learn.microsoft.com/en-us/windows/win32/api/userenv/nf-userenv-deleteappcontainerprofile)请求 Windows 删除本次配置文件和副本。失败时重试，最多共尝试 5 次。强退、断电或外部程序占用可能留下临时数据，后续任务不会复用。没有独立磁盘写入配额。

上述隔离专用于表中的项目命令。Git、工具版本查询、软件安装、桌面交互、浏览器操作和手动文件修改各自沿用相应的权限检查。Windows AppContainer 可访问系统授权给应用容器的公共资源。请勿将此功能用于恶意样本分析，或将其视作完整的虚拟机。

实现参考 Microsoft 的 [AppContainer 隔离模型](https://learn.microsoft.com/en-us/windows/win32/secauthz/appcontainer-isolation)、[容器创建流程](https://learn.microsoft.com/en-us/windows/win32/secauthz/implementing-an-appcontainer) 和 [进程启动属性](https://learn.microsoft.com/en-us/windows/win32/api/processthreadsapi/nf-processthreadsapi-updateprocthreadattribute)。

## 本地回归

在 Windows 仓库根目录运行以下命令。包含两个依赖本机工具链的可选测试，使用临时 npm 和 Rust 项目，运行表中全部 9 个命令。开发任务使用随即退出的本地脚本。其余用例验证容器内写入、容器外测试文件读写阻断、受控本机回环连接阻断、取消和超时、配置文件清理及敏感输入拦截。WinGet 测试只验证参数。

```powershell
cargo test --offline --locked --features desktop --bin Baili desktop_actions::project::commands:: -- --test-threads=1 --include-ignored
```
