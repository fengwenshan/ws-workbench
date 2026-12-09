# 更新重启后的「本次更新」页

日期：2026-12-02
状态：已实现（真实开发版已验页面、rail/树状态、关闭、边界；安装包到重启链路待发布版实机）
关联：`docs/superpowers/plans/2026-12-02-post-update-whats-new.md`

## 1. 问题

应用内更新安装完成并重启后，工作台会回到上一次的项目选中态：左边 rail 有高亮、项目树展开，右边是项目详情。用户看不到这次更新装了什么，也没有一个「更新完成」的落点。

期望行为（对齐 VS Code 更新后的 What's New）：

- 重启后自动进入「本次更新」页；
- 左侧 rail 不选中任何工具，项目树/模块栏收起，左侧只剩图标栏；
- 右侧工作区展示本次安装版本的更新说明；
- 看完点「开始使用」回到项目页，之后正常启动不再重复出现。

## 2. 数据从哪来

`updateInfo.notes` 已经来自更新清单的 `notes` 字段（`update_check` 的 `Update.body`），在当前会话里可直接拿到本次要安装版本的说明。发布脚本生成清单时用 `buildChangelog` 把上一个 tag 到 HEAD 的提交列表写进 `notes`，不再只写一行版本号。重启后 `useUpdater` 的内存状态会丢，所以要在安装前把它落盘。

使用 `safeStorage`（加密后的 localStorage）写一个一次性标记：

键：`ws-workbench:update:whats-new`

值：JSON

```json
{ "version": "1.0.28", "notes": "自 v1.0.27 以来的变更：...", "date": "2026-12-02T..." }
```

写入时机：`installUpdate()` 里 `vpn_prepare_update` 成功之后、`update_install_resumed` 之前。

- 安装在 `update_install_resumed` 之前失败：标记留着，但下次启动版本号仍是旧版本，读取时校验失败会丢弃；
- 安装在命令返回后立即重启：标记已经落盘，不依赖重启前 Vue 再跑一轮；
- 安装成功但用户没有重启就退出：下次启动版本号已是新版本，正常展示；
- 没有 notes 的清单：仍记录版本，页面显示「本次更新已完成」。

读取时机：App 启动后读一次，校验 `entry.version === getAppVersion()`：

- 一致：进入「本次更新」页，并把标记清掉（只展示一次）；
- 不一致：清掉标记，正常启动；
- 解密/解析失败：当作没有标记，不让更新页阻塞启动。

## 3. 界面与布局

新增一个 `AppView`：`whats-new`。

- `useWorkbenchLayout` 的 `AppView` 增加 `'whats-new'`；
- `railSolo` 增加 `view === 'whats-new'`，让左侧图标栏自己是一张完整圆角卡片；
- 项目树 `v-show="view === 'home' && !treeCollapsed"` 不动，因此 `whats-new` 下自然不显示；
- 所有 rail 按钮的 `active` 只在各自 `view` 下成立，`whats-new` 下没有选中项；
- 工作区加一个 `v-show="view === 'whats-new'"` 的 `WhatsNewPanel`。

`WhatsNewPanel`：

- 标题：`本次更新`；
- 版本行：`v1.0.28 · 2026-12-02`（等宽字体，日期取清单 `pub_date` 的日期部分）；
- 正文：`notes` 原文，保留换行；空说明显示「本次更新已完成」；
- 底部一个主按钮「开始使用」，点击后 `openHome()` 回项目页；
- 不改项目树 selection：更新页只是不展示左栏，用户回到项目页时仍保留上次选中项。

不新增 markdown 依赖：当前清单 notes 是纯文本/提交列表，用 `white-space: pre-wrap` 展示即可；将来若要渲染 markdown 再单独设计。

## 4. 生命周期

```
安装成功前 -> safeSet 标记
重启 -> App 启动 -> takeWhatsNew() 读取 + 校验版本 + 清除
  -> 有标记：view = 'whats-new'
  -> 无标记：view = 'home'（原逻辑）
用户点「开始使用」-> view = 'home' -> 标记已清除，不再出现
```

开发构建不安装更新，不会写标记；即使手工写入，版本校验也能拦住。

## 5. 非目标

- 不自动打开浏览器/外链看发布页；
- 不做 markdown 渲染；
- 不因为手动安装包升级而触发（没有应用内安装标记时无法可靠判断「本次更新」的内容来源）；
- 不改更新下载、安装协议，不改 Rust 侧命令。

## 6. 验收

- 写入匹配当前版本的标记后重启：进入「本次更新」页，rail 无选中、项目树收起、右侧显示 notes；
- 点「开始使用」：回项目页，树恢复原折叠状态；
- 再次重启：不再出现「本次更新」页；
- 标记版本与当前版本不一致：不出现，且标记被清掉；
- 空 notes：显示「本次更新已完成」；
- `pnpm build` 通过；
- 亮色/暗色都看一遍。
