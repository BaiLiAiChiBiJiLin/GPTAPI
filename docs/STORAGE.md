# GPT-API 本地数据与备份

## Windows 2.0 原生桌面端

本机聊天使用 Windows DPAPI 保护，按团队实例和账号在 `%LOCALAPPDATA%\GPT-API\Profiles` 下隔离。桌面备份可在本机数据与设置中导出或合并。升级前先参照[旧版聊天迁移](WINDOWS.md)备份。下文的 IndexedDB、WebView2 数据路径及网页备份说明适用于 Web 和 1.x 版本。

## 数据边界

同一服务通过 SQLite 共享账号、权限和用量，管理员可跨设备查看和修改成员设置。服务端不保存聊天内容或提供查看他人历史的接口。浏览器与 Windows 桌面各用独立站点存储，登录后按服务实例 ID 与不可变用户 ID 打开 Dexie / IndexedDB 数据库。不同端、不同浏览器配置文件或不同来源的历史不会自动同步。换端前请先导出备份。

桌面默认数据目录为 `%LOCALAPPDATA%\Baili`，支持 `BAILI_DATA_DIR`。`connection.json` 保存用户确认的服务选择，`WebView2` 沿用原本机资料，`TeamWebView2` 按 HTTPS 来源隔离团队站点。切换服务不会清理原分区，旧版远程资料需从原客户端导出恢复。不要将这些目录或文件作为团队配置分发。

项目树、对话归属和独立草稿在现有工作台数据库。另有按实例和账号区分的 `:resources` 库保存目录句柄、扩展停用状态和网页端安装包。Windows 新版把安装的扩展写入独立的 `%LOCALAPPDATA%\GPT-API\workspaces` 子目录。恢复或清理工作台备份不删除磁盘上的文件或已安装的扩展。详见[项目、文件与扩展](PROJECTS.md)。

登录态由网关的 HttpOnly Cookie 管理。CSRF 令牌只存在本次页面的内存中。退出或切换账号时取消进行中的读取和请求，关闭原数据库，清空内存及预览链接。只允许向同源 API 提交请求，绑定专属 Key 需要 HTTPS 或本机回环地址。密钥由服务端加密保存。

本地分区用于防止误读，不提供磁盘加密。同一操作系统或浏览器配置文件的使用者可能直接访问 IndexedDB、下载的备份或导出内容。请使用专用系统账户或浏览器配置文件，并谨慎保管备份。不要在聊天、附件或提示词中粘贴密钥。

## 写入与恢复

会话保留文字、消息状态、模型、引用、附件和生成图。原件作为 Blob 存储，只会发送当前明确选择的附件。对话历史按完整轮次截取最近文字，保留智能体指令。流式文本增量写入目标会话，手动停止和意外断线保留已经显示的内容，重新打开时将未结束的回答标为中断。编辑和重新生成创建新的对话分支，原记录保留。

PDF 预览按需加载打包在客户端的 PDF.js 和解析 Worker，将当前页绘制到画布，限制预览分辨率，不启用脚本、表单或批注链接。极大图像、特殊字体和受密码保护的文档可能无法完整预览，请下载后查看原件。预览操作本身不会把文件发给模型。

草稿、智能体和偏好保存在当前账号分区。主题默认初音绿 `miku`，支持 `dark`、`light`、`pink`、`blue` 和 `system`。登录页通过当前站点的 localStorage 项 `gpt-api.theme` 记住外观。站点存储用量由浏览器估算，通常合并该来源的全部分区。空间不足时应先备份再清理。清理只影响当前选中的分区，不会删除服务器账号或改写用量。

## 备份

JSON 备份带格式与版本标识。附件和生成图编码为 Base64。备份仅包含本地对话、草稿、智能体和偏好，排除会话凭据、个人 Key 和管理信息。文件未加密。恢复前检查版本、字段、ID、引用、附件内容及大小，校验通过后按所选冲突策略在单次事务内写入。导入外部备份前请先确认来源，检查其中的智能体指令和附件。Markdown 适合阅读和分享单个会话，完整迁移请使用 JSON。

- 当前格式为 `baili`、版本 1。为限制导入、导出时的内存峰值，每份 JSON 上限为 128 MiB，二进制数据转 Base64 后约增大三分之一。
- 合并保留本地偏好，重名 ID 的会话另存为「（导入）」副本。已存在且相同的智能体跳过，内容不同的另存。两边都有未发送的新对话草稿时，导入的草稿另建会话。
- 替换会覆盖当前账号分区。恢复前请单独备份原数据。

## 开发接口

所有客户端数据接口从 `client/src/data/index.ts` 导出。类型定义见该目录下 `types.ts`。

| 模块 | 调用方式 |
| --- | --- |
| 账号与用量 | `api.session`、`api.setup`、`api.login`、`api.password`、`api.logout`、`api.users`、`api.createUser`、`api.updateUser`、`api.resetPassword`、`api.usage`、`api.exportUsage`。初始化首装码和编辑版本号见[同源接口](API.md)。 |
| 会话生命周期 | `useWorkspace()` 返回 Pinia store。登录后调用 `open(session)`，定期调用 `refresh(session)` 同步权限。切账号或退出时调用 `close()`，并通过账号 API 注销会话。 |
| 历史与聊天 | `newChat()`、`select(id)`、`find(query)`、`rename(id,title)`、`pin(id)`、`remove(id)`、`send()`、`stop()`、`branch(messageId)`、`regenerate(messageId)` |
| 附件与智能体 | `addFiles(files)`、`reuse(attachment)`、`removeFile(id)`、`useAgent(id)`、`saveAgent(agent)`、`deleteAgent(id)`。新增智能体时 id 留空。 |
| 安全与备份 | `setKey(value)`、`exportMarkdown(id)`、`exportBackup()`、`importBackup(file,'merge'或'replace')`、`usage()`、`clear()` |

API 方法失败抛出 `ApiError`。平台登录过期时会触发浏览器事件 `baili:unauthorized`。对话操作失败时查看 store 的 `error` 或相应回答的 `error`。每次显式提交使用新 UUID，不自动重试。流式更新绑定目标会话，在读取阶段约每 400 毫秒写入一次，停止或完成时立即写入。程序异常退出可能丢失最后一小段尚未写入的内容。

在 `client` 目录运行 `npm test`。测试使用 fake-indexeddb 和本地构造的流，不需要平台账号或真实 Key。Markdown 测试通过 jsdom 检查净化后的 DOM。PDF 组件测试用替身模拟解析器，验证画布约束、翻页、文档释放和错误提示，未覆盖真实文档解析。
