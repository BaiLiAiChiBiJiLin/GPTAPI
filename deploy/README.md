# GPT-API 在宝塔 Linux 服务器上的独立部署

本包供 Ubuntu 26.x x86_64 和 systemd 使用。程序内含前端、Rust 网关及 SQLite。用户通过同一个 HTTPS 地址访问同一份账号、成员权限、月额度和用量记录。管理端不提供成员聊天原文。浏览器和桌面的本地聊天仍需分别备份。

安装脚本只创建专用 Linux 用户和服务，默认监听 `127.0.0.1:9151`。脚本不会安装或重载 Apache、Nginx，亦不会改变宝塔面板、开放防火墙、申请证书或覆盖其他站点。宝塔的 SQLite 列表只是管理入口，服务启动时会自动创建数据库。不要将数据库文件或安装包放进网站根目录。

## 1. 确定 HTTPS 入口

首选独立子域名，例如 `https://chat.example.com`。为它准备正确的 DNS 记录和完整的受信 TLS 证书链。若 443 已由 Apache 管理，在同一个 Apache 中增加独立虚拟主机。若 443 由其他前端占用，通过该前端增加独立域名反代，或另选一个经确认可用的 HTTPS 端口。不要停止现有站点。

也支持独立的 IP 和端口，例如 `https://192.0.2.10:8443`。必须使用证书主题备用名称中列有该 IP 地址的受信证书。端口不同的同一台主机可能共享 Cookie，尽量使用专用域名。以上域名和 IP 均为示例。请勿用宝塔管理面板的端口、含证书警告的地址或明文 HTTP 承载账号和密钥。

## 2. 在受信服务器上安装

将压缩包和同名 `.sha256` 文件通过可信通道送到非公开目录。先与开发机的校验值核对，再以管理员身份在专用空目录解压。保证该目录不可由其他用户写入。安装脚本需要 bash、systemctl、openssl、curl、getent、useradd、flock 和 ss，不需要单独的数据库服务器或 Node。

```bash
sha256sum -c GPT-API-Linux-x64.tar.gz.sha256
mkdir gpt-api-release
tar -xzf GPT-API-Linux-x64.tar.gz -C gpt-api-release
cd gpt-api-release
./install.sh --check https://chat.example.com 9151
sudo ./install.sh https://chat.example.com 9151
```

`--check` 仅校验网址、端口和本地包格式。首次安装时请改成实际地址，使用小写域名，不带路径和结尾斜线。第二个参数是内部回环端口。若 9151 已占用，请另选空闲端口，并同步修改反向代理的目标端口。IP 方式的首装命令例如 `sudo ./install.sh https://192.0.2.10:8443 9151`。这两种首装方式只选一种。

| 路径 | 用途 |
|---|---|
| `/opt/gpt-api/gpt-api-server` | 静态 Linux x86_64 程序 |
| `/etc/systemd/system/gpt-api.service` | 以无登录权限的 gpt-api 用户运行 |
| `/etc/gpt-api/server.env` | `BAILI_ORIGIN`、`BAILI_DATA_DIR` 和 `BAILI_PORT`。沿用旧环境变量名以兼容现有配置 |
| `/etc/gpt-api/secrets.env` | root 专属 0600 文件，保存首装码及可选的凭据文件路径。通过 systemd 凭据机制读取 |
| `/var/lib/gpt-api/baili.db` | 自动迁移的 SQLite 文件。坚持使用本机磁盘，勿用 NFS、共享盘或网盘同步 |
| `/var/backups/gpt-api/` | 仅 root 可访问的停服快照 |

可在主机检查进程状态。回环探测要保留配置中的外部 Host，非标准 HTTPS 端口也要写入，例如 `192.0.2.10:8443`。

```bash
sudo systemctl status gpt-api.service --no-pager
curl --noproxy '*' -fsS -H 'Host: chat.example.com' -H 'X-Forwarded-Proto: https' http://127.0.0.1:9151/api/session
```

## 3. 配置独立站点

示例主机使用 Apache 2.4 和独立的 80 端口 HTML 站点。保留现有 HTTP 虚拟主机、网站根目录 `/www/wwwroot/example-site` 及其中所有文件。仅选择以下一种前端，不要同时让 Apache 和 Nginx 争用同一端口。

### 3.1 宝塔 Apache 2.4

1. 先核对当前 Apache 的模块、虚拟主机与端口。宝塔常用命令如下，实际路径以面板中正在运行的 Apache 为准。确认有 `ssl`、`proxy`、`proxy_http`、`headers`、`env`、`authz_core`、`log_config` 模块。

   ```bash
   sudo /www/server/apache/bin/apachectl -M
   sudo /www/server/apache/bin/apachectl -S
   sudo ss -ltn
   ```

2. 备份配置，在宝塔 Apache 的已加载虚拟主机目录中新增专属文件，例如 `gpt-api.conf`。通过现有配置的 `Include` 确认目录，避免覆盖其他文件。以 `apache.conf.example` 为模板，仅对新站点应用配置。以下两种方案择一，均须更换证书链和私钥路径。每个端口在 Apache 全局配置只声明一次 `Listen`，若已有监听就不要重复添加。

   | 配置项 | 独立子域名 | 受信 IP 专用端口 |
   |---|---|---|
   | `BAILI_ORIGIN` | `https://chat.example.com` | `https://192.0.2.10:8443` |
   | 缺少监听时在虚拟主机块之前添加 | `Listen 443 https` | `Listen 8443 https` |
   | 虚拟主机声明 | `<VirtualHost *:443>` | `<VirtualHost *:8443>` |
   | `ServerName` | `chat.example.com` | `192.0.2.10:8443` |
   | `Require expr` 中 Host 文字 | `chat.example.com` | `192.0.2.10:8443` |
   | 证书要求 | 域名匹配且链可信 | IP 地址须在证书的 IP 类型 SAN 中，且链可信 |

3. 保留 `ProxyPreserveHost On`、`X-Forwarded-Proto https` 和同源请求头，确保特殊端口完整送至 Rust。初装时允许 `X-Setup-Code`。若改了内部端口，模板末尾两处 9151 都要更新。请勿启用对话接口的压缩、缓存或输出缓冲，亦不要在宝塔、WAF、CDN 或全局日志中采集请求头与正文。HTTP 代理使用 `mod_proxy_http`，不要依赖仅用于 AJP 或 FastCGI 的 `flushpackets`。
4. 用 `sudo /www/server/apache/bin/apachectl -t` 校验，再用 `-S` 确认原 80 端口站点无变化且新映射独立。检查通过后，在宝塔中对 Apache 做平滑重载。分别验证旧 HTTP 站点仍呈现原页面，以及新 HTTPS 站点的 `/api/session` 成功响应。只给授权用户开放所选 HTTPS 端口，禁止将 9151 直接暴露到公网。

参考 [Apache 反向代理和 Host 转发](https://httpd.apache.org/docs/2.4/mod/mod_proxy.html#proxypreservehost)、[HTTP 代理传输](https://httpd.apache.org/docs/2.4/mod/mod_proxy_http.html) 与 [Apache 证书配置](https://httpd.apache.org/docs/2.4/mod/mod_ssl.html#sslcertificatefile)。

#### 可选方案 · 原 HTML 站点保留在 80，GPT-API 独占 8443

此方案适合固定公网 IPv4、尚未准备独立域名的服务器。以下命令由主机管理员按需执行，`install.sh` 不会运行它们。先确认 8443 空闲，80 上按公网 IP 请求能访问原站点。签发和续期都需要让验证机构通过 80 端口读取 `/.well-known/acme-challenge/` 下的临时文件。按 [Let's Encrypt 的 IP 证书说明](https://letsencrypt.org/2026/03/11/shorter-certs-certbot)，IP 证书的 Webroot 模式需要 Certbot 5.4 或更高版本。

##### 宝塔配置与验证目录示例

原站点 `/www/server/panel/vhost/apache/html_203.0.113.10.conf` 包含 `Alias /.well-known/ /www/wwwroot/example-acme/`。Apache 从别名目录读取验证文件。在这种配置下直接传入 `-w /www/wwwroot/example-site` 会导致验证请求返回 404。请保留原站点配置，不要覆盖 Alias。

仓库内的 `deploy/baota-ip-tls.sh` 是独立的站点专用脚本，未包含在通用 Linux 安装包中。先把示例 IP、文档根目录和别名路径替换为自己的配置。示例使用 `https://203.0.113.10:8443` 与回环端口 9151。核对脚本并将其保存在仅 root 可写的目录，先执行只读检查。检查不会创建验证目录、申请证书、重载 Apache 或更改防火墙。

```bash
sudo bash ./baota-ip-tls.sh --check
```

脚本检查原站点及其加载的子配置，按实际映射选择验证目录。

| Apache 映射 | Certbot 的 Webroot | 验证文件最终位置 |
|---|---|---|
| 上述宝塔 Alias | `/var/lib/gpt-api-acme/validation` | `/www/wwwroot/example-acme/acme-challenge/` |
| 原站点直接提供验证文件，无 Alias | `/www/wwwroot/example-site` | `/www/wwwroot/example-site/.well-known/acme-challenge/` |

检查通过且确认要执行配置后，运行 `sudo bash ./baota-ip-tls.sh --apply`。若检测到上述 Alias，脚本仅在 root 专属的 `/var/lib/gpt-api-acme/validation`（0700）中创建 `.well-known` 软链接，目标固定为 `/www/wwwroot/example-acme`。遇到其他映射、异常软链接或目录冲突会中止。保留该目录和链接供续期使用。不要把证书、账户文件、私钥或配置复制到别名目录。

脚本复用已验证的受管证书，首次签发时先在 `/var/lib/gpt-api-acme/staging` 测试，通过后在 `/var/lib/gpt-api-acme/prod` 正式签发。首次注册可能需要在 Certbot 终端确认条款。专属定时器 `gpt-api-ip-renew.timer` 每六小时检查一次续期。新证书签发成功且 Apache 配置检查通过后才平滑重载。用 `sudo systemctl status gpt-api-ip-renew.timer --no-pager` 核对状态，并单独监控 6 天有效期的公网证书。使用此脚本后，请跳过下方通用手动方案，避免重复签发或配置两套定时器。

##### 其他未设置 Alias 的服务器手动配置

以下示例仅适用于已确认 `/.well-known/acme-challenge/` 由 `/www/wwwroot/example-site` 直接提供的站点。填入自己控制的公网 IP。若验证路径受限，先解决验证条件，勿关闭原站点防护。使用其他 HTTPS 端口时需同步调整外部地址、模板和访问规则。

```bash
ip=192.0.2.10
sudo certbot --version
sudo certbot certificates
stage=$(sudo mktemp -d /var/lib/gpt-api-acme-test-XXXXXXXX) &&
sudo certbot certonly --staging --preferred-profile shortlived \
  --webroot --webroot-path /www/wwwroot/example-site --ip-address "$ip" \
  --config-dir "$stage/config" --work-dir "$stage/work" --logs-dir "$stage/logs"
```

测试账户、配置、证书和日志都在单独的受限目录下。测试证书不受信任，不要导入客户端或配置到 Apache。仅当验证成功且正式证书列表中没有 `gpt-api-ip` 或相同 IP 的既有证书时，才执行下列首次签发命令。若已有在用证书，先核实管理方式及复用条件，勿替换其他站点的证书。

```bash
sudo certbot certonly --preferred-profile shortlived --cert-name gpt-api-ip \
  --webroot --webroot-path /www/wwwroot/example-site --ip-address "$ip"
sudo certbot certificates --cert-name gpt-api-ip
sudo openssl x509 -in /etc/letsencrypt/live/gpt-api-ip/fullchain.pem \
  -noout -dates -ext subjectAltName -checkip "$ip"
```

**离线生成专属虚拟主机。** 在解压目录执行以下命令只生成待审阅文件，不改动 Apache。保持 `ip` 为同一实际公网 IP，核实正式证书路径与输出一致。此例假设尚无 8443 监听，内部端口为 9151。

```bash
(
  set -euC
  ./install.sh --check "https://$ip:8443" 9151
  sed -e 's/^# Listen 8443 https$/Listen 8443 https/' \
      -e 's/^<VirtualHost [*]:443>$/<VirtualHost *:8443>/' \
      -e 's|/path/to/chat[.]example[.]com/|/etc/letsencrypt/live/gpt-api-ip/|g' \
      -e "s/chat[.]example[.]com/$ip:8443/g" \
      apache.conf.example > gpt-api-ip.conf.review
)
```

核对 `gpt-api-ip.conf.review` 的 `Listen`、`ServerName`、Host、证书链、私钥和回环地址。按上节第 2 至 4 步把审核后的内容放入全新独立虚拟主机文件，校验后平滑重载。若配置检查失败，先撤回此次新增的文件，保留旧站点。按访问策略单独核对云安全组和主机防火墙。用受信客户端执行 `curl -fsS "https://$ip:8443/api/session"`，不要关闭证书校验。

**为 6 天有效期的 IP 证书启用自动续期。** 核实下方绝对路径确实控制宝塔正在使用的 Apache 且仅管理员可修改。检查已有 Certbot 全局钩子，确保不会重复操作其他服务。仅为本证书保存部署钩子，新证书签发成功且配置校验通过才平滑重载。

```bash
sudo /www/server/apache/bin/apachectl -S
sudo /www/server/apache/bin/apachectl -t
sudo certbot reconfigure --cert-name gpt-api-ip \
  --deploy-hook '/www/server/apache/bin/apachectl -t && /www/server/apache/bin/apachectl graceful'
sudo certbot renew --cert-name gpt-api-ip --dry-run
systemctl list-timers --all | grep -i certbot
```

确认已启用的定时器或计划任务至少每天检查两次。若没有自动任务，用管理员计划任务每天两次运行 `certbot renew --cert-name gpt-api-ip --quiet`，使用实际 Certbot 绝对路径。为续期失败、部署钩子失败及公网证书临近过期设置告警，首次续期后再核对外部证书到期时间。避免强制重复签发。详见 [Certbot 续期与部署钩子](https://eff-certbot.readthedocs.io/en/stable/using.html#renewing-certificates) 和 [Apache 平滑重载](https://httpd.apache.org/docs/2.4/programs/apachectl.html)。

### 3.2 仅当实际入口为 Nginx 时

在宝塔新建独立站点，把 `nginx.conf.example` 作为参考。若面板已有 SSL 或 server 块，只合并本应用所需内容，避免重复的 listen、location 或证书配置。不要将整个示例粘贴到其他站点中。

1. 替换 `listen`、`server_name`、证书和私钥路径，以及 `$http_host` 精确比对的值。IP 示例中分别为 `8443 ssl`、`192.0.2.10` 和 `192.0.2.10:8443`。外部 443 地址在 Host 比对和 `BAILI_ORIGIN` 中省略端口。
2. 保留 `Host $http_host` 和 `X-Forwarded-Proto https`。同源转发根路径和 `/api/`，只转给内部回环端口。禁用反代缓存、响应与请求缓冲、重复转发及请求正文日志，保留 HTTP/1.1。检查宝塔、WAF、CDN 及其他代理层，勿记录敏感请求头、凭据、请求或响应正文。初装时需透传 `X-Setup-Code`。
3. 用实际运行的 Nginx 执行配置检查。宝塔常用位置是 `/www/server/nginx/sbin/nginx -t`。通过后仅重载对应前端。按团队网络策略只允许所需用户访问 HTTPS 入口。不要对外开放 9151 或共享 SQLite 文件。
4. 在客户端确认 HTTPS 无警告，访问 `https://chat.example.com/api/session` 检查响应，首次应显示 `initialized` 为 false。不要在未经信任的终端或录屏环境中操作首装码。

## 4. 创建唯一管理员

安装会用系统加密随机源生成 24 个随机字节，保存为 48 个小写十六进制字符。安装输出不会显示该码。管理员在不记录终端内容的本机可信控制台单独读取首装码。

```bash
sudo sed -n 's/^GPT_API_SETUP_CODE=//p' /etc/gpt-api/secrets.env
```

仅在自己的 HTTPS 站点上填写首装码、管理员账号与密码。原始安装包和日志中均无预设密码。不要把首装码、管理员密码或 API Key 发给他人，也不要放进网址。首次管理员创建成功后，在可信本机执行 `sudoedit /etc/gpt-api/secrets.env`，删除整行 `GPT_API_SETUP_CODE=…`，保留该文件。按下节为专属 Key 配置独立的加密主密钥。保存后执行 `sudo systemctl restart gpt-api.service`。可再将示例中 `/api/setup` 的拒绝规则启用。

管理员在各处通过同一 HTTPS 站点登录。首次创建管理员请使用浏览器，完成后桌面端才能验证团队服务。桌面端在登录页或左下角账号菜单中选择“切换服务器”，也可按 `Ctrl + Shift + S` 或按住 Shift 启动，填入相同的 HTTPS 根地址，核对后点击“信任并连接团队服务”。切换前先保存正在编辑的内容。若管理信息对不上，检查桌面是否仍连接本机、域名与端口是否一致、服务是否使用正确的数据目录。新服务器不会自动带入原 Windows 本机数据库。迁移前先在两个环境单独备份，不要合并两个正在运行的 SQLite 实例。

<a id="openai-admin"></a>

## 可选的 OpenAI 管理接口

默认关闭。它允许唯一的工作台管理员对已绑定的「OpenAI 平台限额」员工读取 Key 状态并单独提交权限或月度限额。员工只使用工作台账号和密码。管理员仍在 OpenAI 网站手动创建员工项目 Key。应用没有创建、撤销密钥或改变组织设置的通用管理接口。

1. 先完成 HTTPS 反代和工作台管理员初始化。确认代理不记录凭据、请求正文或响应。使用单实例服务，保持回环端口不对公网开放。
2. 员工凭据加密需要独立主密钥。已有绑定时必须沿用原密钥。首次启用时在服务器本地生成 32 个随机字节，编码成 64 个十六进制字符。文件位置示例为 `/etc/gpt-api-vault/master.key`。主密钥与 SQLite 分开备份。
3. 经组织所有者授权后才启用 Admin Key。管理凭据具有组织级影响，服务进程被攻破时应用内的项目限制无法保护组织。若创建界面提供范围选项，仅开放项目 Key 读取、写入。设置短有效期并规划轮换。如果组织无法接受其实际授权范围，请保留手动管理。
4. 通过受信任且无录制的服务器通道将 Admin Key 单独放入 `/etc/gpt-api-vault/openai-admin.key`。文件只含一行凭据。两个密钥文件都归 gpt-api 用户，权限为 0600。目录由 root 管理并仅允许服务组穿行，不能经过符号链接。不要把密钥放在网站目录、安装包、宝塔脚本库、命令行参数、聊天或员工输入框。
5. 在 `/etc/gpt-api/secrets.env` 中设置以下变量，项目 ID 替换成实际值。仅启用员工专属 Key 时只需第一行。其余两行同时配置或同时移除。Admin Key 明文始终放在单独文件内。

```dotenv
GPT_API_VAULT_KEY_FILE=/etc/gpt-api-vault/master.key
GPT_API_OPENAI_PROJECT_ID=proj_example
GPT_API_OPENAI_ADMIN_KEY_FILE=/etc/gpt-api-vault/openai-admin.key
```

重启服务后，以管理员登录「成员与权限」。仅能管理名称完全等于 `GPT-API-员工账号`、项目内脱敏信息唯一匹配的 Key。核对平台 Key ID 后再确认。权限提供 Responses 写入、Responses 写入和模型请求、全部只读三个预设。未选择的字段保持不变。平台返回不含完整权限，变更后到 OpenAI 核对。支出限制由平台执行，可能有延迟。

SQLite 的 `openai_key_audit` 记录时间、操作人、员工、账号版本、平台 Key ID、权限预设、金额变更和提交结果。`accepted` 表示收到与目标相符的成功响应，`unknown` 表示未能确认结果。遇到未知结果先在平台核对。关闭管理接口时移除后两项配置并重启服务。如需撤销 Admin Key，请通过 OpenAI 管理页面另行操作。服务快照不包含该凭据，也无法撤销已提交的平台修改。

参考 [OpenAI 管理权限](https://help.openai.com/en/articles/9687866-admin-and-audit-logs-api-for-the-api-platform)、[更新项目 Key](https://developers.openai.com/api/reference/resources/admin/subresources/organization/subresources/projects/subresources/api_keys/methods/update/) 和 [硬性支出限额](https://developers.openai.com/api/docs/guides/spend-limits)。

## 5. 更新、备份和回滚

操作会短暂停服并中断正在进行的生成请求，请选择空闲时段。使用本包内的安装脚本，需预留足够磁盘空间。

```bash
sudo ./install.sh --backup
sudo ./install.sh --update
sudo systemctl status gpt-api.service --no-pager
```

`--backup` 先停止进程，完整复制数据目录、程序、服务单元和非秘密配置，再恢复原先运行状态。`--update` 从新版本的解压目录执行，自动先备份一次，沿用账号库和受限配置。输出中会提供快照目录。快照含账号与登录会话摘要，离机备份时请加密。它不含 `secrets.env`、TLS 私钥、反代配置或各端聊天历史，这些内容按不同安全要求单独保管。不要在 SQLite 活跃写入时只复制 db 主文件。

回滚会把程序、非秘密配置和数据库恢复到同一时间点，并启动服务。指定快照后的账号变更、会话吊销和账本可能回退，请先在入口暂停外部访问。以下命令中的快照名称请替换成自己的实际名称，不能传入目录路径。

```bash
sudo ls -1 /var/backups/gpt-api
sudo ./install.sh --rollback snapshot-20261229T120000Z-AbC123
```

操作前会再次保留当前快照。回滚还会在 `/var/lib/gpt-api-rollback-*` 留下之前的数据目录。确认恢复结果、账号状态、会话安全、配置和账本无误后再恢复入口。故障时先查看 `systemctl status gpt-api.service`，检查端口冲突、磁盘可用空间、文件权限和证书。若更新或回滚中断，核对完整快照和数据目录再决定恢复方式，不要直接删除数据库或重新初始化。

技术依据见 [Nginx 代理模块](https://nginx.org/en/docs/http/ngx_http_proxy_module.html)、[systemd 服务凭据](https://www.freedesktop.org/software/systemd/man/latest/systemd.exec.html#Credentials) 和 [SQLite WAL](https://sqlite.org/wal.html)。
