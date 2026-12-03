# 打包完成钉钉群通知设计

日期：2026-12-03
状态：已实现（2026-12-03），待用真实群 webhook 实机验收
关联：实现见 `src-tauri/src/dingtalk/`（`mod.rs` / `webhook.rs`）、
`src-tauri/src/commands/dingtalk.rs`、`src/components/ProjectConfig.vue`

## 1. 背景与问题

项目页打包（普通打包 / ZIP 打包）目前的结果只留在本机：进度走 `pack-progress` 事件，
成败与错误明细显示在「项目」页底部。团队里打包的人多、项目多，包打完了别人不知道，
出错也只有打包的人自己看得见。

需求是打包结束后自动往钉钉的指定群发一条消息。讨论中明确了两点：

- **每个项目配自己的群**，不是一个全局群。
- **成功和失败都发**，失败也要让群里知道。

钉钉官方开源的 `dingtalk-workspace-cli`（`dws`）能发消息，但不适合这个场景：

- 它走 OAuth 个人身份，每个使用者都要 `dws auth login`，还要企业管理员在开放平台开
  「CLI 访问管理」，装到别人电脑上是额外负担。
- 单条群通知用不上它的读消息 / 事件订阅能力。

群自定义机器人（incoming webhook）才是对口的：一个 URL，POST 一段 JSON，不依赖本机装
任何东西，也不需要用户登录。

> 备注：本机那份 `dws` 因为 pnpm 10 拦截 postinstall 没解出二进制（`pnpm` 的
> `.modules.yaml` 里 `ignoredBuilds` 记着它），修复方式是在包目录跑
> `DWS_NO_SKILLS=1 node install.js`。这与本设计无关，不在改动范围内。

## 2. 目标 / 非目标

目标：

- 项目配置里填群机器人 webhook，打包结束（成功或失败）自动发一条 Markdown 消息到该群。
- 消息含项目名、结果、文件数、耗时、产物路径、机器名；失败时带错误原因。
- 通知失败不影响打包结果，也不能静默——要在项目页底部日志里看到「钉钉通知失败：…」。
- 配置支持「加签」模式，密钥同样存在项目配置里。
- 配置页提供「发送测试消息」，不为了验证通知真去打一次包。

非目标：

- 不做单聊、`@` 指定人、DING、读消息、事件订阅。这些要换 `dws` 或企业内部应用机器人，
  本期不做。
- 不做全局默认群 + 项目覆盖的两级继承。项目没填就不发。
- 不做通知开关。填了 webhook 就发，不填不发。
- 不做重试队列、离线补发。发不出去就记一条日志。
- 不引入 `dws` 或任何新的外部二进制。

## 3. 数据模型与兼容

`src-tauri/src/models.rs` 的 `ProjectConfig` 追加三个字段：

```rust
/// 钉钉群机器人 webhook 完整地址（含 access_token）。None = 该项目的打包不发通知。
#[serde(default)]
pub dingtalk_webhook: Option<String>,
/// 机器人「加签」密钥（SEC 开头）。None = 机器人安全设置不是加签模式。
#[serde(default)]
pub dingtalk_secret: Option<String>,
/// 机器人安全设置为「自定义关键词」时的关键词。v1 不使用，见 §9。
#[serde(default)]
pub dingtalk_keyword: Option<String>,
```

`PackResult` 追加一个字段，把通知结果带回前端：

```rust
/// 本次打包的钉钉通知结果；没配 webhook 时为 None
#[serde(default)]
pub notify: Option<NotifyOutcome>,

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NotifyOutcome {
    pub ok: bool,
    /// 失败原因（已脱敏，不含 webhook/token）；成功时为「已发送到钉钉群」
    pub message: String,
}
```

兼容性：

- 老项目数据没有这三个字段，`#[serde(default)]` 让它们反序列化成 `None`，不需要迁移。
- 项目内容存在 `ws-workbench.db` 的加密 `payload` 列里（[data.md](../../data.md)），
  新字段自动跟着整份密文走，不需要额外加解密（第 5 节要求已满足）。
- 通知结果只加在返回值上，不改 `PackProgress`，进度事件契约不变。

前端 `src/types/index.ts` 的 `ProjectConfig` 同步加三个可选字段，`PackResult` 加
`notify?: NotifyOutcome`。

**容易漏的一处**：`src/components/ProjectConfig.vue` 的 `saveProjectNow()` 是白名单式
构造 emit 载荷的，只传 name / source_dir / output_dir / pack_*。新字段必须加进去，
否则改了也不落盘。

## 4. 发送流程

通知放在命令层，不进 `packer/`：打包器保持「只碰文件系统」的纯逻辑，方便单测。

`src-tauri/src/commands/project.rs`：

```rust
#[tauri::command]
pub async fn pack_project(app, project, default_exclude) -> Result<PackResult, String> {
    let mut result = packer::pack_project(&app, &project, &default_exclude);
    match result.as_mut() {
        Ok(pack) => pack.notify = dingtalk::notify_pack_finished(&project, pack).await,
        Err(err) => { dingtalk::notify_pack_failed(&project, err).await; }
    }
    result
}
```

`pack_to_zip` 同样处理。要点：

- **同步等待，最多 3 秒**（`reqwest::Client` 的 timeout）。不用 fire-and-forget，
  免得为「发没发出去」再引入一条事件契约（第 10 节：事件越多，清理和排查成本越高）。
  3 秒换一个确定的结果，值得。
- 网络失败**绝不改变**打包的返回值：包已经打好，`Ok(PackResult)` 照常返回，
  `notify.ok = false`。
- 失败路径（`Err`）也发一条，此时没有 `PackResult`，消息只带项目名和错误原因。
- 没配 webhook 时 `notify_pack_finished` 直接返回 `None`，不发、不读超时、不建客户端。

## 5. 消息与签名

新增模块 `src-tauri/src/dingtalk/`：

- `mod.rs`：门面 `notify_pack_finished` / `notify_pack_failed` / `test_webhook`，
  以及纯函数 `build_finished_message` / `build_failed_message`。
- `webhook.rs`：签名、发请求、脱敏。

不碰系统 API，纯 HTTP，因此**不需要** `macos.rs` / `windows.rs` 平台拆分
（第 7 节管的是 `NSRunningApplication` / `winreg` 这类系统调用）。

请求体：

```json
{ "msgtype": "markdown", "markdown": { "title": "✅ 打包完成 · 项目名", "text": "..." } }
```

成功消息正文（Markdown）：

```
### ✅ 打包完成 · <项目名>
- 类型：Layui
- 文件：128 个（跳过 4）
- 耗时：3.2s
- 产物：/Users/.../output
- 机器：fengwenshan-mbp
```

失败消息：

```
### ❌ 打包失败 · <项目名>
- 原因：<错误信息，截断到 200 字>
- 机器：fengwenshan-mbp
```

机器名取 `sysinfo::System::host_name()`，取不到就整行省略（不显示「未知」）。
类型名沿用前端已有的展示文案。

加签（钉钉自定义机器人「加签」模式）：

```
stringToSign = timestamp + "\n" + secret
sign = base64(HMAC-SHA256(key = secret, data = stringToSign))
POST <webhook>&timestamp=<ts>&sign=<urlencode(sign)>
```

`hmac` + `sha2` + `base64` 都已在 `Cargo.toml` 里，不加依赖。`sign` 里的 `+` `/` `=`
必须 URL 编码，否则签名校验不过。

响应处理：钉钉返回 `{"errcode":0,"errmsg":"ok"}` 才算成功；`errcode != 0` 当失败，
`errcode == 310000` 时错误文案额外提示「机器人安全设置可能是关键词/IP 白名单模式，
本通知只支持加签」。HTTP 非 2xx 同样算失败。

## 6. 安全：token 必须脱敏

webhook URL 里的 `access_token` 等价于凭证，拿到它就能往群里发任意消息。

- **不写日志、不进错误文案、不进通知正文。**
- `reqwest` 的错误信息（`Display`）会把完整 URL 带出来，所以失败时**不能直接透传
  `e.to_string()`**。统一走 `mask_webhook(url) -> String`：只保留 `scheme://host`，
  丢掉 path 和 query，日志里形如 `https://oapi.dingtalk.com（已脱敏）`，
  再附 HTTP 状态码。
- 落盘在加密 payload 里，不需要额外处理；不写 `config.json`、不进 `env`。
- 「发送测试消息」命令的入参是前端传来的 webhook，只用于本次请求，不落盘、不打日志。

## 7. 界面

项目「配置」页，在「打包排除规则」之后加一段「钉钉通知」（只在 `showPackRules` 为真时
显示，和打包规则同进同退）：

- 输入框：群机器人 Webhook 地址。placeholder 给格式：
  `https://oapi.dingtalk.com/robot/send?access_token=...`
- 输入框：加签密钥（可选）。用 `title` / tooltip 说明：机器人「安全设置」选「加签」时填
  `SEC` 开头的密钥；不填表示机器人没开加签。
- 按钮：**发送测试消息**。点了立即反馈成功/失败，失败时把脱敏后的原因显示出来。
- 保存沿用现有 500ms 防抖 + `saveProjectNow()`。

不写常驻说明小字（第 10 节）。字段含义靠 label 和 placeholder 表达；安全设置怎么选放
tooltip，需要看的时候才出现。

## 8. 契约

新增命令（`src-tauri/src/lib.rs` 的 `invoke_handler` 注册）：

```rust
#[tauri::command]
pub async fn dingtalk_test_webhook(webhook: String, secret: Option<String>) -> Result<(), String>;
```

- 入参为空 / 不是 `http(s)://` 开头时直接报错，不发请求。
- 返回 `Err` 的内容已脱敏。

前端封装在 `src/api/project.ts`（或新建 `src/api/dingtalk.ts`）：

```ts
export function testDingtalkWebhook(webhook: string, secret?: string): Promise<void>
```

**不加新事件**。通知结果随 `pack_project` / `pack_to_zip` 的返回值一起回去，
`usePack()` 里把 `result.notify` 失败的那条追加到现有日志文案（`error` 或结果区）。
这符合第 10 节「需要返回值/错误/超时的动作走 command，事件只做状态变化通知」。

## 9. 关键词模式（v1 不做）

钉钉自定义机器人的安全设置三选一：自定义关键词 / 加签 / IP 地址白名单。

- 选「关键词」时，消息正文必须包含该关键词，否则返回 `errcode 310000`。
- 选「IP 白名单」时，本机公网 IP 必须在名单里，办公网出口经常变，不可行。

v1 只支持加签，`dingtalk_keyword` 字段先留着但不使用。真遇到只开关键词的机器人，
再决定是把它写进正文末尾一行，还是干脆不支持。这一条写进 §10 的风险里。

## 10. 验证

单元测试（`#[cfg(test)]`，纯逻辑，不联网）：

- `sign(timestamp, secret)`：固定 timestamp + secret 的期望值（实施时用 openssl 独立算
  一次硬编码进去，避免自己验自己）。
- `build_finished_message` / `build_failed_message`：字段齐全、错误截断到 200 字、
  机器名为空时不留空行。
- `mask_webhook`：含 token 的 URL 输出里不出现 token；非法 URL 不 panic。
- 错误文案：`errcode 310000` 命中关键词提示分支。

集成测试（本地 mock，`tokio` 已在 dev-dependencies）：

- 起一个 `TcpListener` 收一次请求，断言：method 是 POST、`Content-Type: application/json`、
  body 里 `msgtype == "markdown"`、带 `timestamp` 和 `sign` 两个 query 参数。
- 断言失败路径：返回 500 或 `errcode != 0` 时 `NotifyOutcome.ok == false`，
  且 `message` 里没有 token。

手工验收（按第 1 节重启后）：

1. 项目配置填测试群 webhook → 点「发送测试消息」→ 群里收到。
2. 真打一次包 → 群里收到「打包完成」，文件数 / 耗时 / 产物路径与界面一致。
3. 故意把 webhook 的 token 改错 → 打包仍然成功，底部日志出现脱敏后的失败原因。
4. 清空 webhook → 打包不发通知，`notify` 为 `null`。
5. 失败路径：把源目录删掉再点打包 → 群里收到「打包失败」。

## 11. 风险

- **网络与代理**：`reqwest` 默认只读 `HTTP_PROXY` / `HTTPS_PROXY` 环境变量，不读系统
  代理设置。Finder / 开始菜单启动的 GUI 进程通常没有这些变量。如果公司网络必须走代理，
  通知会静默超时（3 秒后记为失败）。先按默认实现，出现真实反馈再补系统代理读取。
- **关键词模式**：见 §9，配了关键词型机器人会一直失败，错误文案里会提示。
- **限流**：钉钉自定义机器人约 20 条/分钟。打包是低频手工操作，不额外限流。
- **打包变慢**：webhook 不通时每次打包多等最多 3 秒。相比包打一半失败，这个代价可接受；
  如果反馈太糟，再改成异步 + 事件。
