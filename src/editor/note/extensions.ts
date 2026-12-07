import StarterKit from '@tiptap/starter-kit'
import { TableKit } from '@tiptap/extension-table'
import { TaskList } from '@tiptap/extension-task-list'
import { TaskItem } from '@tiptap/extension-task-item'
import { Highlight } from '@tiptap/extension-highlight'
import { Color, TextStyle } from '@tiptap/extension-text-style'
import { TextAlign } from '@tiptap/extension-text-align'
import { Placeholder } from '@tiptap/extension-placeholder'
import { Markdown } from '@tiptap/markdown'
import { common, createLowlight } from 'lowlight'
import { Indent } from './indent'
import { NoteCodeBlock } from './code-block'
import { NoteImage } from './image'
import { HighlightBlock } from './highlight-block'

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
    HighlightBlock,
    TableKit.configure({
      // 列宽拖拽用官方 prosemirror-tables 的 columnResizing 插件（resizable: true）：
      // 悬停列边界光标变 col-resize，拖动实时改列宽，松手写入 colwidth。
      // 行列插入 / 删除 / 表头切换的浮层 UI 由 TableOverlay 提供。
      table: {
        resizable: true,
        cellMinWidth: 100,
        // 拖拽热区宽度(官方默认 5px):扩到 12px,鼠标在最右边界条上也能
        // 直接拖最后一列宽;同时 handleMouseMove 会把 resize-cursor 挂上
        handleWidth: 12,
        HTMLAttributes: { class: 'note-table' },
      },
      tableCell: { HTMLAttributes: { class: 'note-cell' } },
      tableHeader: { HTMLAttributes: { class: 'note-cell note-cell--head' } },
    }),
    TaskList,
    TaskItem.configure({ nested: true }),
    Highlight.configure({ multicolor: true }),
    TextStyle,
    Color,
    TextAlign.configure({ types: ['heading', 'paragraph'] }),
    // 图片:四角拖拽缩放(官方 ResizableNodeView,锁宽高比,尺寸写进节点属性随
    // HTML 落盘);对齐(data-align)与单击预览由 NoteEditor / ImageOverlay 承担
    NoteImage.configure({
      inline: false,
      allowBase64: true,
      resize: {
        enabled: true,
        directions: ['top-left', 'top-right', 'bottom-left', 'bottom-right'],
        minWidth: 60,
        alwaysPreserveAspectRatio: true,
      },
    }),
    // 占位提示全部移除（用户要求：空白行只要获取焦点即可，不放提示语）
    Placeholder.configure({
      placeholder: () => '',
      includeChildren: true,
    }),
    Markdown.configure({ indentation: { style: 'space', size: 2 } }),
  ]
}
