import StarterKit from '@tiptap/starter-kit'
import { TableKit } from '@tiptap/extension-table'
import { TaskList } from '@tiptap/extension-task-list'
import { TaskItem } from '@tiptap/extension-task-item'
import { Highlight } from '@tiptap/extension-highlight'
import { Color, TextStyle } from '@tiptap/extension-text-style'
import { TextAlign } from '@tiptap/extension-text-align'
import { Placeholder } from '@tiptap/extension-placeholder'
import { Image } from '@tiptap/extension-image'
import { Markdown } from '@tiptap/markdown'
import { common, createLowlight } from 'lowlight'
import { Indent } from './indent'
import { NoteCodeBlock } from './code-block'

/**
 * 笔记编辑器的扩展集合。
 *
 * 取舍：
 * - StarterKit 自带的代码块换成 lowlight 版本（有语法高亮），所以这里关掉 codeBlock；
 * - 标题只到四级：飞书也是四级，五/六级在块菜单里没有入口，留着只会让 Markdown 互相转不回；
 * - 表格打开列宽拖拽（resizable），行列手柄由 TableOverlay 叠在 DOM 上；
 * - Markdown 扩展负责把老笔记（Markdown）解析成文档，新笔记仍以 HTML 落盘。
 */
export const lowlight = createLowlight(common)

/** 代码块语言候选（够覆盖日常脚本 / 配置 / 日志） */
export const CODE_LANGUAGES: Array<{ value: string; label: string }> = [
  { value: 'plaintext', label: '纯文本' },
  { value: 'bash', label: 'Bash' },
  { value: 'shell', label: 'Shell' },
  { value: 'javascript', label: 'JavaScript' },
  { value: 'typescript', label: 'TypeScript' },
  { value: 'json', label: 'JSON' },
  { value: 'html', label: 'HTML' },
  { value: 'css', label: 'CSS' },
  { value: 'python', label: 'Python' },
  { value: 'java', label: 'Java' },
  { value: 'go', label: 'Go' },
  { value: 'rust', label: 'Rust' },
  { value: 'sql', label: 'SQL' },
  { value: 'yaml', label: 'YAML' },
  { value: 'xml', label: 'XML' },
  { value: 'markdown', label: 'Markdown' },
  { value: 'diff', label: 'Diff' },
]

export function createNoteExtensions() {
  return [
    StarterKit.configure({
      codeBlock: false,
      heading: { levels: [1, 2, 3, 4] },
      // 拖拽排序时的落点指示线：飞书是 2px 品牌蓝
      dropcursor: { color: 'var(--primary)', width: 2 },
      link: {
        openOnClick: false,
        autolink: true,
        HTMLAttributes: { rel: 'noopener noreferrer nofollow', target: '_blank' },
      },
    }),
    Indent,
    NoteCodeBlock.configure({ lowlight, defaultLanguage: null }),
    TableKit.configure({
      // resizable 关闭：prosemirror-tables 的 columnResizing 是「每格一个 handle」，
      // 视觉上竖线断断续续。列宽拖拽改成 TableOverlay 里的自定义实现（整列一条连续竖线）。
      // cellMinWidth 抬高到 100，空表格也有合理宽度、不会被 table-layout:fixed 挤成窄条。
      table: { resizable: false, cellMinWidth: 100, HTMLAttributes: { class: 'note-table' } },
      tableCell: { HTMLAttributes: { class: 'note-cell' } },
      tableHeader: { HTMLAttributes: { class: 'note-cell note-cell--head' } },
    }),
    TaskList,
    TaskItem.configure({ nested: true }),
    Highlight.configure({ multicolor: true }),
    TextStyle,
    Color,
    TextAlign.configure({ types: ['heading', 'paragraph'] }),
    Image.configure({ inline: false, allowBase64: true }),
    Placeholder.configure({
      placeholder: ({ node, pos, editor }) => {
        if (node.type.name === 'heading') return '标题'
        // 代码块自带顶栏标签，不需要「输入正文」这类占位提示
        if (node.type.name === 'codeBlock') return ''
        // 表格单元格里不显示占位文案，否则整张空表都是提示语；
        // pos 在文末可能比文档大 1，resolve 前先夹一下，否则会抛 Position out of range
        try {
          const size = editor.state.doc.content.size
          const $pos = editor.state.doc.resolve(Math.max(0, Math.min(pos, size)))
          // 从当前节点的父级一路往上找：只要在表格里就不显示
          // （只查 depth - 1 会漏掉 tableCell 本身，空表格子里仍会飘出提示）
          for (let depth = $pos.depth; depth > 0; depth -= 1) {
            const name = $pos.node(depth).type.name
            if (name === 'tableCell' || name === 'tableHeader') return ''
          }
        } catch {
          // 文档正在重建时拿不到父节点，退回默认文案
        }
        return '输入正文，或按 / 插入标题、列表、表格…'
      },
      includeChildren: true,
    }),
    Markdown.configure({ indentation: { style: 'space', size: 2 } }),
  ]
}
