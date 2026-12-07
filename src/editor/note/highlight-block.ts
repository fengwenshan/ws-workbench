import { Node, mergeAttributes } from '@tiptap/core'

/**
 * 高亮块（对齐飞书的 callout）：浅色背景 + 圆角容器，首格放图标,内容为块级段落。
 *
 * 结构 data-highlight-block 容器（div）> 图标(纯 CSS,data-emoji 属性给伪元素? 图标用
 * span 内嵌 SVG)+ content 区(可放段落 / 标题 / 列表)。颜色存 data-color(4 飞书色),
 * 随 HTML 落盘;老笔记没有该节点时按普通块渲染。
 *
 * 图标可点击循环换色(飞书同款交互);删除块用块手柄。
 */
declare module '@tiptap/core' {
  interface Commands<ReturnType> {
    highlightBlock: {
      setHighlightBlock: () => ReturnType
    }
  }
}

export const HighlightBlock = Node.create({
  name: 'highlightBlock',

  group: 'block',

  content: 'block+',

  defining: true,

  addAttributes() {
    return {
      color: {
        default: 'orange',
        parseHTML: (element) => element.getAttribute('data-color') ?? 'orange',
        renderHTML: (attributes) => ({ 'data-color': attributes.color }),
      },
      icon: {
        default: 'bulb',
        parseHTML: (element) => element.getAttribute('data-icon') ?? 'bulb',
        renderHTML: (attributes) => ({ 'data-icon': attributes.icon }),
      },
    }
  },

  parseHTML() {
    return [{ tag: 'div[data-highlight-block]' }]
  },

  renderHTML({ HTMLAttributes }) {
    return ['div', mergeAttributes(HTMLAttributes, { 'data-highlight-block': '' }), 0]
  },

  addCommands() {
    return {
      setHighlightBlock:
        () =>
        ({ commands }) =>
          commands.wrapIn(this.name),
    }
  },
})
