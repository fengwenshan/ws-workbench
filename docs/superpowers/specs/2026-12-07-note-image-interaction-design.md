# 笔记图片交互设计:缩放 / 对齐 / 预览(2026-12-07)

## 背景

笔记编辑器的图片(`@tiptap/extension-image` 3.35.1,块级、allowBase64)目前只有静态展示:不能调大小、不能对齐、点击无任何交互。对齐飞书的图片交互:四角拖拽缩放、悬停出对齐工具栏(靠左/居中/靠右)、单击全屏预览(底部工具栏:翻页/缩放/复制/下载)。

需求确认:缩放用拖拽把手(锁宽高比);对齐入口用悬浮工具栏;预览用全屏遮罩 + 缩放平移。

## 方案

### 1. 缩放:官方 resize 能力

3.35 的 Image 扩展内置 `ResizableNodeView`(来自 @tiptap/core),`resize: false` 是默认值,打开即可:

```ts
Image.configure({
  inline: false,
  allowBase64: true,
  resize: {
    enabled: true,
    directions: ['top-left', 'top-right', 'bottom-left', 'bottom-right'],
    minWidth: 60,
    alwaysPreserveAspectRatio: true,
  },
})
```

- 拖拽中 `onResize` 实时改元素尺寸,松手 `onCommit` 把 `width/height` 写进节点属性(扩展自己实现),随 HTML 落盘。
- 旧笔记图片无 `width` 属性:保持自适应(`max-width: 100%`),不迁移。
- 把手视觉用 `className: { handle: 'note-img-resize-handle', ... }` + 项目 CSS 令牌(品牌蓝小方块,6px 圆角内 4px 手柄),样式放 NoteEditor 全局段(NodeView 渲染的 DOM 不在 scoped 作用域)。
- NodeView 的容器 wrapper 是 `ResizableNodeView` 自己生成的元素;图片选中态由 PM NodeSelection 管理,FormatBubble 已跳过 NodeSelection 不冲突。

### 2. 对齐:悬浮小工具栏 + data-align 属性

**属性**:`src/editor/note/image.ts` 用 `Image.extend` 加 `dataAlign` attribute:

- `default: 'left'`,`parseHTML: el.getAttribute('data-align')`,`renderHTML: attrs.dataAlign && attrs.dataAlign !== 'left' ? { 'data-align': attrs.dataAlign } : {}`
- 左对齐是缺省值不落属性,老笔记零迁移。

**CSS**(NoteEditor 全局段):

```css
.note-prose img[data-align='center'] { display: block; margin-inline: auto; }
.note-prose img[data-align='right'] { display: block; margin-left: auto; }
```

块级 img 缺省就是靠左,不用为 left 写样式。

**工具栏**:`src/components/note/ImageOverlay.vue`,结构与 TableOverlay 同模式:

- props: `editor / container / tick`;document mousemove(capture)找 `target.closest('.note-prose img')`,命中后量图片 rect 建立悬停态,移出图片与工具栏整体后隐藏。
- 工具栏渲染在 container(`.note-editor__doc`,position:relative)内,图片上方居中,三个按钮:靠左 / 居中 / 靠右(antd 图标 AlignLeftOutlined / AlignCenterOutlined / AlignRightOutlined),当前对齐态高亮(读 `editor.getAttributes('image').dataAlign`)。
- 点击:`editor.view.dispatch` 设 NodeSelection 到该图 + `updateAttributes('image', { dataAlign })`,一次事务;完成后保留悬停态。
- 与 DragHandle 块手柄:图片是 atom 节点,`onNodeChange` 对 image 显示图片图标手柄,两者位置(手柄在块左、工具栏在图上方)不重叠,无需额外屏蔽。
- z-index 与表格浮层同级(12),图片与表格不相邻时不会同时出现。

### 3. 预览:全屏遮罩 + 底部工具栏

`src/components/note/ImagePreview.vue`,Teleport 到 body,暗色半透明遮罩(rgba 令牌,亮暗主题都过):

**打开数据**:NoteEditor 的 `previewImages` ref,`openPreview(startIndex)` 时从 `editor.getHTML()` 用 DOMParser 收集正文全部 `img[src]`,存 `string[]` + index;demo 的 objectURL 与 `wst-img` 协议地址都直接进 `<img src>`。

**结构**(对齐豆包截图):

- 左上角(或右上角)关闭按钮 ×;Esc / 点遮罩空白关闭;图片加载失败显示占位文案。
- 中央大图:`transform: translate(...) scale(...)` 控制平移与缩放,初始适应窗口(`min(容器宽/图宽, 容器高/图高, 1)`),带 transition(拖拽平移/滚轮缩放时关 transition)。
- 底部工具栏(深色圆角条,图标按钮):◀ n/N ▶ 翻页 | 缩小 百分比 放大 适应窗口 | 复制 下载。

**缩放平移**:

- scale 范围 0.1–5,按钮步进 ±25%,滚轮 ±10%(preventDefault,不冒泡到正文滚动),双击切换 100% ↔ 适应窗口。
- 按住图片拖拽平移(translate 记 x/y);缩放围绕鼠标位置(以容器中心为基准换算)。
- 切换图片 / 重新打开时重置为适应窗口。

**复制 / 下载**:

- 复制:`fetch(src)` → blob → `navigator.clipboard.write([ClipboardItem])`,失败 toast(antd message)且写日志;demo 环境 objectURL 同样可 fetch。
- 下载:blob → `URL.createObjectURL` → `a[download]`(文件名取 src 末段,`wst-img` 无文件名时用 `图片-<n>.png` 兜底);Tauri 与浏览器环境都走同一路径。

**单击判定**(`handleImageClick`,mousedown/up 对比):

- NoteEditor 挂 `click` capture 监听,`target.closest('.note-prose img')` 命中且 `lastMouseUp` 与 `lastMouseDown` 位移 < 4px、非 resize 把手(`.note-img-resize-handle`)、非对齐工具栏 → `openPreview`。
- 拖拽缩放/移动图片不触发(resize 由 PM NodeView 处理,handle 命中被排除)。

## 文件清单

| 文件 | 动作 |
| --- | --- |
| `src/editor/note/image.ts` | 新建:`NoteImage = Image.extend`(data-align 属性) |
| `src/editor/note/extensions.ts` | Image.configure 开 resize,换 NoteImage |
| `src/components/note/ImageOverlay.vue` | 新建:悬停对齐工具栏 |
| `src/components/note/ImagePreview.vue` | 新建:全屏预览 |
| `src/components/NoteEditor.vue` | 挂两个浮层、单击判定、把手/对齐/预览样式 |
| `docs/features.md` | 图片交互说明同步 |

## 边界与错误

- 预览打开时锁定正文滚动(overflow hidden 由遮罩层自身覆盖,不改动主滚动容器)。
- `fetch` 失败(离线 / 协议异常):复制与下载都提示失败 + log,不静默。
- 图片加载失败:预览内显示占位,不显示破图。
- 亮暗主题:遮罩、工具栏、把手全部走 CSS 令牌,`html[data-theme='dark']` 自检。

## 测试

- 纯逻辑(单击判定阈值、src 文件名提取、百分比格式化)放组件内可测函数或 `#[cfg(test)]` 等价的前端单测(项目无前端测试框架,以 `pnpm build` + 浏览器实测为准)。
- 浏览器实测清单(Tabbit):
  1. 拖四角把手缩放,松手刷新后尺寸保留(HTML 有 width/height)
  2. 悬停图片出工具栏,三个对齐各自生效并落 `data-align`,旧笔记打开无属性不报错
  3. 单击打开预览、Esc/×/遮罩关闭、多图切换、±缩放、滚轮缩放、双击切换、拖拽平移
  4. 复制与下载在 demo 环境(objectURL)工作
  5. 拖拽缩放过程中不误触发预览
