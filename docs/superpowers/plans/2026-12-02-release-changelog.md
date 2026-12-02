# 实施计划：发布自动写更新日志

关联设计：`docs/superpowers/specs/2026-12-02-release-changelog-design.md`

## Task 1：日志模块

- [x] 新增 `scripts/changelog.mjs`
- [x] `buildChangelog(tag, { stable })`：beta 取上一个 tag，正式版只取上一个 `vX.Y.Z`
- [x] 过滤 `docs(release):` / `release: v` 提交
- [x] `upsertChangelog(version, content, date, filePath)` 幂等插入/替换
- [x] `hasChangelogEntry(version, filePath)`

## Task 2：beta 自动写入

- [x] `releaseBeta` 在构建前生成日志
- [x] 只提交 `CHANGELOG.md`，提交信息 `docs(release): 更新 v... 内测更新日志`
- [x] 推送 `origin beta`
- [x] 已存在条目 / 补平台不重复提交
- [x] `--no-publish` 不写、不提交、不推送

## Task 3：正式版汇总

- [x] `release.mjs --notes` / `pnpm release:notes`
- [x] 只在 `beta`、工作区干净时执行
- [x] 按上一个正式版 tag 汇总，提交并推送 beta
- [x] 正式版发布前检查日志条目，缺失直接失败
- [x] 清单 `notes` 与 GitHub 发行版正文改用正式版区间

## Task 4：仓库与文档

- [x] 新增 `CHANGELOG.md` 头
- [x] `package.json` 增加 `release:notes`
- [x] `AGENTS.md` 第 14 节增加规则，第 15 节增加检查项
- [x] `docs/release.md` 更新 beta / 正式版步骤
- [x] `README.md` 文档索引补 `CHANGELOG.md`
- [x] 设计 / 计划状态更新

## Task 5：验证

- [x] `node --check scripts/changelog.mjs`
- [x] `node --check scripts/release.mjs`
- [x] 打印 beta / 正式版区间对比
- [x] 临时文件重复 upsert 不产生重复段落
- [x] 模拟正式版缺日志时失败
- [x] `pnpm build`（本改动不碰前端，但按项目门槛跑一次）

## 未在本机执行

- [ ] 真实 beta 发布链路（需要 GITEE_TOKEN、签名私钥、Windows/macOS 构建机）
