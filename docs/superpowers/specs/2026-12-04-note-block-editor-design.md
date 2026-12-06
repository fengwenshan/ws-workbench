# 笔记块编辑器（飞书式）设计

日期：2026-12-04
状态：已实现（块交互与老数据兼容已在浏览器验证；图片上传与拖拽排序待实机复验）
关联：`docs/superpowers/plans/2026-12-04-note-block-editor.md`

## 1. 背景与问题

现有笔记基于 Vditor 的即时渲染（IR）模式，本质上仍是「Markdown 源码 + 渲染层叠加」：

- 没有「块」的概念，用户看到的是连续文档流，无法像飞书那样整块拖拽排序、整块转换类型。
- 工具栏固定在编辑器顶部，表格只有右侧一条小工具条（加行/加列/删行/删列），插入表格后不知道下一格在哪、不能选列、不能调列宽。
- 插入新内容只能靠记 Markdown 语法，没有 `/` 快捷菜单；标题、列表、待办、代码块等都没有入口提示。
- 为了让 IR 的隐藏标记不跑到剪贴板里，编辑器里堆了一批 DOM 补丁（代码块点击定位、下划线转义清理、复制拦截），维护成本高且容易出边界 bug。

目标是把编辑体验换成飞书文档那种「块编辑器」：每段是一个块，左侧有拖拽手柄和插入按钮，输入 `/` 弹命令菜单，选中文字浮出格式栏，表格有行列手柄与悬浮菜单。数据层不动：笔记仍以字符串形式存在 group/project 的加密 payload 里，附件、大纲、字数统计继续工作。

## 2. 目标 / 非目标

目标：

- 块级交互：鼠标悬停在任意块上，左侧出现 `+`（在下方插入）和 `⠿`（拖拽排序 / 点击打开块类型菜单）。
- `/` 命令菜单：在空段落输入 `/` 弹出，按分组（基础 / 常用 / 表格）列出文本、一~四级标题、有序/无序/任务列表、代码块、引用、分割线、表格、图片、链接，支持中文、拼音首字母与英文关键词过滤，↑↓ + Enter 选择，Esc 关闭。
- 表格块：悬停单元格时出现列手柄（表格上方）与行手柄（表格左侧），点手柄弹出「左侧插入列 / 右侧插入列 / 删除列 / 左中右对齐」「上方插入行 / 下方插入行 / 删除行 / 切换表头」；表格右下角常驻 `+` 快速加行加列；支持拖动列边界改列宽。
- 常驻格式栏：撤销/重做、块类型下拉、加粗/斜体/下划线/删除线/行内代码/链接、文字颜色、背景高亮、对齐、列表、插入（图片/表格/分割线）、代码块语言；处于表格中时额外出现表格操作组。
- 图片：工具栏选图、粘贴、拖入三条路径都走原有加密上传链路（`encryptUploadBytes` + `noteImageUrl`），正文只保存 `wst-img://`（或 Windows 的 `http://wst-img.localhost`）地址。
- 数据兼容：老笔记（Markdown）打开时自动转成编辑器文档；第一次编辑后按新格式保存。左侧大纲列 + 右下附件浮层、字数、500ms 防抖保存、切换实体补交未落盘内容的既有行为全部保留。

非目标：

- 不做多人协同、评论、@提醒、子页面、多维表格（截图里「项目管理 / 内嵌网页」这些飞书专有块不在本次范围）。
- 不做 Markdown 源码模式（IR 的源码切换随 Vditor 一起去掉）；不再保留 `note-clipboard.ts` 的复制补丁。
- 不改 Rust 侧命令与加密存储格式；不改 group/project 的数据表结构。

## 3. 方案

### 3.1 编辑器内核

采用 Tiptap 3（ProseMirror）作为块编辑器内核：

- 文档模型天然是 block + inline，块级拖拽、表格、选区、撤销栈都由内核处理，不需要自己维护 contenteditable 的边界情况。
- 表格能力（`@tiptap/extension-table`）覆盖插入/删除行列、合并单元格、列宽拖拽、表头，行列表头 UI 只需在 DOM 上叠一层浮层。
- `@tiptap/extension-drag-handle-vue-3` 提供「跟随悬停块的拖拽手柄」，官方实现，免去自己算块边界与拖拽落点。
- `@tiptap/suggestion` 提供 `/` 菜单的触发与键盘导航，菜单 UI 自己用 Vue 渲染（分组、搜索、图标）。

依赖（版本锁 3.35.1）：`@tiptap/vue-3`、`@tiptap/pm`、`@tiptap/starter-kit`、`@tiptap/markdown`、
`@tiptap/extension-table`、`@tiptap/extension-task-list`、`@tiptap/extension-task-item`、
`@tiptap/extension-text-style`、`@tiptap/extension-highlight`、`@tiptap/extension-text-align`、
`@tiptap/extension-placeholder`、`@tiptap/extension-drag-handle-vue-3`、`@tiptap/extension-node-range`、
`@tiptap/extension-code-block-lowlight`、`@tiptap/extension-image`、`@tiptap/suggestion`、`lowlight`。

### 3.2 存储格式：HTML 为主，Markdown 只做入口

现有 `note-text.ts` / `note-assets.ts` 都是按 Markdown 写死的解析器。块编辑器里颜色、高亮、对齐、下划线这些格式 Markdown 表达不了，如果继续以 Markdown 落盘，用户每次重开笔记都会丢格式。

因此：

- 编辑器 `getHTML()` 的结果作为新的正文格式落盘（仍是加密 payload 里的一个字符串，存储层零改动）。
- 老的 Markdown 正文在打开时用 `@tiptap/markdown` 解析成文档（`contentType: 'markdown'`），用户第一次编辑后自然转成 HTML 保存；不编辑就一直按 Markdown 原样留着。
- 判断格式用 `isNoteHtml()`：正文以 `<p` / `<h1..6` / `<ul` / `<ol` / `<table` / `<blockquote` / `<pre` / `<hr` / `<div` 开头且包含成对标签，视为 HTML；否则按 Markdown 处理。
- 附件/大纲/字数三个展示能力同时支持两种格式：HTML 走 `DOMParser`（标题取 `h1-h6` 顺序、图片取 `img[src]` 并解码 `&amp;`），Markdown 走原有实现。

### 3.3 组件拆分

```
src/components/NoteEditor.vue          编辑器容器：Tiptap 实例、保存节流、图片上传、对外方法
src/components/note/FormatBubble.vue   选区悬浮格式栏（选中文字时浮在选区上方）
src/components/note/SlashMenu.vue      `/` 命令菜单（Teleport 到 body，按 caret 定位）
src/components/note/BlockMenu.vue      块手柄的两个菜单：`+` 插入 / `T` 块操作（含二级菜单）
src/components/note/NoteOutline.vue    左侧大纲列（布局占位、无底色；收起时不占位）
src/components/note/TableOverlay.vue   表格行列手柄 + 悬浮菜单（跟随表格 DOM 定位）
src/editor/note/extensions.ts          扩展集合与统一配置
src/editor/note/slash-items.ts         命令项注册表（名称、别名、图标、执行动作）
src/editor/note/block-menu.ts          两个块菜单的分组、动作 id、色板
src/editor/note/icons.ts               菜单图标（slash 与块菜单共用）
src/editor/note/indent.ts              段落 / 标题的块级缩进（data-indent + margin-left）
src/utils/note-format.ts               格式判定 + HTML 版大纲/附件解析
```

`NoteWorkspace` / `NoteSidebar` 的 props、事件名保持不变（`note` / `update` / `change` / `setMarkdown` / `scrollToHeading`），只把解析函数换成「双格式」版本。

### 3.4 交互细节

- **块手柄**：`DragHandle` 跟随鼠标所在块，形态按块内容分两种——
  - 空文本块只显示方框 `+`，点开**插入菜单**：上半是「基础」9 个图标格（H1/H2/H3、有序、无序、任务、代码块、引用、分割线），下半「常用」是图片与表格；选中后在当前块 `pos + nodeSize` 处新建该类型块（类型类命令先插空段落再转换）。
  - 有内容的块显示「类型图标 + `⠿`」。类型图标随块类型切换（正文 `T`、标题 `H1-H3`、列表、任务、代码块、引用、表格、图片、分割线），点击打开**块操作菜单**：类型网格（当前类型 `isActive` 高亮，再点一次回到正文）+「缩进和对齐」「颜色」二级菜单 + 剪切 / 复制 / 删除。
  - 打开块操作菜单时把选区铺满整块（`setTextSelection({from: pos+1, to: pos+size-1})`，原子块用 `setNodeSelection`），让类型切换 / 对齐 / 颜色 / 缩进有明确目标，并临时隐藏选区格式栏（`suppressed`）；收起时把选区收拢回块首，避免气泡立刻弹出来。
  - 拖动时用 `dataTransfer.setDragImage()` 把当前块 DOM 克隆成白底圆角卡片（类名 `block-drag-ghost`，画在视口外），落点由 `dropcursor` 画 2px 品牌蓝横线。正文的左右留白（`padding: 0 24px 0 56px`）做在 `contenteditable` 自己身上而不是外层 `.note-editor__doc` 上：`posAtCoords` 先按 `view.dom` 的矩形做命中判断，留白在外层时鼠标一离开文字就返回 `null`，落点横线消失（用户反馈「往外拖没有横线，往里才有」）。手柄在拖拽中由扩展自己设 `pointer-events: none`，鼠标停在被拖手柄原位也能收到 `dragover`。
- **`/` 菜单**：只在光标所在段落为空（或行首）时触发；选中命令后删除 `/关键词` 再执行对应命令；菜单滚动分组标题吸顶。
- **表格**：列手柄是表格上方 4px 蓝条，行手柄是左侧 4px 蓝条；悬停单元格即高亮对应行列（CSS `:hover` + overlay 定位）；菜单项直接调用 `addRowBefore/addRowAfter/deleteRow/addColumnBefore/addColumnAfter/deleteColumn/toggleHeaderRow`。
- **大纲列**：不是浮层，是布局里的一列（`NoteWorkspace` 的 `flex` 子项）。展开 232px、**不画底色和边框**（与正文同 `--bg-primary`），正文被往右推；收起时整列 `v-if` 不渲染、不占位，`.note-main` 左上角浮一个 24×26 的透明按钮（`position: absolute; top:6; left:-1`，hover 才显 `--bg-hover`），展开后**同一个坐标换成列头的 `«`**（同尺寸、同 `left`、图标 `justify-content: flex-start`，与 ☰ 完全重合；列头不画「大纲」标题、不画计数徽标）。两者图标左沿都落在 `.detail-panel` 20px 内边距形成的竖线上，与页签「笔记」左边缘齐平 —— 居中排会把这条线推右 4px，所以改成靠左排。点 `«` 或 Esc 收起；点条目滚到标题并把光标放回标题行（`focus(null, { scrollIntoView: false })` 后再 `scrollTo`，否则 focus 自己的滚动会把平滑滚动拽回去），列保持展开。
- **条目样式**：不是按钮块 —— 无底色、无左右内边距、无圆角，一级顶到最左、每深一级缩 10px；当前读到的标题与 hover 都只把文字变 `--primary`，不铺背景。列表滚动条 6px 常驻占位、thumb 默认透明，鼠标进入列表（`is-hover` 类）时才变 `--border-strong`（`::-webkit-scrollbar-thumb` 上叠伪类不重绘，用类切换更稳）。
- **当前标题**：`NoteEditor` 每次 `scroll` 遍历 `view.dom` 里的 `h1~h4`，取最后一个 `top <= 滚动容器顶 + 24` 的下标，emit `activeHeading` 给 `NoteWorkspace` → `NoteOutline`；首帧没布局（`rect.height === 0`）时跳过，避免把最后一个标题误判成当前。大纲侧收到变化后手算 `scrollTop` 把该条目滚进可视区（不用 `scrollIntoView`，会连带滚外层）。
- **开头空段落**：载入前用 `stripLeadingEmptyBlocks()` 削掉文档最前面的空段落（HTML 去掉连续的空 `<p>`，Markdown 只削开头空行）。老 Markdown 以空行开头时 Tiptap 会解析出一个空段，打开就是最上面多一行空白。
- **附件浮层**：仍在右下角，悬停展开、可钉住（钉住后只有 `收起` / Esc / 点面板外才关，弹层不算面板外），只保留附件一页，头部是「附件 + 计数」与收起按钮。
- **选区格式栏**：不设常驻顶栏（面板窄，常驻栏会一直占高度）。选中文字后按 `view.coordsAtPos()` 算选区矩形，浮在选区上方，顶上放不下翻到下方，横向夹在正文栏内。所有按钮用 `editor.isActive()` 反映状态；块类型下拉显示当前块名（正文 / 标题 1…）；代码块内显示语言下拉（lowlight 常用语言）。
- **块手柄的显隐**：`DragHandle` 只在鼠标离开编辑器 DOM 时隐藏，而手柄浮在正文左侧留白里 —— 鼠标从文字移向手柄会先经过这段留白导致手柄消失。处理：手柄右边缘贴住正文左边缘（`margin-left: 1px`），并在手柄盒子里放一条铺满块高的透明竖条当悬停桥；`position` 必须用 CSS `!important` 钉成 `fixed`（组件重渲染会把 inline style 改回 `absolute`，而 left/top 是视口坐标）。
- **块菜单定位**：锚在触发按钮上（`left` = 按钮左边缘、`top` = 按钮下边缘 + 6），下方放不下翻到按钮上方，横向夹在视口内；右侧不够放二级菜单时二级菜单翻到左侧。点菜单外、Esc、滚动正文即收起，点手柄按钮本身不算「外面」（同一按钮再点一次用于收起）。菜单比视口高时**在菜单内部滚**（`.bm-body`，`max-height: calc(100vh - 16px)` + `overscroll-behavior: contain`）。滚轮还有一层兜底：内容装得下（`.bm-body` 没得滚）或在二级菜单上滚时，滚轮会顺着滚动链漏到背后正文，正文一滚又触发 `scroll` 监听把菜单关掉 —— 这种情况直接 `preventDefault` 吃掉滚轮；`scroll` 监听也收紧成「只有 `.note-editor__scroll` 自己滚动才收起」，菜单内部 / 页面别处的滚动一律不算。二级菜单不能待在滚动容器里（会被 `overflow` 裁掉），所以单独用 `fixed` 按父行位置定位。
- **粘贴**：拦截 `paste` 里的文件（截图、复制的图片文件）走加密上传；HTML/纯文本粘贴交给 Tiptap 默认 schema 清洗，不再出现 `\_` 转义。
- **复制**：Tiptap 默认写 `text/html` + `text/plain`，所见即所得，删掉 `note-clipboard.ts` 的接管逻辑（工具函数保留给可能的别处引用，编辑器不再调用）。

### 3.5 保存与外部同步

- `onUpdate` → `getHTML()` → 立即 `emit('change')`（侧栏解析用）+ 500ms 防抖 `emit('update')`（落盘）。
- `props.note` 外部变化（切换实体、侧栏重命名/删除资源）→ 与本地快照比较，不同则 `setContent(..., { emitUpdate: false })`，不触发回传。
- 卸载前把未落盘内容补交一次（沿用现有逻辑）。

## 4. 风险

- **Tiptap 依赖安装**：本机 pnpm store 曾出现损坏（`ERR_PNPM_EIO`），需要重建仓库内 store 后安装；锁文件格式必须保持 9.0，CI 用 pnpm 10。
- **老数据兼容**：Markdown 转 HTML 依赖 `@tiptap/markdown` 对表格、任务列表、图片的支持；转换失败的正文要保底（转换异常时退回纯文本段落，不丢原文）。侧栏的附件重命名/删除在 HTML 下要重新实现，必须覆盖 `&amp;` 转义。
- **体积**：lowlight 会带入 highlight.js 常用语言，打包体积增加；只注册常用语言子集。
- **平台**：编辑器逻辑纯前端，macOS / Windows 共用；图片地址仍走 `noteImageUrl` 的平台分支，不改 Rust。

## 5. 验收

- `pnpm build` 通过；`pnpm exec tauri dev` 重启后手工验证：
  1. 打开老 Markdown 笔记，标题/列表/表格/图片正常显示，大纲跳转可用。
  2. 输入 `/` 出现分组菜单，键盘可选，选「表格」插入 3×3 表格。
  3. 表格悬停出现行列手柄，插入/删除行列、对齐、改列宽正常。
  4. 左侧手柄拖拽可换块顺序，`+` 可插入新块。
  5. 选中文字加粗/高亮/改色后切走再切回，格式仍在（HTML 落盘）。
  6. 粘贴截图、拖入图片、工具栏选图三种方式都能加密落盘并在正文显示。
  7. 侧栏附件能识别新插入的图片，重命名/删除后正文同步更新。
