import { Extension } from '@tiptap/core'
import { Suggestion, type SuggestionOptions, type SuggestionProps } from '@tiptap/suggestion'
import { filterSlashItems, type SlashItem } from './slash-items'
import { closeSlashMenu, slashMenu } from './slash-state'

/**
 * 输入 `/` 弹出命令菜单。
 *
 * 交互约定（对齐飞书）：
 * - 触发后继续输入的文字作为过滤词，`/` 与过滤词在选中命令时一起删掉；
 * - ↑↓ 移动、Enter 执行、Esc 关闭；菜单打开时这些键不再交给编辑器；
 * - 点击别处 / 编辑器失焦 / 滚动时关闭，避免浮层飘在错误位置。
 */

/** 当前 suggestion 的回调参数，Enter 时用它执行选中项 */
let activeProps: SuggestionProps<SlashItem> | null = null

export function createSlashExtension(getItems: () => SlashItem[]) {
  return Extension.create({
    name: 'slashCommand',

    addProseMirrorPlugins() {
      const options: Omit<SuggestionOptions<SlashItem>, 'editor'> = {
        char: '/',
        startOfLine: false,
        allowSpaces: false,
        // 「1/2」「and/or」这种斜杠不该弹菜单：只认行首或空白之后的 `/`
        allow: ({ state, range }) => {
          // 选中命令后正文被删短，旧 range 可能已经越界，这里必须先挡掉
          if (range.from < 0 || range.from > state.doc.content.size) return false
          try {
            const $from = state.doc.resolve(range.from)
            const name = $from.parent.type.name
            if (name !== 'paragraph' && name !== 'heading') return false
            const before = $from.parent.textBetween(0, $from.parentOffset, undefined, '\ufffc')
            return before.length === 0 || /\s$/.test(before)
          } catch {
            return false
          }
        },
        items: ({ query }) => filterSlashItems(getItems(), query),
        // 只有「真正输入了字符」才弹出：点击 / 把光标移到已有 `/` 后面只是 selection
        // 变化（docChanged=false），不该重新弹菜单。菜单已打开时继续输入过滤词
        // （docChanged=true）则保持。这样对齐飞书：只有敲 `/` 才唤起。
        shouldShow: ({ transaction }) => {
          if (slashMenu.open) return true
          return transaction.docChanged
        },
        command: ({ editor, range, props }) => {
          // 先删掉「/过滤词」，再执行命令；两步分开，命令里的 setParagraph 之类不会把文字留下
          editor.chain().focus().deleteRange(range).run()
          props.run(editor)
          closeSlashMenu()
        },
        render: () => ({
          onStart: (props) => syncMenu(props),
          onUpdate: (props) => syncMenu(props),
          onKeyDown: ({ event }) => handleKeyDown(event),
          onExit: () => {
            activeProps = null
            closeSlashMenu()
          },
        }),
      }

      return [Suggestion({ editor: this.editor, ...options })]
    },
  })
}

/** 鼠标点选：菜单组件与插件之间只需要这一个入口 */
export function runSlashItem(index: number) {
  const item = activeProps?.items[index]
  if (!item || !activeProps) return
  activeProps.command(item)
}

function syncMenu(props: SuggestionProps<SlashItem>) {
  activeProps = props
  const rect = props.clientRect?.()
  slashMenu.items = props.items
  slashMenu.active = 0
  slashMenu.query = props.query
  slashMenu.x = rect?.left ?? 0
  slashMenu.y = (rect?.bottom ?? 0) + 6
  slashMenu.caretTop = rect?.top ?? 0
  // 没有候选时仍然弹层，用「没有匹配」提示，避免用户以为没触发
  slashMenu.open = true
}

function handleKeyDown(event: KeyboardEvent): boolean {
  if (!slashMenu.open) return false
  const total = slashMenu.items.length

  if (event.key === 'Escape') {
    closeSlashMenu()
    return true
  }
  if (event.key === 'ArrowDown') {
    if (total > 0) slashMenu.active = (slashMenu.active + 1) % total
    return true
  }
  if (event.key === 'ArrowUp') {
    if (total > 0) slashMenu.active = (slashMenu.active - 1 + total) % total
    return true
  }
  if (event.key === 'Enter') {
    const item = activeProps?.items[slashMenu.active]
    if (item && activeProps) activeProps.command(item)
    return true
  }
  return false
}
