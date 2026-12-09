# 笔记图片交互实施计划(2026-12-07)

设计:[2026-12-07-note-image-interaction-design.md](../specs/2026-12-07-note-image-interaction-design.md)

## 步骤

- [ ] 1. `src/editor/note/image.ts`:NoteImage = Image.extend(data-align attribute,default 'left',parseHTML/renderHTML)
- [ ] 2. `src/editor/note/extensions.ts`:换成 NoteImage + resize 配置(enabled / 四角 / minWidth 60 / 锁比例)
- [ ] 3. `src/components/note/ImagePreview.vue`:全屏遮罩、底部工具栏(翻页/缩放/适应窗口/复制/下载)、滚轮缩放、拖拽平移、双击切换、Esc/×/遮罩关闭
- [ ] 4. `src/components/note/ImageOverlay.vue`:mousemove capture 悬停检测、对齐工具栏(三按钮 + 当前态高亮)、点击 updateAttributes
- [ ] 5. `src/components/NoteEditor.vue`:挂两个浮层(tick 驱动重算)、click capture 单击判定(<4px 且非把手/工具栏 → openPreview)、收集正文图片、全局样式(把手视觉 / data-align 对齐 / 预览遮罩)
- [ ] 6. `docs/features.md`:图片交互说明
- [ ] 7. `pnpm build` 绿 + Tabbit 浏览器实测(设计文档测试清单 5 项)+ 提交

## 风险

- ResizableNodeView 的把手 DOM 结构需实测确认类名(className 选项指定),样式才能命中。
- wst-img 协议在 Tauri 与浏览器 demo 行为可能不同,demo 用 objectURL 验证主路径。
