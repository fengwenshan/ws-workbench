# 实施计划：更新重启后的「本次更新」页

关联设计：`docs/superpowers/specs/2026-12-02-post-update-whats-new-design.md`

## Task 1：一次性标记

- [x] 新增 `src/composables/useWhatsNew.ts`
- [x] `markWhatsNew(entry)` 经 `safeSet` 写 JSON
- [x] `takeWhatsNew()` 读取、校验 `version === getAppVersion()`、清除标记
- [x] 解析/解密失败时返回 null，不阻塞启动
- [x] `safeStorage` 增加 `safeTake`（读取前删除，避免明文升级回写）

## Task 2：安装前写入

- [x] `useUpdater.installUpdate` 在 `update_install_resumed` 之前 `await markWhatsNew`
- [x] 写入失败不影响安装（内部 catch）
- [x] 版本 / notes / date 取 `target.version` 与 `info.value`

## Task 3：布局与页面

- [x] `AppView` 增加 `'whats-new'`
- [x] `railSolo` 覆盖 `whats-new`
- [x] 新增 `WhatsNewPanel.vue`：标题、版本行、notes、开始使用
- [x] App.vue 启动时 `takeWhatsNew()`，有值则 `view = 'whats-new'`
- [x] 关闭时回项目页，保持 `treeCollapsed` 原状态
- [x] 项目树 / rail 选中态在 `whats-new` 下不出现

## Task 4：文档

- [x] `docs/release.md` 补「更新重启后展示本次更新」
- [x] `docs/features.md` 补更新页
- [x] 清单 notes 改为发布脚本生成的 changelog
- [x] 设计 / 计划状态更新

## Task 5：验证

- [x] `pnpm build`
- [x] headless Chrome 验证：匹配版本读取一次、第二次为空、标记被删除
- [x] headless Chrome 验证：版本不匹配时不展示且标记被删除
- [x] 真实开发版写入标记并刷新：自动进入「本次更新」页，rail 无 active、项目树 display:none
- [x] 真实开发版用 `vault_encrypt` 写入密文标记：能解密、展示并消费
- [x] 点「开始使用」：回项目页，项目树按原状态显示
- [x] 再次刷新：不重复出现，`localStorage` 标记为 null
- [x] 真实开发版验证版本不匹配：不进入页面，标记被清除
- [x] 真实开发版验证空 notes：显示「本次更新已完成。」
- [x] 页面亮色 / 暗色实机各看一次
- [ ] 应用内真实安装包 → 重启 → 自动进入「本次更新」页
  - 沙箱内不能完成更新包下载/安装（写缓存目录被拒、开发版低完整性退出）；
    安装前写标记、启动读取两条链路已分别验证，需发布版实机复验安装到重启这一段
