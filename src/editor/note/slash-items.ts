import type { Editor } from '@tiptap/vue-3'
import { ICONS } from './icons'

/**
 * `/` 菜单的命令注册表。
 *
 * 只描述「有什么、长什么样、点了做什么」，弹层与键盘交互在 SlashMenu.vue 里。
 * 图标集中在 icons.ts（与块手柄菜单共用），统一 16px。
 */
export interface SlashItem {
  id: string
  title: string
  /** 分组标题，菜单按注册顺序分组渲染 */
  group: string
  /** 过滤用的别名（拼音首字母 / 英文） */
  keywords: string[]
  icon: string
  tone: 'blue' | 'green' | 'orange' | 'purple' | 'gray'
  run: (editor: Editor) => void
}

/**
 * @param pickImages 插入图片要走上层组件的选图 + 加密上传，所以由调用方注入
 */
export function createSlashItems(pickImages: () => void): SlashItem[] {
  return [
    {
      id: 'text',
      title: '文本',
      group: '基础',
      keywords: ['text', 'wenben', 'wb', '正文', '段落'],
      icon: ICONS.text,
      tone: 'gray',
      run: (editor) => editor.chain().focus().setParagraph().run(),
    },
    {
      id: 'h1',
      title: '一级标题',
      group: '基础',
      keywords: ['h1', 'heading1', 'yijibiaoti', 'biaoti'],
      icon: ICONS.h1,
      tone: 'blue',
      run: (editor) => editor.chain().focus().setHeading({ level: 1 }).run(),
    },
    {
      id: 'h2',
      title: '二级标题',
      group: '基础',
      keywords: ['h2', 'heading2', 'erjibiaoti', 'biaoti'],
      icon: ICONS.h2,
      tone: 'blue',
      run: (editor) => editor.chain().focus().setHeading({ level: 2 }).run(),
    },
    {
      id: 'h3',
      title: '三级标题',
      group: '基础',
      keywords: ['h3', 'heading3', 'sanjibiaoti', 'biaoti'],
      icon: ICONS.h3,
      tone: 'blue',
      run: (editor) => editor.chain().focus().setHeading({ level: 3 }).run(),
    },
    {
      id: 'h4',
      title: '四级标题',
      group: '基础',
      keywords: ['h4', 'heading4', 'sijibiaoti', 'biaoti'],
      icon: ICONS.h4,
      tone: 'blue',
      run: (editor) => editor.chain().focus().setHeading({ level: 4 }).run(),
    },
    {
      id: 'bullet',
      title: '无序列表',
      group: '基础',
      keywords: ['bullet', 'list', 'wuxuliebiao', 'ul'],
      icon: ICONS.bullet,
      tone: 'blue',
      run: (editor) => editor.chain().focus().toggleBulletList().run(),
    },
    {
      id: 'ordered',
      title: '有序列表',
      group: '基础',
      keywords: ['ordered', 'number', 'youxuliebiao', 'ol'],
      icon: ICONS.ordered,
      tone: 'blue',
      run: (editor) => editor.chain().focus().toggleOrderedList().run(),
    },
    {
      id: 'task',
      title: '任务列表',
      group: '基础',
      keywords: ['task', 'todo', 'check', 'renwu', 'daiban'],
      icon: ICONS.task,
      tone: 'blue',
      run: (editor) => editor.chain().focus().toggleTaskList().run(),
    },
    {
      id: 'code',
      title: '代码块',
      group: '常用',
      keywords: ['code', 'daima', 'pre'],
      icon: ICONS.code,
      tone: 'gray',
      run: (editor) => editor.chain().focus().toggleCodeBlock().run(),
    },
    {
      id: 'quote',
      title: '引用',
      group: '常用',
      keywords: ['quote', 'yinyong', 'blockquote'],
      icon: ICONS.quote,
      tone: 'gray',
      run: (editor) => editor.chain().focus().toggleBlockquote().run(),
    },
    {
      id: 'divider',
      title: '分割线',
      group: '常用',
      keywords: ['divider', 'hr', 'fengexian'],
      icon: ICONS.divider,
      tone: 'orange',
      run: (editor) => editor.chain().focus().setHorizontalRule().run(),
    },
    {
      id: 'image',
      title: '图片',
      group: '常用',
      keywords: ['image', 'img', 'picture', 'tupian'],
      icon: ICONS.image,
      tone: 'green',
      run: () => pickImages(),
    },
    {
      id: 'table',
      title: '表格',
      group: '表格',
      keywords: ['table', 'biaoge', 'grid'],
      icon: ICONS.table,
      tone: 'green',
      run: (editor) =>
        editor.chain().focus().insertTable({ rows: 3, cols: 3, withHeaderRow: true }).run(),
    },
    {
      id: 'highlight-block',
      title: '高亮块',
      group: '常用',
      keywords: ['callout', 'highlight', 'gaoliangkuai', 'tip'],
      icon: ICONS.bulb,
      tone: 'orange',
      run: (editor) => editor.chain().focus().setHighlightBlock().run(),
    },
  ]
}

/** 过滤：标题、别名、拼音首字母任一命中（不区分大小写） */
export function filterSlashItems(items: SlashItem[], query: string): SlashItem[] {
  const keyword = query.trim().toLowerCase()
  if (!keyword) return items
  return items.filter((item) => {
    if (item.title.toLowerCase().includes(keyword)) return true
    return item.keywords.some((alias) => alias.toLowerCase().includes(keyword))
  })
}
