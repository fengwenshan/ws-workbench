import { ICONS } from './icons'

/**
 * 块手柄两个菜单（`+` 插入菜单 / `T` 块操作菜单）的数据定义。
 *
 * 只描述结构，不碰编辑器：点击后统一 emit 一个动作 id，由 NoteEditor 执行。
 * 这样菜单组件可以完全无状态地渲染，执行逻辑留在持有 editor 的那一层。
 */

export const TEXT_COLORS = [
  '#111827',
  '#6b7280',
  '#dc2626',
  '#ea580c',
  '#ca8a04',
  '#16a34a',
  '#0d9488',
  '#2563eb',
  '#7c3aed',
  '#db2777',
]

export const HIGHLIGHT_COLORS = [
  '#fef08a',
  '#bbf7d0',
  '#bfdbfe',
  '#fbcfe8',
  '#fed7aa',
  '#e9d5ff',
  '#e5e7eb',
]

export type MenuTone = 'blue' | 'green' | 'orange' | 'purple' | 'gray'

export interface MenuItem {
  /** 动作 id，`type:h1` / `insert:table` / `align:left` … */
  id: string
  title: string
  icon: string
  tone?: MenuTone
  /** 当前块已是该类型时高亮 */
  active?: boolean
  /** 有值则渲染成带右箭头的二级菜单 */
  submenu?: 'indent' | 'color'
  danger?: boolean
}

export interface MenuSection {
  title?: string
  /** grid：纯图标方块（飞书顶部那排）；list：图标 + 文字 */
  layout: 'grid' | 'list'
  items: MenuItem[]
}

/** `+` 菜单：上半是基础块类型网格，下半是「常用」的富内容 */
export const INSERT_SECTIONS: MenuSection[] = [
  {
    title: '基础',
    layout: 'grid',
    items: [
      { id: 'type:h1', title: '一级标题', icon: ICONS.h1, tone: 'blue' },
      { id: 'type:h2', title: '二级标题', icon: ICONS.h2, tone: 'blue' },
      { id: 'type:h3', title: '三级标题', icon: ICONS.h3, tone: 'blue' },
      { id: 'type:ordered', title: '有序列表', icon: ICONS.ordered, tone: 'blue' },
      { id: 'type:bullet', title: '无序列表', icon: ICONS.bullet, tone: 'blue' },
      { id: 'type:task', title: '任务列表', icon: ICONS.task, tone: 'blue' },
      { id: 'type:code', title: '代码块', icon: ICONS.code, tone: 'gray' },
      { id: 'type:quote', title: '引用', icon: ICONS.quote, tone: 'gray' },
      { id: 'insert:divider', title: '分割线', icon: ICONS.divider, tone: 'orange' },
    ],
  },
  {
    title: '常用',
    layout: 'list',
    items: [
      { id: 'insert:image', title: '图片', icon: ICONS.image, tone: 'green' },
      { id: 'insert:table', title: '表格', icon: ICONS.table, tone: 'green' },
      { id: 'insert:highlight-block', title: '高亮块', icon: ICONS.bulb, tone: 'orange' },
    ],
  },
]

/**
 * `T` 菜单：就地转换当前块 + 缩进对齐 / 颜色 / 剪贴板。
 *
 * 对齐、颜色、缩进这些操作依赖光标所在块，所以父级在打开菜单时会把选区铺满整块。
 */
export function blockSections(
  active: (name: string, attrs?: Record<string, unknown>) => boolean,
): MenuSection[] {
  return [
    {
      layout: 'grid',
      items: [
        { id: 'type:text', title: '正文', icon: ICONS.text, active: active('paragraph') },
        {
          id: 'type:h1',
          title: '一级标题',
          icon: ICONS.h1,
          active: active('heading', { level: 1 }),
        },
        {
          id: 'type:h2',
          title: '二级标题',
          icon: ICONS.h2,
          active: active('heading', { level: 2 }),
        },
        {
          id: 'type:h3',
          title: '三级标题',
          icon: ICONS.h3,
          active: active('heading', { level: 3 }),
        },
        { id: 'type:ordered', title: '有序列表', icon: ICONS.ordered, active: active('orderedList') },
        { id: 'type:bullet', title: '无序列表', icon: ICONS.bullet, active: active('bulletList') },
        { id: 'type:task', title: '任务列表', icon: ICONS.task, active: active('taskList') },
        { id: 'type:code', title: '代码块', icon: ICONS.code, active: active('codeBlock') },
        { id: 'type:quote', title: '引用', icon: ICONS.quote, active: active('blockquote') },
      ],
    },
    {
      layout: 'list',
      items: [
        { id: 'sub:indent', title: '缩进和对齐', icon: ICONS.indent, submenu: 'indent' },
        { id: 'sub:color', title: '颜色', icon: ICONS.palette, submenu: 'color' },
      ],
    },
    {
      layout: 'list',
      items: [
        { id: 'cut', title: '剪切', icon: ICONS.cut },
        { id: 'copy', title: '复制', icon: ICONS.copy },
        { id: 'delete', title: '删除', icon: ICONS.trash, danger: true },
      ],
    },
  ]
}

/** 「缩进和对齐」二级菜单 */
export const INDENT_ITEMS: MenuItem[] = [
  { id: 'indent:more', title: '增加缩进', icon: ICONS.indent },
  { id: 'indent:less', title: '减少缩进', icon: ICONS.outdent },
  { id: 'align:left', title: '左对齐', icon: ICONS.alignLeft },
  { id: 'align:center', title: '居中', icon: ICONS.alignCenter },
  { id: 'align:right', title: '右对齐', icon: ICONS.alignRight },
  { id: 'align:justify', title: '两端对齐', icon: ICONS.alignJustify },
]
