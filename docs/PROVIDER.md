# GPT-API 的 OpenAI 网关

所有账号使用[服务端专属 Key](MEMBER_KEYS.md)，可按权限联网、上传附件和生成图片。网关根据登录身份解密对应凭据，禁止客户端指定 Key 或切换付费来源。管理员也需绑定自己的专属 Key 后才能使用模型。

## 模型与价格

默认目录 `server/models.json` 随服务编译。需要独立配置时，复制该文件并把服务进程环境变量 `BAILI_MODELS` 设为副本路径，改完重启。配置有误将阻止启动。每次调整价格请同时更新 `version`。增删模型后，在成员管理中复核账号的授权列表。最终可用性还取决于相应 OpenAI 项目的模型权限，网关遇到拒绝不会自动改用其他模型、重试、换 Key 或改付费来源。

内置目录 `openai-2026-12-29-standard-v2` 包含 17 个流式对话型号和 4 个文生图型号。升级保留已有账号的模型授权。需要使用新增型号时，由管理员在「成员与权限」中勾选对应模型。已配置 `BAILI_MODELS` 的实例仍加载自己的目录，升级时须自行合并所需条目。

以下链接指向官方型号页。价格、上下文和工具能力核对日期为 2026-12-29。部署时请再核对 [OpenAI 完整目录](https://developers.openai.com/api/docs/models/all)、[标准价格](https://developers.openai.com/api/docs/pricing) 和[停用计划](https://developers.openai.com/api/docs/deprecations)。列入目录不能保证某个项目已经获得访问权限。

| 对话型号 | 工作台联网搜索 | 超过 272,000 个输入 Token 后采用长上下文价格 |
| --- | --- | --- |
| [GPT-6 Luna](https://developers.openai.com/api/docs/models/gpt-6-luna)、[GPT-6.1 Terra](https://developers.openai.com/api/docs/models/gpt-6.1-terra) | 可按账号授权 | 是 |
| [GPT-6.2 Sol](https://developers.openai.com/api/docs/models/gpt-6.2-sol)、[GPT-6.1 Sol](https://developers.openai.com/api/docs/models/gpt-6.1-sol)、[GPT-6 Sol](https://developers.openai.com/api/docs/models/gpt-6-sol) | 可按账号授权 | 是 |
| [GPT-6.3 Astra](https://developers.openai.com/api/docs/models/gpt-6.3-astra)、[GPT-6.2 Astra](https://developers.openai.com/api/docs/models/gpt-6.2-astra)、[GPT-6 Astra](https://developers.openai.com/api/docs/models/gpt-6-astra) | 可按账号授权 | 是 |
| [GPT-5.6 Luna](https://developers.openai.com/api/docs/models/gpt-5.6-luna)、[GPT-5.6 Terra](https://developers.openai.com/api/docs/models/gpt-5.6-terra)、[GPT-5.6 Sol](https://developers.openai.com/api/docs/models/gpt-5.6-sol) | 可按账号授权 | 是 |
| [GPT-5.5](https://developers.openai.com/api/docs/models/gpt-5.5)、[GPT-5.4](https://developers.openai.com/api/docs/models/gpt-5.4)、[GPT-5.4 Pro](https://developers.openai.com/api/docs/models/gpt-5.4-pro) | 可按账号授权 | 是 |
| [GPT-5.4 mini](https://developers.openai.com/api/docs/models/gpt-5.4-mini) | 可按账号授权 | 否 |
| [GPT-5.2](https://developers.openai.com/api/docs/models/gpt-5.2)、[GPT-5.2 Pro](https://developers.openai.com/api/docs/models/gpt-5.2-pro) | 关闭 | 否 |

17 个对话型号均支持图片输入，工作台允许附加图片、PDF 和文本。GPT-5.2 系列的型号页未明确列出 Responses 联网工具，因此内置目录关闭这两款的联网开关。Pro 型号可能需要数分钟完成，超出网关的 360 秒上游超时后请先核对用量，避免重复提交。

文生图使用 [GPT-Image-2.6 Flare](https://developers.openai.com/api/docs/models/gpt-image-2.6-flare)、[GPT-Image-2.6 Sunburst](https://developers.openai.com/api/docs/models/gpt-image-2.6-sunburst)、[GPT-Image-2.5 Flare](https://developers.openai.com/api/docs/models/gpt-image-2.5-flare)、[GPT-Image-2.5 Sunburst](https://developers.openai.com/api/docs/models/gpt-image-2.5-sunburst)。这些型号的文本输入、图像输入和图像输出标准单价相同，同样的尺寸和质量可能消耗不同数量的 Token。工作台仅调用文生图接口，不提供图片编辑或动画输出。

[GPT-5.5 Pro](https://developers.openai.com/api/docs/models/gpt-5.5-pro) 不支持当前的流式调用。GPT-5.3 Codex 和 GPT-5.4 nano 已列入 2027-04-01 停用计划。这些型号均未加入内置目录。

价格表的 `rates` 单位为每百万 Token 对应的毫美元。字段 `input`、`cached`、`write`、`output`、`image_input` 分别是普通输入、缓存读取、短期缓存写入、输出、图像输入的价格。若模型启用 `long`，总输入超过 272,000 Token 时整次请求输入价翻倍、输出价乘 1.5。`search_micros` 是单次工具费用，单位为微美元。按实际用量以整数运算逐次四舍五入到微美元，再汇总。图像请求只支持文生图，按图片模型的文本输入及图像输出费率结合实际 Token 明细估算。

[Responses 请求](https://developers.openai.com/api/reference/resources/responses/methods/create)固定使用 `service_tier: "default"`，避免继承项目中的加速处理配置。GPT-5.6 及以后采用[默认 30 分钟缓存写入价格](https://developers.openai.com/api/docs/guides/prompt-caching)。工作台未计特殊区域附加费、协议折扣或税款。历史记录保留当次价格版本。

上游未提供完整有效用量、明确返回其他处理层级，或实际用量涉及未公布的费率时，费用标为未知并待核对。例如 GPT-5.4 Pro 和 GPT-5.2 Pro 没有列出缓存读取单价，若上游报告缓存命中，工作台不会自行套用其他型号的折扣。已返回的工具次数和图片张数单独统计。模型权限、信用额度和最终账单以供应商为准。

## 推理强度

工作台按型号公开以下 Responses API 档位。表中的型号链接和 [OpenAI 部署指南](https://developers.openai.com/api/docs/guides/deployment-checklist) 给出了支持范围。省略档位时沿用上游默认值，显式选择 `none` 会要求模型关闭推理，两种操作含义不同。

| 对话型号 | 可选档位，按从浅到深排列 |
| --- | --- |
| [GPT-6 Luna](https://developers.openai.com/api/docs/models/gpt-6-luna)、[GPT-6.1 Terra](https://developers.openai.com/api/docs/models/gpt-6.1-terra)、[GPT-6 Sol](https://developers.openai.com/api/docs/models/gpt-6-sol)、[GPT-5.6 Luna](https://developers.openai.com/api/docs/models/gpt-5.6-luna)、[GPT-5.6 Terra](https://developers.openai.com/api/docs/models/gpt-5.6-terra)、[GPT-5.6 Sol](https://developers.openai.com/api/docs/models/gpt-5.6-sol) | `none`、`low`、`medium`、`high`、`xhigh`、`max` |
| [GPT-6.3 Astra](https://developers.openai.com/api/docs/models/gpt-6.3-astra)、[GPT-6.2 Sol](https://developers.openai.com/api/docs/models/gpt-6.2-sol)、[GPT-6.2 Astra](https://developers.openai.com/api/docs/models/gpt-6.2-astra)、[GPT-6.1 Sol](https://developers.openai.com/api/docs/models/gpt-6.1-sol)、[GPT-6 Astra](https://developers.openai.com/api/docs/models/gpt-6-astra) | `low`、`medium`、`high`、`xhigh`、`max` |
| [GPT-5.5](https://developers.openai.com/api/docs/models/gpt-5.5)、[GPT-5.4](https://developers.openai.com/api/docs/models/gpt-5.4)、[GPT-5.4 mini](https://developers.openai.com/api/docs/models/gpt-5.4-mini)、[GPT-5.2](https://developers.openai.com/api/docs/models/gpt-5.2) | `none`、`low`、`medium`、`high`、`xhigh` |
| [GPT-5.4 Pro](https://developers.openai.com/api/docs/models/gpt-5.4-pro)、[GPT-5.2 Pro](https://developers.openai.com/api/docs/models/gpt-5.2-pro) | `medium`、`high`、`xhigh` |

这 17 个型号均未列出 `ultra` 或 `minimal`。工作台不会自动换成相邻档位。自定义模型目录中的 `reasoning_efforts` 为逐型号的有序白名单，省略或空数组代表只允许默认行为。旧目录如需启用选择器，请根据供应商的具体型号说明补齐该字段。图片型号只接受空数组或省略。

[推理与输出计费](https://developers.openai.com/api/docs/guides/reasoning)共用每次 8,192 Token 的生成上限，包括不可见的推理 Token。月度预算按同一上限预留。上游 `usage.output_tokens` 已包含 `output_tokens_details.reasoning_tokens`，工作台只按前者结算一次。提高推理强度可能增加延迟和用量，甚至在出现可见回答之前耗尽输出预算。这时界面提示输出达到上限，若用量完整仍按实际用量结算，用量缺失或矛盾则待核对。工作台不申请或展示内部推理内容和摘要。

## 调用边界

月度额度会预留搜索工具费和检索内容、附件及模型输出的估算费用。图片按张预估，PDF 按文件大小预估，生图结合质量与宽高比预估。实际文档页数、检索长度与图像用量可能超出估算。平台限额模式只统计，工作台不拦截金额。生图成功但用量未知时返回图片和待核对提示。

只通过 HTTPS 请求官方 `api.openai.com` 的 `/v1/responses` 与 `/v1/images/generations`。禁止重定向和自动重发。服务只在内存中处理请求正文、密钥和上游事件，返回经过筛选的内容和固定中文错误。上游仍会处理这些数据，`store: false` 不能保证供应商零留存。

- 对话最多带 64 个完整历史轮次和当前问题，合计 192 KiB UTF-8 字节，另可带 32 KiB 智能体指令。不允许客户端指定系统消息、供应商 URL 或任意工具。模型输出上限 8,192 Token，用户主动开启并获授权时最多调用 3 次 [web_search](https://developers.openai.com/api/docs/guides/tools-web-search)。仅返回真实检索结果中的 HTTP(S) 引用。
- [文件输入](https://developers.openai.com/api/docs/guides/file-inputs)仅限本轮，最多 4 件，共 8 MiB。检查扩展名、MIME 和基础文件签名，TXT/Markdown/CSV 要求无 NUL 的 UTF-8。图片用 input_image，PDF 用 input_file，文本在用户消息中作为外部资料标注。文件签名检查不能替代完整解码或病毒扫描。
- [流式事件](https://developers.openai.com/api/docs/guides/streaming-responses)仅在收到 response.completed 后算成功，流提前断开视为中断。客户端取消会使网关尽力关闭上游连接。供应商可能已开始处理，无法保证退费。
- [文生图](https://developers.openai.com/api/reference/resources/images/methods/generate/)每次仅生成一张 PNG。支持 1024×1024、1536×1024、1024×1536 和 low、medium、high。提示词不超过 32,000 字符。禁止自动重试。

## 隔离联调

运行 `cargo test --lib mock_ui -- --ignored --nocapture` 启动测试专用的本地模拟上游和临时数据库。浏览器访问 http://127.0.0.1:19151/，使用测试账号完成首次设置。结束用 Ctrl+C。测试数据不会写入正式数据库。上游替身只在 Rust 测试构建中存在，不能在生产环境通过修改服务地址或环境变量切入。

首次联调前请先构建 Web 资源。发送“慢”模拟长时间流式响应，便于测试停止。发送“断线”“缺少统计”“测试错误”或“未检索”分别验证异常结束、无用量、上游错误或模型未调用搜索工具。仅限模拟环境使用这些测试用例，不要填写真实凭据。
