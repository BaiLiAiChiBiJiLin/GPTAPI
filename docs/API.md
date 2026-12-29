# GPT-API 同源接口 v1

路径以 `/api` 开头。请求与响应使用 snake_case，ID 为字符串。POST 使用 `application/json`。浏览器认证使用当前服务的 HttpOnly Cookie。除初始化和登录外，浏览器 POST 还要在 `X-CSRF-Token` 中提供当前会话的 `csrf`。原生客户端兑换操作凭证使用单独的无 Cookie 接口。应用错误返回非 2xx 和 `{"error":"可读中文"}`，流开始后的错误通过 SSE 发送。

## 会话

| 方法与路径 | 请求体 | 返回 |
|---|---|---|
| `GET /api/session` | 无 | Session，未登录时 user 和 csrf 为 null |
| `POST /api/setup` | `{username,password}` | 首次创建管理员，返回 Session |
| `POST /api/login` | `{username,password}` | Session |
| `POST /api/logout` | `{}` | `{ok:true}` |
| `POST /api/password` | `{old_password,new_password}` | 新 Session |

`Session` 包含 `instance_id, initialized, setup_code_required, team_available, csrf, user, models, mock, key_management, openai_admin`。`team_available` 表示当前账号已绑定专属 Key 且服务端主密钥可用。`openai_admin` 表示管理员可使用平台管理接口。`mock` 标识隔离模拟服务，`key_management` 仅在管理员已改密且服务已配置主密钥时开启。`models` 为服务目录，每项含 `id, label, kind, vision, files, search, reasoning_efforts`。`kind` 为 `chat` 或 `image`。界面按用户授权筛选，服务端独立校验。

`models[].reasoning_efforts` 是该型号支持的推理强度字符串数组，从浅到深排列。图片型号和未配置推理档位的对话型号返回 `[]`。默认选项由客户端单独提供。切换模型时，不应继续提交新型号不支持的旧选择。

团队服务首次初始化时，管理员在已验证的 HTTPS 页面输入服务器 `GPT_API_SETUP_CODE` 配置的 48 位小写十六进制首装码。仅当 `setup_code_required` 为真时向 `POST /api/setup` 添加单个 `X-Setup-Code` 头。缺失、重复或错误时拒绝。不要将首装码放在 URL、正文或其他请求中。已初始化后直接登录。本机回环模式未配置首装码时可在可信本机直接初始化。

## 成员与版本控制

仅限管理员。`User` 包含 `id, username, role, enabled, must_change, used, image_used, models, search, images, operations, revision`。角色为 `admin` 或 `member`。`models` 为已授权模型 ID 数组。

`operations` 是 `browser, desktop, screenshot, files, terminal, install, delete` 的任意不重复子集。传入空数组表示关闭全部。创建时省略默认全开，更新时省略保留原值。拒绝未知名称、重复名称和 null。

| 方法与路径 | 请求体 | 返回 |
|---|---|---|
| `GET /api/users` | 无 | User[] |
| `POST /api/users` | `{username,password,member_key,models,search,images,operations}` | `{ok:true}` |
| `POST /api/users/{id}` | `{revision,enabled,models,search,images,operations}` | `{ok:true}` |
| `POST /api/users/{id}/reset` | `{revision,password}` | `{ok:true}` |
| `GET /api/billing/pending` | 无 | 全部待核对的账号、日期、模型、请求 ID、模式和预留额 |
| `POST /api/billing/reconcile` | `{user_id,request_id,cost_micros}` | 单次核对，重复提交返回 409 |

创建和编辑另接受 `budget_mode`、`monthly_micros` 和仅写的 `member_key`。创建专属账号必填 Key，编辑已绑定的账号时省略即保留，提供新值会原子替换。禁止同一 Key 跨账号复用。表单默认 `platform`，平台控制支出，本地只统计。`monthly` 另受本地月度金额约束。创建时省略模式使用 `platform`，编辑时省略则保留原设置。管理员编辑自己时可以暂不绑定 Key。其他模式和已移除的次数字段会被拒绝。金额字段均为整数微美元。

`User` 增加 `budget_mode, monthly_micros, spent_micros, held_micros, pending_micros, pending_count, available_micros, key_bound`。只有 `monthly` 的可用余额有含义，待核对金额已包含在预留额中。接口不返回密钥或密文。

编辑和重置均须提交读取该用户时的整数 `revision`。成功写入或本人改密都会增加版本号。用量变化不占用新版本。过期写入返回 409。客户端应重新读取、展示冲突，再由管理员确认保存，禁止自动覆盖。成员列表可见时约每 8 秒更新一次。

## 用量

`GET /api/usage` 返回 `{from,to,rows}`，成员仅能看本人。`GET /api/usage.csv` 仅管理员可用。可选查询参数为 `from=YYYY-MM-DD&to=YYYY-MM-DD&user_id=&model=&source=team`。日期按 UTC 计算，含首尾两天，默认当月。`source` 可选 `team` 或历史记录中的 `personal`，空值表示不筛选。

每行含 `date, user_id, username, model, source, requests, failed, interrupted, input_tokens, output_tokens, cached_tokens, searches, images, cost_micros, unknown, missing_usage, price_version, pending_count, pending_micros`。`unknown` 统计费用未知的请求，`missing_usage` 统计输入与输出 Token 均未知的请求。小计只包含已知部分，全部缺失时 CSV 对应值留空。

## 对话与生图

`POST /api/chat` 示例。专属账号只允许 `source: "team"`，禁止传 `X-OpenAI-Key`。网关按登录账号读取专属 Key。启用 `search` 要求账号和模型均支持联网。附件用 `{name,mime,data}` 传递，`data` 为 Base64，仅发送本轮原件。生成图片需授权图片模型并启用 `images`，图片返回值中的可选字段 `warning` 表示费用待核对。历史消息只允许 `user` 和 `assistant`。

```json
{
  "request_id": "bc89934e-d61d-4aea-b561-7b4f033907e2",
  "model": "gpt-6-luna",
  "reasoning_effort": "medium",
  "source": "team",
  "instructions": "简要回答",
  "search": false,
  "messages": [{"role":"user","content":"你好"}],
  "attachments": []
}
```

`reasoning_effort` 是可选字符串。省略时使用模型的默认行为，显式值必须与该型号 `reasoning_efforts` 中的一项完全相同，`none` 仅在列出时可用。空字符串、`null`、不支持的档位和直接提交上游 `reasoning` 对象均返回 400，不预留预算或转发。没有该型号权限的账号无法通过选择推理强度获得授权。`POST /api/images` 不接受此字段。

网关只向 Responses API 传递选定的 `reasoning.effort`。推理 Token 已含在输出总数中，推理和可见回答共用 8,192 Token 上限。SSE 不包含内部推理过程或推理摘要。即使没有可见回答也可能产生费用，见[推理强度说明](PROVIDER.md#推理强度)。

每个 SSE 事件的 `data` 为单行 JSON，以下是一次成功响应的示例。

```text
data: {"type":"delta","text":"你好"}

data: {"type":"done","model":"gpt-6-luna","sources":[],"searches":0}
```

引用含 `url, title` 和可选的 `start, end`。失败事件为 `{"type":"error","error":"错误信息"}`，终态前断开视为中断。使用 AbortController 停止。不得自动重发，用户显式重试时生成新的请求 UUID。

`POST /api/images` 接收 `{request_id,model,source,prompt,size,quality}`，返回 `{model,data,mime}`。密钥规则同对话。`size` 支持 `1024x1024`、`1536x1024`、`1024x1536`，`quality` 支持 `low`、`medium`、`high`。详见 [模型与计价](PROVIDER.md)。

## Windows 本机操作授权

1. 工作台向 `POST /api/operations/authorize` 提交 `{instance,user,operations,action_hash}` 并使用当前登录会话和 CSRF。新版 Windows 桥接对 `JSON.stringify([instance,user,task,revision,mode,action])` 的 UTF-8 字节计算 SHA-256，使用小写十六进制。action 是操作 JSON 原串，mode 为 ask、auto 或 full。旧协议仅对任务 UUID、换行符和操作 JSON 原串拼接后的字节计算摘要，只支持逐次批准。成功返回 `{ok:true,proof}`，有效期 30 秒。
2. 原生程序解析动作并按类型独立推导权限。本人确认后，程序向 `POST /api/operations/redeem` 提交同样的四个字段及 proof，不附加 Cookie、Origin、Authorization 或 CSRF 头。服务端复核签发会话、账号状态和版本。凭证只消费一次，过期、撤权或服务重启后失效。
3. 模型建议走常规 `/api/chat`，不触发上述接口。Edge / Chrome 表单扩展在浏览器内检查授权，使用 authorize，不访问原生兑换接口。扩展的字段填写和上传选择在目标网页中完成。
