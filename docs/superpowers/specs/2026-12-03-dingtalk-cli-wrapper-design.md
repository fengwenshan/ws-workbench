# 钉钉 CLI 封装设计

日期：2026-12-03
状态：已实现（2026-12-03），待真实群实机验收
取代：[2026-12-03-dingtalk-pack-notify-design.md](2026-12-03-dingtalk-pack-notify-design.md)（webhook 方案，无法发送文件）
关联：实现见 `src-tauri/src/dingtalk/`（`mod.rs`、`cli/`）

## 1. 为什么换掉 webhook

第一版做的是「群自定义机器人 webhook + Markdown 通知」。真实需求是**把打好的 zip 文件本身发进群**，
而自定义机器人（incoming webhook）只支持 text / link / markdown / actionCard / feedCard，
**不支持文件**，也没有可用的文件上传接口。

发文件必须走应用机器人：企业内部应用的 accessToken → `media/upload` 上传媒体 →
`/v1.0/robot/groupMessages/send` 以 `msgKey=sampleFile` 发送。这条路要应用凭证、机器人编码、
媒体上传三套东西，而且 `media/upload` 对普通文件限 20MB（支持 zip）。

`dws`（DingTalk Workspace CLI）已经把这些封好了，还自带登录态（Keychain/DPAPI）与刷新。
代价是使用者本机要装 `dws` 并登录一次。

因为「别的地方也要发消息」，这版不是给打包特制一个函数，而是把 `dws` 封成可复用模块，
打包只是第一个调用方。

## 2. 目标 / 非目标

目标：

- 提供可复用的发送能力：`send_markdown(chat_id, title, content)`、`send_file(chat_id, path)`。
- 如实暴露本机状态：未安装 / 未登录 / 已登录 + 版本，错误文案直接可执行（给安装或登录命令）。
- 打包 ZIP 成功后把 zip 文件发到项目配置的群；超过 20MB 时改发文字说明。
- 配置页可按群名关键词搜群并选择，也可以直接粘 `openConversationId`。
- 消息是否带「AI 发送」角标由项目配置控制，默认带（钉钉默认行为）。
- 发送失败不影响打包结果，但必须可见（界面弹提示，打包失败时并进错误文案）。
- 超时可控：普通消息 60 秒，带文件 6 分钟。

非目标：

- 不直接调 OpenAPI（不自己管 accessToken / 媒体上传）。
- 不做消息订阅（`dws event consume` 的长驻 NDJSON 流是下一步，接口上留了位置）。
- 不做机器人身份（`send-by-bot`）——先用当前登录用户身份，够用且不需要应用凭证。
- 不内置 `dws` 二进制，不自动安装、不自动登录。

## 3. 模块结构与契约

```
src-tauri/src/dingtalk/
  mod.rs        // 对外 API：status / send_markdown / send_file / 打包通知
  cli/
    mod.rs      // 定位、执行、JSON 信封解析、错误分类（门面 + 共享逻辑）
    macos.rs    // 候选路径 + PATH 补齐（macOS）
    windows.rs  // 候选路径 + CREATE_NO_WINDOW（Windows）
```

平台拆分的理由（第 7 节）：macOS 要优先找 pnpm/npm 全局安装里的 Go 二进制
（包管理器生成的 `dws` 是 `#!/usr/bin/env node` 脚本，从 Finder 启动的应用 PATH 里没有 node），
Windows 只能执行 `.exe`（`Command` 跑不了 `.cmd`），并且要 `CREATE_NO_WINDOW` 防止黑框。
两边没有互相引用，共享逻辑都在 `cli/mod.rs`。

对外 API 是**同步**的：`dws` 是子进程，命令层用 `spawn_blocking` 调度，
这样模块本身可以在任何线程、任何测试里直接调用，不依赖 Tauri 运行时。

## 4. 依赖的 dws 契约

只依赖两条公开契约，不解析本地化文本：

1. `--format json` 的输出是 `{ ok, outcome, error }` 信封；失败时进程退出码非 0。
   `error.message` 是可直接展示的原因（不会带 token）。
2. `auth status --readonly --format json` 返回 `{ authenticated, message }`。

实际参数：

```
dws chat message send --conversation-id <cid> --title <t> --content <c> \
  --format json --yes --ai-tag=false

dws chat message send --conversation-id <cid> --msg-type file --file <path> \
  --format json --yes --ai-tag=false --timeout 300
```

- `--yes` 必须带：stdin 是 null，任何交互提示都会把进程挂住。
- `--ai-tag=false`：打包通知不该挂「AI 发送」角标。
- 输出解析前先钉死 C locale（第 8 节）。

## 5. 错误分类

| 情况 | 判定 | 给用户的文案 |
| --- | --- | --- |
| 找不到二进制 | `locate()` 返回 None / `NotFound` | 未找到 dws 命令，给安装命令 |
| 未登录 | `auth status` 返回 `authenticated=false` 且 message 明确 | 请执行 `dws auth login` |
| dws 明确失败 | 信封 `ok=false` 或 `outcome=failure` | 透出 `error.message` |
| 输出不是 JSON | 找不到 `{` 或解析失败 | 「返回了无法识别的输出」+ 前 200 字 |
| 超时 | 看门狗到期 kill | 「执行超时（N 秒）」 |
| 登录态不确定 | `--readonly` 给的是非空 reason | 不拦发送，让真实命令报错 |

嵌套的登录检查只做「不确定就放行」：宁可让发送去撞出准确错误，也不能因为状态读不出来就拒绝发送。

## 6. 打包侧行为

`commands/project.rs` 的 `apply_notify`：

- `pack_to_zip` 成功且产物是文件 → `send_file`（主力路径）。
- `pack_project` 成功 / `pack_to_zip` 成功但产物丢了 → `send_markdown` 发说明。
- 打包返回 `Err`（源目录没了等）→ `send_markdown` 发失败原因；通知也失败时把原因并进错误文案。
- 没配群 → 不碰 CLI、不起子进程、`notify` 为 `None`。

## 7. 数据模型

`ProjectConfig` 只用两个字段：

```rust
#[serde(default)] pub dingtalk_chat_id: Option<String>,   // openConversationId
#[serde(default)] pub dingtalk_chat_name: Option<String>, // 仅展示
```

随项目一起存在加密的 `payload` 列里（第 5 节）。`PackResult.notify` 带上发送结果。
老数据靠 `#[serde(default)]` 兼容，不需要迁移。

## 8. 界面

项目「配置」页的「钉钉通知」：群 ID 输入框 + 实时状态行（未安装 / 未登录 / 已登录 vX）+ 「发送测试」。

状态行属于「异步状态需要解释原因」，是唯一保留的常驻说明文字（第 10 节）；
群 ID 怎么查放在输入框的 `title` 里，不占版面。

## 9. 验证

自动化：

- 纯函数：参数拼装、信封解析、错误映射、消息文案。
- fake 二进制（unix）：用 shell 脚本冒充 `dws`，覆盖成功 / 失败信封 / 未登录 / 超时 kill / 文件参数透传。
- 打包接线：没配群时不起子进程、错误文案不变。

人工（需要真实登录与群）：

1. `dws auth login` 后，配置页状态显示「已登录 vX」。
2. 点「发送测试」，群里收到测试消息。
3. 点「打包 ZIP」，群里收到 zip 附件，能下载打开。
4. 断开网络再打包：包仍是成功，界面提示发送失败。

## 10. 风险

- **依赖用户环境**：没装或没登录 `dws` 就发不出去。状态行会给准确原因，但这是本方案固有代价。
- **文件大小**：钉钉 `media/upload` 对普通文件限 20MB，dws 二进制里也硬编码了
  `file size %d bytes exceeds 20MB limit`。因此 >20MB 的 zip（例如 100MB 的包）
  **发不出去**：客户端在 20MB 处提前拦截，改发文字通知并说明原因，不浪费一次必然失败的上传。
  要真正投递大包，只能换通道（企业网盘/共享盘链接，或分卷压缩到 20MB 以内）。
- **PATH 差异**：从 Finder / 开始菜单启动的进程 PATH 很干净，已按平台补候选路径与 node 目录；
  仍找不到时用户可设 `WS_DWS_PATH` 指到可执行文件。
- **同步等待**：带文件时最长等 6 分钟，期间界面停在「打包中」。zip 通常在几 MB，实测应在秒级。
- **群搜索结果的结构**：`dws schema` 不提供响应 schema，不同版本把列表放在 `result` /
  `data.list` 里都见过。解析器是递归扫描 + 按字段名匹配（`*conversationId` + `title/name`），
  已对两种结构做过单测；真实环境如果仍搜不到，退路是直接粘群 ID。
