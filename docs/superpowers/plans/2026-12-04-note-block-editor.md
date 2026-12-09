# 笔记块编辑器（飞书式）实施计划

日期：2026-12-04
设计：`docs/superpowers/specs/2026-12-04-note-block-editor-design.md`

## 1. 依赖与工具链

- [x] 修复 pnpm store（仓库内 `.pnpm-store` 里缺包导致 `ERR_PNPM_EIO`，用 `--prefer-offline` 补齐）
- [x] 安装 Tiptap 3.35.1：vue-3 / core / pm / starter-kit / markdown / table / task-list / task-item / text-style / highlight / text-align / placeholder / drag-handle-vue-3 / node-range / code-block-lowlight / image / suggestion + lowlight
- [x] `pnpm-lock.yaml` 仍是 9.0 格式（CI 用 pnpm 10）
- [x] `pnpm build` 通过（main 1.83MB / edcore 3.3MB，与 Vditor 时期同量级）

## 2. 数据层：双格式（HTML / Markdown）兼容

- [x] `src/utils/note-format.ts`：`isNoteHtml()`、`parseNoteHtml()`、`noteHtmlToText()`
- [x] `note-text.ts`：`parseNoteHeadings` / `countNoteWords` 支持 HTML
- [x] `note-assets.ts`：`parseNoteAssets` 支持 HTML（DOMParser + 解码 `&amp;`）
- [x] `note-assets.ts`：`renameNoteAssetInMarkdown` / `removeNoteAssetFromMarkdown` 支持 HTML（DOM 改写后序列化）
- [x] `NoteSidebar` 空状态文案从「# 标题」改为「标题块」

## 3. 编辑器内核

- [x] `src/editor/note/extensions.ts`：StarterKit + TableKit + TaskList + Highlight + TextStyle/Color + TextAlign + Image + Placeholder + CodeBlockLowlight + Markdown
- [x] `src/editor/note/slash-items.ts` / `slash-state.ts` / `slash-extension.ts`：命令注册表 + Suggestion 插件（越界 range 已兜底）
- [x] `src/components/NoteEditor.vue` 重写：
  - [x] Tiptap 实例与旧格式载入（Markdown → 文档）
  - [x] `getHTML()` 落盘 + 500ms 防抖 + 卸载补交（只在真的改过时补交）
  - [x] `setMarkdown` / `scrollToHeading` / `focus` / `insertMarkdown` 对外方法
  - [x] 图片：选图 / 粘贴 / 拖入走加密上传（`src/utils/note-upload.ts`）
- [x] `src/components/note/FormatBubble.vue`：选区悬浮格式栏（原常驻顶栏已按用户要求移除）
- [x] `src/components/note/NoteOutline.vue`：左侧大纲列（布局占位、展开 232px；列头只留 `«`，与收起态 ☰ 同坐标；点条目跳转；`«` / Esc 收起）
- [x] `NoteSidebar` 去掉 Tabs 与大纲页，只留附件；头部换成「附件 + 计数」+ 收起按钮
- [x] 正文左右留白（`0 24px 0 56px`）做在 `.note-prose` 上，左侧留白也算编辑器命中区（拖动落点横线不再「往外拖就没有」）
- [x] `scrollToHeading` 先 `focus({ scrollIntoView: false })` 再 `scrollTo`，修掉「点大纲不跳转」
- [x] `src/components/note/SlashMenu.vue`：`/` 菜单
- [x] 块手柄（`DragHandle` + `compute-position-config=strategy:fixed` + CSS `position: fixed !important`，右侧铺满块高的悬停桥）
  - [x] 空块只显示方框 `+`；有内容的块显示「类型图标 + `⠿`」，图标随块类型切换
  - [x] `+` 打开插入菜单（「基础」9 个图标格 + 「常用」图片 / 表格），不再插入空块后唤起 `/`
  - [x] 类型图标打开块操作菜单（类型网格 + 缩进和对齐 / 颜色二级菜单 + 剪切 / 复制 / 删除）
  - [x] 打开块菜单时铺满整块选区、隐藏选区格式栏；收起时收拢选区
  - [x] 拖拽：`setDragImage` 白底圆角卡片 + `dropcursor` 2px 品牌蓝落点线
- [x] `src/editor/note/icons.ts` / `block-menu.ts` / `indent.ts`：图标库、菜单数据、块级缩进
- [x] `StarterKit` 的 `dropcursor` 配成 `var(--primary)` + 2px
- [x] `src/components/note/TableOverlay.vue`：行列手柄 + 悬浮菜单 + 快速加行列

## 4. 清理

- [x] 移除 Vditor 代码、`vditor` 依赖、`vite.config.ts` 的 `vditorOfflineAssets` 插件
- [x] 删除 `src/utils/note-clipboard.ts`（Vditor IR 的复制补丁）
- [x] 样式：标题 / 列表 / 引用 / 代码（含 lowlight 配色）/ 表格 / 任务列表 / 选区；正文区无边框、滚动条贴右

## 5. 验证

- [x] `pnpm build` 绿、`vue-tsc --noEmit` 绿
- [x] 浏览器（`pnpm dev` + Playwright）逐项验证：
  - 老 Markdown 笔记：标题 / 表格 / 图片 / 任务列表 / 引用 / 代码块全部正确解析，大纲与附件数正确，编辑后落盘为 HTML
  - `/` 菜单：分组、过滤、Enter 插入表格正常
  - 表格：悬停出行列手柄，菜单「右侧插入列」后 3 列变 4 列
  - 块手柄：空块只有 `+`、有内容显示类型图标 + `⠿`；`+` 菜单插入 H3 / 表格 / 分割线正常，`T` 菜单类型互转、颜色、缩进、删除正常
  - 块菜单：打开时格式气泡隐藏，Esc / 点外面关闭后选区收拢；拖拽 dragstart 生成 560×46 白底卡片、dragend 清理
  - 仅拖拽排序的真实换序仍需真人鼠标（Playwright 合成事件不触发 HTML5 drag 流程）
  - 工具栏：选区加粗、高亮正确作用到标题
  - 侧栏：附件重命名改正文 alt、删除后正文引用同步移除
  - 大纲交互：条目无背景（`backgroundColor: rgba(0,0,0,0)`）、无左右 padding（一级 `textLeft: 0`、二级 10、三级 20）、当前项 `rgb(37,99,235)`；视口 1000×420 滚 0/25%/50%/75%/100% 时高亮依次为 1232342 → 第三节 → 分节一 → 分节三；hover 蓝字且不铺底；`offsetWidth - clientWidth = 11`（6px 滚动条 + gutter 常驻占位），thumb 默认透明
  - 首屏空段落：`?lead=1`（Markdown 以两个换行开头）载入后第一个块是 `H1`，不再是一行空 `<p>`
  - 手柄：`drag-handle` 右沿 284、正文左沿 288（留 4px 缝，不压首字）；`type` 183–205 与 `grip` 185–203 中心同为 194，垂直居中
  - 大纲列：收起时整列不渲染、`.note-main` x=0，左上角透明按钮 24×26@(-1,6)、`background: rgba(0,0,0,0)`、图标左沿与页签「笔记」同为 x=0（实测 svg rect −1）；展开 232px、列 `background` 透明、`note-main` x: 0 → 232；18 条时列内滚动；点「GOG」scrollTop 0 → 780；`«` / Esc 收起；列头无标题/计数，`«` 与收起态 ☰ 同尺寸同坐标
  - 块菜单：视口 220px 高时菜单夹到 204px、`.bm-body` 内部滚动（scrollTop 0 → 78），滚轮滚菜单时菜单不消失、外层正文不动；二级菜单用 fixed 定位不裁切
  - 块菜单滚轮（1200×760，菜单装得下）：在菜单上 / 在颜色二级菜单上滚 4 次，菜单仍在、`editor.scrollTop` 保持 0；换成在正文上滚，菜单立刻收起（`scroll` 监听只认 `.note-editor__scroll`）
  - `/` 菜单滚轮（1000×720）：`/` 菜单 340 高、内容 532，滚 3 次 `slash-menu.scrollTop` 0 → 194、`editor.scrollTop` 不动、菜单仍在；过滤成 1 项（不可滚）时滚轮被吃掉，`editor` 与菜单都不动。键盘连按 ↓：`scroll.active` 项始终落在菜单可视区内（`inside: true`），不再跑到视野外
  - 表格：点进空单元格不再出现「输入正文…」占位；顶层空段落仍显示
  - 拖拽：手柄 dragstart 后把落点放到正文左侧留白（x=60，正文 44 起）与手柄原位（x=70），`prosemirror-dropcursor-block` 均正常出现（宽 1056、左边界贴正文文字）
- [ ] **实机（`pnpm exec tauri dev`）手工复验**：图片加密上传 / 预览、拖拽排序（Playwright 的合成拖拽不触发 HTML5 drag，需真人鼠标确认）、Windows 下 `wst-img.localhost` 图片
- [ ] `docs/features.md`「笔记与附件」已重写，待随实机验证结果补一句现状说明

## 6. 提交

- [ ] `feat(note): 笔记编辑器改为飞书式块编辑器`
- [ ] `refactor(note): 笔记正文支持 HTML 存储并兼容老 Markdown`
