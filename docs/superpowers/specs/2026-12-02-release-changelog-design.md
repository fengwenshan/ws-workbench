# 发布自动写更新日志

日期：2026-12-02
状态：已实现（真实 beta 发布链路未在本机执行；模块与正式版命令已在临时仓库验证）
关联：`docs/superpowers/plans/2026-12-02-release-changelog.md`

## 1. 问题

目前发布脚本只把 `buildChangelog(tag)` 写进更新清单的 `notes` 和 GitHub 发行版正文，仓库里没有一份可读、可追溯的更新日志；beta 发布和 `beta → main` 转正也都没有强制记录「这次到底改了什么」。

目标：

- beta 发布自动生成该 beta 的更新日志，提交到 `beta` 分支并推送；
- 正式版转正前，按**上一个正式版 tag 到当前 HEAD**汇总，生成正式版更新日志，提交到 `beta` 并推送，再合并到 `main`；
- `main` 的正式版发布如果缺少对应日志，直接失败，不能悄悄发出去；
- 更新清单 / GitHub 发行版正文与仓库里的日志使用同一套提交区间。

## 2. 日志文件

新增根目录 `CHANGELOG.md`，新版本在上：

```markdown
# 更新日志

> 由发布脚本自动维护。beta 按上一个 tag 生成，正式版按上一个正式版 tag 汇总。

## v1.0.28 — 2026-12-05

自 v1.0.27 以来的变更：

- feat(...): ...
- fix(...): ...

## v1.0.28-beta.1 — 2026-12-02

自 v1.0.27 以来的变更：

- ...
```

- 标题使用 `## v<version> — YYYY-MM-DD`（本地日期），脚本按这个标记替换/插入，重复执行不会产生重复段落；
- 正文沿用现有 `buildChangelog` 的 `自 <prev> 以来的变更：` + `* <subject> (<hash>)` 格式；
- 过滤发布脚本自己的提交（`docs(release): 更新 ... 更新日志`、`release: v... [skip ci]`），避免下一版日志全是发版噪音；
- 不手工编辑已生成的段落，要改就重新生成。

## 3. 版本区间

- **beta**：上一个 tag（beta 或正式版都算）到 HEAD；当前 beta 号还没打 tag，所以用 `HEAD` 作终点。
- **正式版**：上一个**正式版** tag（`^v\d+\.\d+\.\d+$`）到 HEAD。这样 `v1.0.28` 的日志会汇总 `v1.0.27` 之后所有 beta 提交，而不是只汇总最后一个 beta。
- 找不到上一个正式版 tag（首次发布）时退回 `HEAD`，并在正文写「首次发布」。

## 4. 命令与流程

### beta

`pnpm release:beta` 在解析出 `v<base>-beta.N` 之后、构建之前：

1. 生成 `CHANGELOG.md` 段落；
2. 只提交 `CHANGELOG.md`（`docs(release): 更新 v... 内测更新日志`）；
3. 推送到 `origin beta`；
4. 再构建、上传 Gitee。

`--no-publish` 只做本机构建，不写日志、不提交、不推送。

补另一个平台时用 `--version` checkout 同一个提交；此时日志段落已存在，脚本只校验、不重复提交。

### 正式版

在 beta 上、合并 `main` 之前执行：

```bash
pnpm release:notes
```

脚本：

1. 校验当前在 `beta`、工作区干净；
2. 读 `tauri.conf.json` 的正式版版本号；
3. 按上一个正式版 tag 到 HEAD 生成汇总；
4. 提交 `CHANGELOG.md` 并推送到 `origin beta`；
5. 之后再把 `beta` 合并进 `main` 并 push。

`release.mjs` 的正式版路径（`pnpm release` / CI）在构建前检查 `CHANGELOG.md` 是否有 `## v<version>`，没有就失败并提示先跑 `pnpm release:notes`。

## 5. 代码结构

- 新增 `scripts/changelog.mjs`：区间选择、提交过滤、`CHANGELOG.md` 插入/替换、条目检查；纯函数尽量可单测。
- `scripts/release.mjs` 删除本地 `buildChangelog`，改为引用该模块；beta 发布增加自动写/提交/推送，正式版增加缺失检查，新增 `--notes` 模式。
- `package.json` 增加 `release:notes`。
- `AGENTS.md` 第 14 节和 `docs/release.md` 写清规则；README 文档索引补 `CHANGELOG.md`。

## 6. 非目标

- 不自动改写历史日志；
- 不把日志正文翻译成英文；
- 不因为日志提交失败而继续发布：写/提交/推送失败都必须中止；
- 不在 CI 里反向推 `beta`，正式版日志必须由 `beta` 上的步骤产生，随合并进入 `main`。

## 7. 验收

- 在临时 Git 仓库或副本上分别生成 beta / 正式版条目，检查区间和过滤；
- 重复生成同一版本，文件内容不变、不产生第二个段落；
- beta 发布路径在干净 beta 上提交并推送日志后再构建；
- 正式版缺少日志时 `release.mjs` 明确失败；
- `node --check scripts/release.mjs`、`node --check scripts/changelog.mjs`、`pnpm build` 通过。
