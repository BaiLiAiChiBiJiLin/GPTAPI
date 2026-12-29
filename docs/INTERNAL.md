# GPT-API 模块边界

Cargo 工作区根目录统一锁定依赖。`server` 下的 Rust 包名保留 `baili`，Windows 发布文件为 `GPT-API.exe` 和 `GPT-API-server.exe`。保留已有数据库名、数据目录、备份格式与 `BAILI_*` 配置，以便升级。团队部署流程见[部署说明](../deploy/README.md)。

| 模块 | 职责 |
|---|---|
| startup.rs | 启动配置、数据目录锁、初始化、端口绑定与复用 |
| main.rs / desktop.rs | 独立 Web 服务与 Windows GUI 入口、连接选择器、按来源隔离的 WebView2 |
| lib.rs | 静态资源、请求限制、Host 和 Origin 校验、浏览器安全响应头 |
| accounts.rs | Cookie、会话、CSRF、登录、改密与初始化首装码校验 |
| accounts/users.rs | 用户管理、权限校验、revision 乐观锁与会话吊销 |
| accounts/ledger.rs | UTC 额度、原子预留、用量和 CSV |
| gateway.rs | 认证后解析业务请求，按账号读取专属 Key，处理取消与结算 |
| gateway/input.rs | 模型能力与文件校验，构造官方 Responses 和 Images 输入 |
| gateway/stream.rs | SSE 分帧、引用提取、工具事件、图片和用量 |
| gateway/catalog.rs | 白名单、价格版本与定点估算 |

网关先 authorize 和校验输入，再 reserve。转发前标记 forwarded，最后 finish 为 success、failed、interrupted 或 released。中途断开由独立结算任务处理。重启时仅删除未转发预留，将已发送且没有终态的调用标记中断。

前端入口为 `client/src/App.vue` 和 `Workspace.vue`。`AdminUsers.vue` 每 8 秒刷新可见成员列表并保留冲突草稿。`client/src/data/api.ts` 统一同源请求、认证失效与流解析。Pinia store 在 `workspace.ts`，存储和导入分别在 `storage.ts`、`backup.ts`。详见[接口](API.md)和[存储约束](STORAGE.md)。
