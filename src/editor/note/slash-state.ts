import { reactive } from 'vue'
import type { SlashItem } from './slash-items'

/**
 * `/` 菜单的共享状态。
 *
 * 插件（ProseMirror）和 Vue 弹层之间没有现成的通道：插件在 `render()` 回调里把
 * 位置 / 候选写进这个 reactive 对象，NoteEditor 里的 SlashMenu 直接读，避免再引
 * 一套 tippy 之类的定位库。
 */
export interface SlashMenuState {
  open: boolean
  items: SlashItem[]
  /** 键盘高亮的候选下标 */
  active: number
  /** 浮层左上角坐标（相对视口） */
  x: number
  y: number
  /** 光标矩形顶部（视口坐标）：翻转定位时菜单底边贴它,不遮当前行 */
  caretTop: number
  query: string
}

export const slashMenu = reactive<SlashMenuState>({
  open: false,
  items: [],
  active: 0,
  x: 0,
  y: 0,
  caretTop: 0,
  query: '',
})

export function closeSlashMenu() {
  slashMenu.open = false
  slashMenu.items = []
  slashMenu.active = 0
  slashMenu.query = ''
}
