import { CodeBlockLowlight } from '@tiptap/extension-code-block-lowlight'
import { VueNodeViewRenderer } from '@tiptap/vue-3'
import CodeBlockView from '@/components/note/CodeBlockView.vue'

/**
 * 带工具栏的代码块（对齐飞书）。
 *
 * 在 lowlight 语法高亮的基础上，给代码块包一个 NodeView 外壳：
 * 顶栏（折叠 / 语言下拉 / 自动换行 / 复制）+ 代码区。
 * 高亮本身仍由 CodeBlockLowlight 的 LowlightPlugin 用 inline decoration 完成，
 * 这里只负责外壳，代码文本照常由 NodeViewContent 渲染。
 *
 * 折叠与自动换行各存成一个 node attribute（collapsed / wrap），随 HTML 一起落盘。
 */
export const NoteCodeBlock = CodeBlockLowlight.extend({
  name: 'codeBlock',

  addAttributes() {
    return {
      ...this.parent?.(),
      collapsed: {
        default: false,
        parseHTML: (element) => element.getAttribute('data-collapsed') === 'true',
        renderHTML: (attributes) =>
          attributes.collapsed ? { 'data-collapsed': 'true' } : {},
      },
      wrap: {
        default: false,
        parseHTML: (element) => element.getAttribute('data-wrap') === 'true',
        renderHTML: (attributes) => (attributes.wrap ? { 'data-wrap': 'true' } : {}),
      },
    }
  },

  addNodeView() {
    return VueNodeViewRenderer(CodeBlockView)
  },
})
