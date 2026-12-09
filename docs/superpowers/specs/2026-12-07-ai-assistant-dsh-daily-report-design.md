# AI 助手模块（DSH 会话日报 / 提纯）设计

- 日期：2026-12-07
- 状态：已与用户对齐，待实施
- 分支：基于 `beta`

## 1. 背景与目标

用户希望把每天在 DeepSeek Harness（DSH）里问的问题、做的任务汇总成日报：
什么工程解决了什么问题、做了什么功能、花费多长时间。DSH 本地已有完整数据
（`~/.dsh/sessions/` 的会话日志），不需要在 DSH 侧新写插件，由 ws-workbench
新增「AI 助手」模块完成提取 + 调大模型提纯。

核心链路：

```
~/.dsh/sessions/<工作区>/<会话id>/session.v4.jsonl.zstd
        │ Rust 流式 zstd 解压
        │ 过滤：事件 time ∈ [起, 止]
        │ 逐会话聚合：cwd→项目、session/title、user/message、tool/call+result
        ▼
中间 JSON（会话 → 轮次 → 事件摘要，含每轮耗时）
        │ 前端把 JSON 塞进 prompt 模板 → POST baseURL/chat/completions
        ▼
模型提纯输出（markdown）→ 渲染进对话区，可复制
```

## 2. 定位与命名

- 左侧 rail 新增工具组「AI 助手」（位于「系统」之后；名字占位，可改）。
- 面板 = 左侧会话列表 + 右侧 AI 对话区，布局与 VPN 组、笔记双栏同构。
- 两种用途：
  1. **日报提纯**：选时间段 → 提取 DSH 会话数据 → 拼 prompt 发大模型 → 日报。
  2. **OA 自由对话**：围绕 OA 项目开发的普通 AI 对话，日报是对话里的快捷动作。

## 3. 数据源与提取规则

### 3.1 事件映射表

| 日志事件 | 用途 |
| --- | --- |
| `session` | `cwd` → 项目名（路径末段） |
| `session/title` | 会话标题（缺失时 fallback：首条用户消息前 40 字） |
| `user/message` | 用户问了什么 |
| `tool/call` + `tool/result` | 做了什么：工具名 + 参数摘要 + 结果状态；只保留 `bash` / `edit` / `write` / `read` 类，bash 命令取首行截断 |
| `turn/start` / `turn/end` | 每轮时间戳 → 耗时 |
| 其他事件 | 忽略 |

### 3.2 耗时与任务分段

- 每轮耗时 = `turn/start` 与 `turn/end` 的 `time` 差（毫秒）。
- 会话总耗时 = 各轮耗时之和。
- 同会话内相邻轮次间隔 > 30 分钟 → 切分为新任务段；AI 汇总时按段归组任务。

### 3.3 时间窗与数据量保护

- 查询条件为任意「起止年月日时分」，默认今天 08:00 → 当前时间；常用快捷：今天 / 昨天 / 近 7 天。
- 不建缓存、不重置：每次查询现场扫描过滤（事件均带 `time` 毫秒时间戳）。
- 单会话默认截取前 20 条用户消息 + 前 40 条工具摘要（常量可调），防止撑爆 prompt。
- 解析失败的会话文件跳过并计数，报告中注明「N 个会话文件解析失败已跳过」。
- `session.lock` 等非日志文件直接忽略。
- 只读 `dsh_home()/sessions` 固定子树，不接受用户自定路径。

## 4. 配置同步（方案 A：实时读取 DSH + 手动兜底）

| 配置项 | 来源 | 读取方式 |
| --- | --- | --- |
| baseURL / 模型列表 / apiKeyEnv 引用名 | `~/.dsh/settings.yaml.imported` 的 `llm-pi-ai.providers.*` | Rust `serde_yaml` 解析 |
| API Key | `~/.dsh/.credentials.yaml` | 按 `apiKeyEnv`（如 `RISEN_API_KEY`）→ `refs.<apiKeyEnv>` 直取值（已实测确认；`records.*.payload.secret` 是平台凭据，与 API Key 无关） |
| 用户手动覆盖 | ws-workbench 加密配置 | 手动值优先级最高 |

- 同步来的密钥只在内存中使用，不写入 ws-workbench 的 config.json（不落第二份）。
- DSH 配置读取/解析失败 → 设置弹层提示「未能从 DeepSeek Harness 同步配置，请手动填写」，手动配置仍可用。
- 默认模型取 `agent-default-model`（provider `risen` / `deepseek-flash`）；模型下拉列 provider.models。
- 进程级信任边界：读 DSH 凭据文件与 DSH 自身明文存储风险等同，不放大。

## 5. Prompt 管理（三态）

| 态 | 存哪 | 说明 |
| --- | --- | --- |
| 出厂默认 | 前端常量文件 | 只读 |
| 用户自定义 | config.json 加密信封（复用 `config.rs` 边界） | 保存后下次默认生效 |
| 重置 | — | 删自定义值，回到默认 |

## 6. UI 结构

```
rail「AI 助手」按钮
├─ 左列表（NoteSidebar 模式）
│    ├─ 「新建分析」按钮
│    ├─ 历史分析会话卡片（标题 + 最后活动时间）
│    └─ 底部「设置」小按钮
└─ 右侧对话面板
     ├─ 顶部工具条：时间段选择（默认今天 08:00 → 现在）+「生成日报」主按钮
     ├─ 对话区：用户消息右对齐气泡，AI 回复通栏 markdown 渲染，可复制
     └─ 空态：引导文案；密钥未配置时可见提示
```

- 设置弹层：密钥状态（掩码显示）、模型下拉、手动覆盖表单（baseURL / key / model）。
- 遵守 docs/ui.md：令牌色值、圆角 4/6/12、px 偶数、时间/路径/模型名等宽、
  亮暗主题双检、每页一个主按钮、无新增常驻小字、失败可见提示。

## 7. 数据与存储

| 数据 | 存哪 | 格式 |
| --- | --- | --- |
| 用户自定义 prompt | config.json 加密信封 | 覆盖默认全文 |
| 出厂默认 prompt | 前端常量 | 只读 |
| 分析会话列表 + 消息 | ws-workbench.db 新表，内容进 `payload` 加密列 | 沿用现有 `storage/` 仓库模式 |
| DSH 同步的密钥 | 不落盘 | 内存即用即弃 |

## 8. 后续扩展（本期不做，预留）

- **任务说明同步 OA 接口**：日报生成的「项目 / 任务 / 耗时」结构化结果，后续要
  同步到 OA 接口。本期数据结构预留 `project / task / durationMinutes / date` 字段；
  届时复用现有 OA 模块（`src/api/oa.ts` + `commands/oa.rs`）的账号与网络设施。
- 定时自动生成（如每天 8:00 自动出前一天日报）。
- 流式打字机渲染、多 provider 管理。

## 9. 错误处理

| 场景 | 行为 |
| --- | --- |
| DSH 目录不存在 / 无会话 | 界面可见提示 + `ai-report.log` 记录 |
| zstd / JSONL 解析失败 | 跳过该文件并计数，报告注明 |
| API 调用失败（超时 / 401 / 限流） | 提示带原因；401 指引检查密钥 |
| 密钥未配置 | 生成按钮禁用 + 可见指引 |

## 10. 测试与验收

- 单测（`#[cfg(test)]` 纯逻辑）：时间窗过滤、turn 耗时计算、30 分钟分段、
  事件摘要截断、settings/credentials 解析（fixture 文本）、手动覆盖优先级。
- CI 双绿：`pnpm build` + `cd src-tauri && cargo test --lib`。
- 真机链路（重启 dev 版手工验证）：选时间段 → 生成日报 → 报告渲染与复制 →
  编辑 prompt 保存 → 重置 prompt → 密钥未配置提示。

## 11. 明确不做（YAGNI）

- 不写 DSH 插件、不动 DSH 本体。
- 不做定时自动生成（扩展节预留）。
- 不做流式渲染、多 provider 管理。
- 不做会话日志的二次缓存。
