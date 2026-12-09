<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, ref, watch, watchEffect } from 'vue'
import { EditorContent, useEditor } from '@tiptap/vue-3'
import { DragHandle } from '@tiptap/extension-drag-handle-vue-3'
import { NodeRange } from '@tiptap/extension-node-range'
import { DOMSerializer, type Node as PMNode } from '@tiptap/pm/model'
import { TextSelection } from '@tiptap/pm/state'
import type { JSONContent } from '@tiptap/core'
import type { LogLevel } from '@/types'
import { createNoteExtensions } from '@/editor/note/extensions'
import { createSlashExtension } from '@/editor/note/slash-extension'
import { createSlashItems, type SlashItem } from '@/editor/note/slash-items'
import { INSERT_SECTIONS, blockSections, type MenuSection } from '@/editor/note/block-menu'
import { ICONS } from '@/editor/note/icons'
import { isNoteHtml, stripLeadingEmptyBlocks } from '@/utils/note-format'
import { countNoteWords } from '@/utils/note-text'
import { isImageFile, uploadNoteImages } from '@/utils/note-upload'
import BlockMenu from './note/BlockMenu.vue'
import FormatBubble from './note/FormatBubble.vue'
import SlashMenu from './note/SlashMenu.vue'
import TableOverlay from './note/TableOverlay.vue'
import ImageOverlay from './note/ImageOverlay.vue'
import ImageViewer from './common/ImageViewer.vue'

/**
 * 笔记编辑器（块编辑器，交互对齐飞书文档）。
 *
 * 数据流与旧版一致，只是正文格式从 Markdown 换成了编辑器 HTML：
 * - 输入 → 立即 emit change（侧栏大纲 / 附件解析用），500ms 防抖 emit update 落盘；
 * - 外部（切换实体 / 侧栏改资源）改正文 → 与本地快照比较，不同才静默 setContent；
 * - 老笔记（Markdown）打开时按 markdown 解析，第一次编辑后自然转成 HTML 保存。
 *
 * 图片仍走加密上传：工具栏选图、粘贴、拖入三条入口都收敛到 uploadNoteImages。
 */
const props = defineProps<{
  note: string
  /** 设置里配置的全局上传目录（null 表示 App 私有目录） */
  defaultUploadDir: string | null
  /**
   * 图片上传处理器（可选）：默认走 Tauri 加密上传链路；
   * 网页 demo 等无 Tauri 环境传入浏览器实现（本地 objectURL / 自有服务），
   * 返回可直接用于 <img src> 的地址数组。
   */
  uploadImages?: (files: File[]) => Promise<string[]>
  /** 显示底部状态条（字数 / 已保存）；纯白版 demo 等极简场景关闭 */
  showStatus?: boolean
}>()

const emit = defineEmits<{
  update: [note: string]
  /** 输入过程中立即回传（不落盘），供父级保持侧栏解析用的正文最新 */
  change: [note: string]
  log: [level: LogLevel, message: string]
  /** 当前读到第几个标题（0 起，-1 表示还没有标题）：供左侧大纲同步高亮 */
  activeHeading: [index: number]
}>()

const scrollRef = ref<HTMLElement | null>(null)
const docRef = ref<HTMLElement | null>(null)

// ========== 图片预览 ==========
/** 预览浮层状态:打开时从正文收集全部图片,定位到被点的那张 */
const previewOpen = ref(false)
const previewImages = ref<string[]>([])
const previewStart = ref(0)

/** 从正文收集全部图片地址(DOM 是渲染真相,objectURL / wst-img 都直接可用) */
function openImagePreview(imgEl: HTMLImageElement) {
  const doc = docRef.value
  if (!doc) return
  const all = Array.from(doc.querySelectorAll<HTMLImageElement>('.note-prose img'))
  const images = all.map((el) => el.getAttribute('src') ?? '').filter(Boolean)
  if (images.length === 0) return
  const index = Math.max(0, all.indexOf(imgEl))
  previewImages.value = images
  previewStart.value = index
  previewOpen.value = true
}

/**
 * 图片单击两段式(对齐豆包):第一次单击 = 选中(蓝框 + 四角把手常显 + 放大镜光标),
 * 选中态下再单击同一张 = 打开预览;单击其它位置 = 取消选中。
 * 按下抬起位移 > 4px 视为缩放/拖拽,不算单击。
 */
const selectedImgSrc = ref<string | null>(null)

// 选中态 class 同步到 resize 容器(NodeView DOM 不能用 Vue 绑定,直接操作 class)
watchEffect(() => {
  const doc = docRef.value
  if (!doc) return
  const src = selectedImgSrc.value
  doc.querySelectorAll<HTMLElement>('[data-resize-container].is-img-selected').forEach((el) => {
    el.classList.remove('is-img-selected')
  })
  if (!src) return
  const containers = doc.querySelectorAll<HTMLElement>('[data-resize-container]')
  for (const container of containers) {
    const img = container.querySelector<HTMLImageElement>('img')
    if (img && (img.getAttribute('src') ?? '') === src) {
      container.classList.add('is-img-selected')
      break
    }
  }
})

let mouseDownPoint: { x: number; y: number } | null = null
/** 最后一次鼠标位置:onNodeChange 校正用(官方 posAtCoords 偶发返回错块) */
let lastMouse = { x: -1, y: -1 }

function onDocMouseMove(event: MouseEvent) {
  lastMouse = { x: event.clientX, y: event.clientY }
}

function onDocMouseDown(event: MouseEvent) {
  const target = event.target
  if (!(target instanceof Element)) return
  // 高亮块图标点击:循环换色(图标是 content::before,点击落在 content 区左侧 20px)
  const blockEl = target.closest('.note-prose [data-highlight-block]')
  if (blockEl) {
    const content = blockEl.querySelector('.highlight-block__content') ?? blockEl
    const contentRect = content.getBoundingClientRect()
    // 图标区 = content 左侧 20px(与 ::before 宽度一致)
    if (event.clientX - contentRect.left <= 20) {
      const editorInstance = editor.value
      if (editorInstance && !editorInstance.isDestroyed) {
        const colors = ['orange', 'blue', 'green', 'purple']
        const current = blockEl.getAttribute('data-color') ?? 'orange'
        const next = colors[(colors.indexOf(current) + 1) % colors.length]
        // 找到该节点位置并更新 color
        const pos = editorInstance.view.posAtDOM(blockEl, 0)
        editorInstance.view.dispatch(
          editorInstance.state.tr.setNodeMarkup(pos - 1, null, {
            ...editorInstance.state.doc.nodeAt(pos - 1)?.attrs,
            color: next,
          }),
        )
      }
      event.preventDefault()
      return
    }
  }
  // 缩放把手 / 对齐工具栏上的按下不算
  if (target.closest('[data-resize-handle]') || target.closest('.image-toolbar')) {
    mouseDownPoint = null
    return
  }
  const img = target.closest('.note-prose img') as HTMLImageElement | null
  if (!img) {
    // 点到图片外:取消选中
    selectedImgSrc.value = null
    mouseDownPoint = null
    return
  }
  // 图片上按下:阻止浏览器生成 LI→img 的原生选区(::selection 蓝底会盖住正文,
  // 与 PM 的 NodeSelection 无关,只是浏览器默认行为);不 stopPropagation,
  // PM 照常收到事件完成 NodeSelection
  event.preventDefault()
  mouseDownPoint = { x: event.clientX, y: event.clientY }
}

function onDocMouseUp(event: MouseEvent) {
  const down = mouseDownPoint
  mouseDownPoint = null
  if (!down) return
  // 位移超阈值:缩放 / 拖拽,不算单击
  if (Math.hypot(event.clientX - down.x, event.clientY - down.y) > 4) return
  const target = event.target
  if (!(target instanceof Element)) return
  const img = target.closest('.note-prose img') as HTMLImageElement | null
  if (!img) return
  // 点击图片时浏览器会生成 LI→img 的原生 Range,::selection 蓝底盖在正文文字上
  // (PM 的 NodeSelection 是另一套,不受影响);清掉原生选区,蓝底立刻消失
  const domSel = window.getSelection()
  if (domSel && domSel.type === 'Range') domSel.removeAllRanges()
  const src = img.getAttribute('src') ?? ''
  // 已选中再点同一张 → 预览;否则进入选中态
  if (selectedImgSrc.value && selectedImgSrc.value === src) {
    selectedImgSrc.value = null
    openImagePreview(img)
  } else {
    selectedImgSrc.value = src
  }
}

/**
 * DragHandle 的嵌套配置必须是【组件外常量】：模板里内联对象每次渲染都是新引用，
 * DragHandle 内部 watch(deep) 会跟着触发，反复销毁重建 PM 插件——
 * 重建间隙会把 slash 建议的插件状态冲掉，表现为「空行输入 / 菜单弹不出来」。
 */
const DRAG_HANDLE_NESTED = {
  defaultRules: true,
  rules: [
    {
      id: 'noHandleInsideTableCell',
      evaluate: ({ parent }: { parent?: { type?: { name?: string } } | null }) => {
        // 表格单元格里不显示块手柄（飞书同款）：单元格内的段落手柄
        // 会叠在表格浮层的行列条带 / 插入 + 上，视觉冲突且无法点击
        const name = parent?.type?.name
        return name === 'tableCell' || name === 'tableHeader' ? 1000 : 0
      },
    },
  ],
}
/** Tiptap 的 Editor 不是 reactive，用一个计数器驱动工具栏 / 表格浮层刷新 */
const stateTick = ref(0)
/** 滚动时只让 FormatBubble 重算位置，不必带着工具栏一起重渲染 */
const scrollTick = ref(0)
/** 表格浮层的刷新信号：滚动 + transaction 都会改变表格几何，都要重算 */
const overlayTick = ref(0)
const editing = ref(false)
const content = ref(props.note ?? '')
const wordCount = computed(() => countNoteWords(content.value))

const slashItems = ref<SlashItem[]>([])

let emitTimer: number | undefined
let lastKnown = props.note ?? ''
let destroyed = false
/** 是否有还没落盘的修改（卸载时据此决定要不要补交） */
let pendingSave = false

const editor = useEditor({
  // 开头残留的空段落不显示（老 Markdown 开头的空行会被解析成一个空 <p>）
  content: stripLeadingEmptyBlocks(props.note),
  contentType: isNoteHtml(props.note) ? 'html' : 'markdown',
  extensions: [
    ...createNoteExtensions(),
    NodeRange.configure({}),
    createSlashExtension(() => slashItems.value),
  ],
  editorProps: {
    attributes: { class: 'note-prose', spellcheck: 'false' },
    // 光标在单元格内时 Ctrl+A 只选当前单元格内容（飞书同款）：
    // 默认 selectAll 会全选整个文档（把表格也一起选中），用户感知是「失去焦点」
    handleKeyDown: (view, event) => {
      if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === 'a') {
        const $pos = view.state.selection.$from
        for (let depth = $pos.depth; depth > 0; depth -= 1) {
          const node = $pos.node(depth)
          if (node.type.name === 'tableCell' || node.type.name === 'tableHeader') {
            event.preventDefault()
            const cellStart = $pos.before(depth) + 1
            const cellEnd = $pos.after(depth) - 1
            view.dispatch(view.state.tr.setSelection(TextSelection.create(view.state.doc, cellStart, cellEnd)))
            return true
          }
        }
      }
      return false
    },
    handlePaste: (_view, event) => {
      const files = Array.from(event.clipboardData?.files ?? [])
      if (files.length === 0) return false
      event.preventDefault()
      void insertImages(files)
      return true
    },
    handleDrop: (_view, event, _slice, moved) => {
      if (moved) return false
      const files = Array.from((event as DragEvent).dataTransfer?.files ?? [])
      if (files.length === 0) return false
      event.preventDefault()
      const position = dropPosition(event as DragEvent)
      void insertImages(files, position)
      return true
    },
  },
  onUpdate: ({ editor: instance }) => {
    // 内容变化时刷新块手柄的落点
    void instance
    const html = instance.getHTML()
    if (html === lastKnown) return
    lastKnown = html
    content.value = html
    editing.value = true
    pendingSave = true
    emit('change', html)
    scheduleEmit(html)
  },
  onTransaction: ({ editor: instance }) => {
    stateTick.value += 1
    // 打字 / 选区变化也会改变表格几何，浮层要跟着重算
    overlayTick.value += 1
    // 光标（selection）变了也要刷新大纲高亮：点进标题、上下移动光标都跟着亮
    if (instance.state.selection.ranges.length > 0) {
      void nextTick(updateActiveHeading)
    }
  },
  onCreate: ({ editor: instance }) => {
    content.value = instance.getHTML()
    // 老 Markdown 转出来的 HTML 与 props.note 不同，不能算作用户编辑
    lastKnown = instance.getHTML()
    // 首屏渲染完再算一次当前标题，否则大纲第一帧没有高亮
    requestAnimationFrame(() => updateActiveHeading())
  },
})

slashItems.value = createSlashItems(() => pickImages())

// ========== 保存 ==========
function scheduleEmit(value: string) {
  if (emitTimer) window.clearTimeout(emitTimer)
  emitTimer = window.setTimeout(() => {
    emitTimer = undefined
    editing.value = false
    pendingSave = false
    emit('update', value)
  }, 500)
}

function currentHtml(): string {
  const instance = editor.value
  if (!instance || instance.isDestroyed) return lastKnown
  return instance.getHTML()
}

// 外部传入新笔记：静默替换，不回传
watch(
  () => props.note,
  (value) => {
    const next = stripLeadingEmptyBlocks(value)
    if (next === lastKnown) return
    lastKnown = next
    content.value = next
    editing.value = false
    pendingSave = false
    if (emitTimer) {
      window.clearTimeout(emitTimer)
      emitTimer = undefined
    }
    const instance = editor.value
    if (!instance || instance.isDestroyed) return
    instance.commands.setContent(next, {
      contentType: isNoteHtml(next) ? 'html' : 'markdown',
      emitUpdate: false,
    })
  },
)

// ========== 对外方法 ==========
/** 静默回写正文（侧栏重命名 / 删除资源后调用） */
function setMarkdown(value: string) {
  const next = stripLeadingEmptyBlocks(value)
  lastKnown = next
  content.value = next
  editing.value = false
  pendingSave = false
  if (emitTimer) {
    window.clearTimeout(emitTimer)
    emitTimer = undefined
  }
  const instance = editor.value
  if (!instance || instance.isDestroyed) return
  if (instance.getHTML() === next) return
  instance.commands.setContent(next, {
    contentType: isNoteHtml(next) ? 'html' : 'markdown',
    emitUpdate: false,
  })
  void nextTick(updateActiveHeading)
}

function focus() {
  editor.value?.commands.focus()
}

/** 滚到第 index 个标题（index 与侧栏大纲的 NoteHeading.index 对齐） */
function scrollToHeading(index: number) {
  const instance = editor.value
  const scroller = scrollRef.value
  if (!instance || instance.isDestroyed || !scroller || index < 0) return
  const headings = instance.view.dom.querySelectorAll('h1, h2, h3, h4')
  const target = headings[index] as HTMLElement | undefined
  if (!target) return
  // 先把光标放到标题（顺手把焦点交回正文），再算滚动位置：
  // focus() 默认会自己滚一次视口，若放在后面会把 smooth 滚动拽回去
  try {
    const pos = instance.view.posAtDOM(target, 0)
    instance.chain().setTextSelection(pos).focus(null, { scrollIntoView: false }).run()
  } catch {
    // 标题节点刚被替换时 posAtDOM 可能失败，滚动到位即可
  }
  const top =
    target.getBoundingClientRect().top -
    scroller.getBoundingClientRect().top +
    scroller.scrollTop -
    12
  scroller.scrollTo({ top: Math.max(0, top), behavior: 'smooth' })
}

/** 在光标处插入一段 Markdown（保留给外部调用方，例如快捷插入模板） */
function insertMarkdown(markdown: string) {
  const instance = editor.value
  if (!instance || instance.isDestroyed || !markdown.trim()) return
  instance.chain().focus().insertContent(markdown, { contentType: 'markdown' }).run()
}

defineExpose({ setMarkdown, focus, scrollToHeading, insertMarkdown })

// ========== 块手柄 ==========
interface ActiveBlock {
  pos: number
  size: number
  type: string
  /** 空文本块：手柄只显示一个 `+`，有内容才显示 `T` + 拖拽点 */
  empty: boolean
  /** 手柄上代表当前块类型的图标 */
  icon: string
}

const activeBlock = ref<ActiveBlock | null>(null)
/** 空块（或还没量到块）时显示 `+`，其余显示 `T` + `⠿` */
// activeBlock 为 null 表示当前块不可操作（如单元格内），手柄整个隐藏
const showPlus = computed(() => activeBlock.value?.empty === true)

/**
 * 手柄的悬停桥高度：等于当前块的高度。
 *
 * DragHandle 只在鼠标离开编辑器 DOM 时隐藏手柄，而手柄浮在正文左侧的留白里 ——
 * 鼠标从文字移向手柄会先经过这段留白（不在编辑器 DOM 内），手柄当场消失。
 * 所以在手柄自己的盒子里放一条竖条（`.block-handle::after`）铺满块高，
 * 让鼠标任何时候从左侧离开正文都先落到手柄上。
 */
const handleBridgeHeight = ref(24)

function iconFor(node: PMNode, parent: PMNode | null): string {
  const name = node.type.name
  if (name === 'heading') {
    const level = Number(node.attrs.level ?? 1)
    return level === 1 ? ICONS.h1 : level === 2 ? ICONS.h2 : level === 3 ? ICONS.h3 : ICONS.h4
  }
  if (name === 'bulletList') return ICONS.bullet
  if (name === 'orderedList') return ICONS.ordered
  if (name === 'listItem' || name === 'taskItem') {
    const parentName = parent?.type.name
    if (parentName === 'orderedList') return ICONS.ordered
    if (parentName === 'taskList') return ICONS.task
    return ICONS.bullet
  }
  if (name === 'taskList') return ICONS.task
  if (name === 'codeBlock') return ICONS.code
  if (name === 'blockquote') return ICONS.quote
  if (name === 'table' || name === 'tableRow' || name === 'tableCell' || name === 'tableHeader')
    return ICONS.table
  if (name === 'horizontalRule') return ICONS.divider
  if (name === 'image') return ICONS.image
  return ICONS.text
}

function onNodeChange(payload: { node: unknown; pos: number }) {
  const instance = editor.value
  const node = payload.node as { nodeSize?: number; isTextblock?: boolean; content?: { size: number } } | null
  if (!instance || instance.isDestroyed || !node) {
    activeBlock.value = null
    return
  }
  const size = node.nodeSize ?? 1
  try {
    const pmNode = instance.state.doc.nodeAt(payload.pos)
    if (!pmNode) {
      activeBlock.value = null
      return
    }
    const $pos = instance.state.doc.resolve(payload.pos)
    const parent = $pos.depth > 0 ? $pos.node($pos.depth - 1) : null
    // 表格块（含单元格内段落被 nested rules 排除后回退的 table 候选）不显示
    // DragHandle 块手柄（飞书同款）：表格的块级操作由表格浮层自己的左上角手柄
    // （拖拽 grip / 标题行列 / 均分列宽菜单）承担，两套手柄叠在一起会互相遮挡
    const typeName = pmNode.type.name
    if (
      typeName === 'table' ||
      typeName === 'tableRow' ||
      typeName === 'tableCell' ||
      typeName === 'tableHeader' ||
      (parent && (parent.type.name === 'tableCell' || parent.type.name === 'tableHeader'))
    ) {
      activeBlock.value = null
      return
    }
    // 高亮块(callout)是【一整块】:悬停内容段落时不显示块手柄(飞书同款,
    // 用户反馈图一红框 —— 手柄叠在内容左侧很怪)。整块操作入口在块左上:
    // 悬停块边缘/顶部时由 onNodeChange(highlightBlock 块自身)出手柄
    if (
      typeName === 'highlightBlock' ||
      (parent && parent.type.name === 'highlightBlock')
    ) {
      activeBlock.value = null
      return
    }
    // posAtCoords 在 callout 最后一行的行间/底部空隙会返回块【结束位置】
    // (pos === blockEnd),nodeAt(pos) 是块后的顶层段落 —— 不命中上面的
    // parent 判定,手柄会出现在内容左侧。鼠标在 callout 边缘上同样视为
    // 悬停 callout,不出手柄
    const before = $pos.nodeBefore
    const after = $pos.nodeAfter
    const touchesCallout =
      (before && before.type.name === 'highlightBlock') ||
      (after && after.type.name === 'highlightBlock')
    if (touchesCallout) {
      activeBlock.value = null
      return
    }
    // 官方 mousemove 的 posAtCoords 偶发返回【顶层段落】(即使鼠标在 callout
    // 内,坐标被 clampToContent 校到别的块):用最后真实鼠标坐标复核 ——
    // 坐标落在某个 highlightBlock 内则视为悬停该块,不出手柄
    const mouseInCallout = (() => {
      if (lastMouse.x < 0) return false
      const callouts = instance.view.dom.querySelectorAll('[data-highlight-block]')
      for (const el of callouts) {
        const r = el.getBoundingClientRect()
        if (
          lastMouse.x >= r.left &&
          lastMouse.x <= r.right &&
          lastMouse.y >= r.top &&
          lastMouse.y <= r.bottom
        ) {
          return true
        }
      }
      return false
    })()
    if (mouseInCallout) {
      activeBlock.value = null
      return
    }
    activeBlock.value = {
      pos: payload.pos,
      size,
      type: pmNode.type.name,
      empty: pmNode.isTextblock && pmNode.content.size === 0,
      icon: iconFor(pmNode, parent),
    }
    const dom = instance.view.nodeDOM(payload.pos) as HTMLElement | null
    const height = dom?.getBoundingClientRect().height ?? 0
    // 表格这类超高的块不铺满，不然竖条会盖掉大半个编辑区
    handleBridgeHeight.value = Math.max(24, Math.min(480, Math.round(height)))
  } catch {
    activeBlock.value = null
    handleBridgeHeight.value = 24
  }
}

// ========== 块菜单（+ 插入 / T 块操作）==========
const blockMenu = ref<{
  open: boolean
  mode: 'insert' | 'block'
  anchor: { left: number; top: number; handleTop: number }
  pos: number
  size: number
}>({
  open: false,
  mode: 'insert',
  anchor: { left: 0, top: 0, handleTop: 0 },
  pos: 0,
  size: 0,
})

const menuSections = computed<MenuSection[]>(() => {
  void stateTick.value
  if (blockMenu.value.mode === 'insert') return INSERT_SECTIONS
  const instance = editor.value
  return blockSections((name, attrs) => instance?.isActive(name, attrs) ?? false)
})

function closeBlockMenu() {
  const wasBlock = blockMenu.value.mode === 'block'
  const pos = blockMenu.value.pos
  blockMenu.value.open = false
  // 收起块菜单时把铺满整块的选区收拢，否则格式气泡会立刻弹出来
  if (wasBlock) collapseToBlock(pos)
}

function collapseToBlock(pos: number) {
  const instance = editor.value
  if (!instance || instance.isDestroyed) return
  const at = Math.max(0, Math.min(pos + 1, instance.state.doc.content.size))
  try {
    instance.commands.setTextSelection(at)
  } catch {
    // 块刚被删掉时 pos 已失效，保持原选区即可
  }
}

function toggleBlockMenu(mode: 'insert' | 'block', event: MouseEvent) {
  const instance = editor.value
  const block = activeBlock.value
  if (!instance || instance.isDestroyed || !block) return
  // 同一个按钮再点一次 = 收起
  if (blockMenu.value.open && blockMenu.value.mode === mode && blockMenu.value.pos === block.pos) {
    closeBlockMenu()
    return
  }
  const rect = (event.currentTarget as HTMLElement).getBoundingClientRect()
  blockMenu.value = {
    open: true,
    mode,
    anchor: { left: rect.left, top: rect.bottom + 6, handleTop: rect.top },
    pos: block.pos,
    size: block.size,
  }
  // 块操作是「改当前块」，把选区铺满整块：菜单状态、对齐、缩进、颜色才有明确目标
  if (mode === 'block') selectBlock(block)
}

function selectBlock(block: ActiveBlock) {
  const instance = editor.value
  if (!instance || instance.isDestroyed) return
  const node = instance.state.doc.nodeAt(block.pos)
  if (!node) return
  // 表格、图片这类原子块只能整块选中；普通文本块铺满内部范围（视觉上整行浅蓝，与飞书一致）
  if (node.isAtom || node.isLeaf || node.type.name === 'table') {
    instance.chain().setNodeSelection(block.pos).focus().run()
    return
  }
  const from = block.pos + 1
  const to = Math.max(from, block.pos + block.size - 1)
  instance.chain().setTextSelection({ from, to }).focus().run()
}

function onMenuSelect(id: string) {
  const instance = editor.value
  if (!instance || instance.isDestroyed) return
  const target = { pos: blockMenu.value.pos, size: blockMenu.value.size }
  const mode = blockMenu.value.mode
  // 先关面板但保留选区：类型 / 对齐 / 颜色 / 缩进都以「铺满整块」的选区为目标
  blockMenu.value.open = false
  runMenuAction(id, target, mode)
  // 命令执行完再收拢选区，否则格式气泡会立刻压在菜单原来的位置上
  if (mode === 'block') collapseToBlock(target.pos)
}

function runMenuAction(
  id: string,
  target: { pos: number; size: number },
  mode: 'insert' | 'block',
) {
  const instance = editor.value
  if (!instance || instance.isDestroyed) return

  if (id.startsWith('type:')) {
    applyType(id.slice(5), mode === 'insert' ? target : null)
    return
  }
  if (id.startsWith('insert:')) {
    insertBlock(id.slice(7), target)
    return
  }
  if (id.startsWith('align:')) {
    instance.chain().focus().setTextAlign(id.slice(6)).run()
    return
  }
  if (id.startsWith('indent:')) {
    runIndent(id.slice(7))
    return
  }
  if (id.startsWith('color:')) {
    const color = id.slice(6)
    if (color === 'none') instance.chain().focus().unsetColor().run()
    else instance.chain().focus().setColor(color).run()
    return
  }
  if (id.startsWith('highlight:')) {
    const color = id.slice(10)
    if (color === 'none') instance.chain().focus().unsetHighlight().run()
    else instance.chain().focus().setHighlight({ color }).run()
    return
  }
  if (id === 'cut') void copyBlock(target, true)
  else if (id === 'copy') void copyBlock(target, false)
  else if (id === 'delete')
    instance.chain().focus().deleteRange({ from: target.pos, to: target.pos + target.size }).run()
}

/** 类型转换：`insertAt` 有值表示「在块下方新建一块」，否则就是原地改当前块 */
function applyType(name: string, insertAt: { pos: number; size: number } | null) {
  const instance = editor.value
  if (!instance || instance.isDestroyed) return

  if (insertAt) {
    const end = insertAt.pos + insertAt.size
    instance
      .chain()
      .focus()
      .insertContentAt(end, { type: 'paragraph' })
      .setTextSelection(end + 1)
      .run()
  }

  const inTask = instance.isActive('taskItem')
  const inList = instance.isActive('listItem') || inTask
  const listItemType = inTask ? 'taskItem' : 'listItem'
  let chain = instance.chain().focus()

  switch (name) {
    case 'text':
      if (inList) chain = chain.liftListItem(listItemType)
      if (instance.isActive('blockquote')) chain = chain.toggleBlockquote()
      chain.setParagraph().run()
      break
    case 'h1':
    case 'h2':
    case 'h3':
    case 'h4': {
      const level = Number(name.slice(1)) as 1 | 2 | 3 | 4
      if (!insertAt && instance.isActive('heading', { level })) {
        chain.setParagraph().run()
      } else {
        if (inList) chain = chain.liftListItem(listItemType)
        chain.setHeading({ level }).run()
      }
      break
    }
    case 'bullet':
    case 'ordered':
    case 'task':
      // 标题 / 引用先回正文，否则会套成「带标题的列表项」
      if (instance.isActive('heading') || instance.isActive('blockquote')) chain = chain.setParagraph()
      if (name === 'bullet') chain.toggleBulletList().run()
      else if (name === 'ordered') chain.toggleOrderedList().run()
      else chain.toggleTaskList().run()
      break
    case 'code':
      chain.toggleCodeBlock().run()
      break
    case 'quote':
      if (instance.isActive('heading')) chain = chain.setParagraph()
      chain.toggleBlockquote().run()
      break
  }
}

function insertBlock(kind: string, target: { pos: number; size: number }) {
  const instance = editor.value
  if (!instance || instance.isDestroyed) return
  const end = target.pos + target.size
  if (kind === 'image') {
    pickImages(end)
    return
  }
  if (kind === 'divider') {
    instance
      .chain()
      .focus()
      .insertContentAt(end, [{ type: 'horizontalRule' }, { type: 'paragraph' }])
      .setTextSelection(end + 2)
      .run()
    return
  }
  if (kind === 'table') {
    instance.chain().focus().insertContentAt(end, buildTable() as JSONContent).run()
  }
  if (kind === 'highlight-block') {
    // 高亮块:插入带一个空段落的容器,光标落进内容里
    instance
      .chain()
      .focus()
      .insertContentAt(end, [
        {
          type: 'highlightBlock',
          content: [{ type: 'paragraph' }],
        },
        { type: 'paragraph' },
      ])
      .run()
    // 光标移进高亮块内容区
    const after = end + 2
    instance.commands.setTextSelection(Math.min(after, instance.state.doc.content.size))
  }
}

function buildTable(rows = 3, cols = 3) {
  const cell = (type: 'tableHeader' | 'tableCell') => ({ type, content: [{ type: 'paragraph' }] })
  const row = (type: 'tableHeader' | 'tableCell') => ({
    type: 'tableRow',
    content: Array.from({ length: cols }, () => cell(type)),
  })
  return {
    type: 'table',
    content: [row('tableHeader'), ...Array.from({ length: rows - 1 }, () => row('tableCell'))],
  }
}

function runIndent(direction: string) {
  const instance = editor.value
  if (!instance || instance.isDestroyed) return
  const commands = instance.commands as unknown as {
    indent?: () => boolean
    outdent?: () => boolean
    sinkListItem?: (type: string) => boolean
    liftListItem?: (type: string) => boolean
  }
  const inTask = instance.isActive('taskItem')
  const inList = instance.isActive('listItem') || inTask
  // 列表里用列表自己的缩进层级，普通段落 / 标题用块级 margin
  if (inList) {
    const type = inTask ? 'taskItem' : 'listItem'
    if (direction === 'more') commands.sinkListItem?.(type)
    else commands.liftListItem?.(type)
    return
  }
  if (direction === 'more') commands.indent?.()
  else commands.outdent?.()
}

/** 剪切 / 复制：把整块序列化成 HTML + 纯文本写进剪贴板 */
async function copyBlock(target: { pos: number; size: number }, cut: boolean) {
  const instance = editor.value
  if (!instance || instance.isDestroyed) return
  const { state } = instance
  const from = target.pos
  const to = Math.min(state.doc.content.size, target.pos + target.size)
  if (from >= to) return
  const slice = state.doc.slice(from, to)
  const text = state.doc.textBetween(from, to, '\n')
  try {
    const fragment = DOMSerializer.fromSchema(state.schema).serializeFragment(slice.content)
    const holder = document.createElement('div')
    holder.appendChild(fragment)
    await navigator.clipboard.write([
      new ClipboardItem({
        'text/html': new Blob([holder.innerHTML], { type: 'text/html' }),
        'text/plain': new Blob([text], { type: 'text/plain' }),
      }),
    ])
  } catch {
    try {
      await navigator.clipboard.writeText(text)
    } catch {
      return
    }
  }
  if (cut) instance.chain().focus().deleteRange({ from, to }).run()
}

// ========== 拖拽幽灵卡片 ==========
/** 拖动时源块变淡、鼠标处跟一张带阴影的块卡片（对齐飞书） */
function onDragStart(event: DragEvent) {
  const instance = editor.value
  const block = activeBlock.value
  const target = event.target as HTMLElement | null
  if (!instance || instance.isDestroyed || !block) return
  if (!target?.closest('.drag-handle')) return
  const dom = instance.view.nodeDOM(block.pos) as HTMLElement | null
  if (!dom) return

  const rect = dom.getBoundingClientRect()
  const ghost = document.createElement('div')
  ghost.className = 'block-drag-ghost note-prose'
  ghost.style.width = `${Math.min(Math.round(rect.width), 560)}px`
  ghost.appendChild(dom.cloneNode(true))
  document.body.appendChild(ghost)

  try {
    event.dataTransfer?.setDragImage(ghost, 14, Math.min(16, Math.round(rect.height / 2)))
  } catch {
    // 部分平台不支持自定义拖影，退回系统默认
  }

  const cleanup = () => {
    ghost.remove()
    document.removeEventListener('dragend', cleanup, true)
    document.removeEventListener('drop', cleanup, true)
    window.clearTimeout(timer)
  }
  document.addEventListener('dragend', cleanup, true)
  document.addEventListener('drop', cleanup, true)
  const timer = window.setTimeout(cleanup, 10000)
}

/** 阻止正文区的原生右键菜单（Tauri 里会弹系统菜单，把选区/手柄遮掉） */
function onContextMenu(event: MouseEvent) {
  event.preventDefault()
}

onMounted(() => {
  docRef.value?.addEventListener('dragstart', onDragStart, true)
  docRef.value?.addEventListener('contextmenu', onContextMenu)
  docRef.value?.addEventListener('mousedown', onDocMouseDown, true)
  docRef.value?.addEventListener('mouseup', onDocMouseUp, true)
  document.addEventListener('mousemove', onDocMouseMove, true)
  void nextTick(updateActiveHeading)
})

// ========== 图片 ==========
/** 打开系统选图；`at` 有值时插到指定位置（块手柄的插入菜单用） */
function pickImages(at: number | null = null) {
  const instance = editor.value
  if (!instance || instance.isDestroyed) return
  const input = document.createElement('input')
  input.type = 'file'
  input.accept = 'image/*'
  input.multiple = true
  input.onchange = () => {
    const files = Array.from(input.files ?? [])
    if (files.length > 0) void insertImages(files, at)
  }
  input.click()
}

function dropPosition(event: DragEvent): number | null {
  const instance = editor.value
  if (!instance || instance.isDestroyed) return null
  const coords = { left: event.clientX, top: event.clientY }
  return instance.view.posAtCoords(coords)?.pos ?? null
}

async function insertImages(files: File[], position: number | null = null) {
  const instance = editor.value
  if (!instance || instance.isDestroyed) return
  const images = files.filter(isImageFile)
  if (images.length === 0) {
    emit('log', 'warn', '仅支持插入图片')
    return
  }

  // 网页环境（demo 等）传入 uploadImages 时走浏览器实现，不走 Tauri 加密上传
  const urls: string[] = []
  const errors: string[] = []
  if (props.uploadImages) {
    try {
      const local = await props.uploadImages(images)
      urls.push(...local)
    } catch (error) {
      errors.push(error instanceof Error ? error.message : String(error))
    }
  } else {
    const result = await uploadNoteImages(images, props.defaultUploadDir)
    urls.push(...result.urls)
    errors.push(...result.errors)
    if (result.failed > 0) emit('log', 'warn', `有 ${result.failed} 张图片上传失败`)
  }
  if (destroyed || !editor.value || editor.value.isDestroyed) return
  if (errors.length > 0) {
    for (const message of errors) emit('log', 'error', `图片上传失败: ${message}`)
  }
  if (urls.length === 0) return

  const chain = editor.value.chain().focus()
  if (position != null) chain.setTextSelection(position)
  for (const url of urls) chain.setImage({ src: url })
  chain.run()

  emit('log', 'success', `已插入 ${urls.length} 张图片`)
}

// ========== 卸载 ==========
onBeforeUnmount(() => {
  destroyed = true
  docRef.value?.removeEventListener('mousedown', onDocMouseDown, true)
  docRef.value?.removeEventListener('mouseup', onDocMouseUp, true)
  document.removeEventListener('mousemove', onDocMouseMove, true)
  if (emitTimer) {
    window.clearTimeout(emitTimer)
    emitTimer = undefined
  }
  // 只有真的改过才补交：只是打开一篇老 Markdown 笔记不该顺手改写它的格式
  if (pendingSave) {
    pendingSave = false
    emit('update', currentHtml())
  }
})

// 滚动时表格手柄跟着重算
function onScroll() {
  scrollTick.value += 1
  overlayTick.value += 1
  updateActiveHeading()
}

/**
 * 当前读到的标题：正文里最后一个「顶部越过阅读线」的标题。
 * 解析真实 DOM 而不是 markdown 字符串，滚到表格、图片里也不会错位。
 * 阅读线取视口顶 + 24，让标题刚好进视野上沿就亮。
 */
const activeHeading = ref(-1)

/**
 * 光标当前「属于」第几个标题（0 起，-1 表示光标前还没有标题）。
 * 不是只判光标是否恰好落在标题节点里，而是找「光标位置之前最近的标题」——
 * 焦点在某个标题下方的正文段落里，大纲也要高亮那个标题（对齐飞书）。
 */
function headingIndexAtCursor(): number {
  const view = editor.value?.view
  if (!view) return -1
  const { from } = view.state.selection
  let index = 0
  let found = -1
  view.state.doc.descendants((node, pos) => {
    if (node.type.name !== 'heading') return
    if (from >= pos) found = index
    index += 1
  })
  return found
}

function updateActiveHeading() {
  const scroller = scrollRef.value
  const view = editor.value?.view
  const root = view?.dom
  if (!scroller || !root) return
  const headings = root.querySelectorAll<HTMLElement>('h1, h2, h3, h4')
  if (headings.length === 0) {
    if (activeHeading.value !== -1) {
      activeHeading.value = -1
      emit('activeHeading', -1)
    }
    return
  }

  // 光标在一个标题里且编辑器有焦点时，优先高亮光标所在标题（聚焦优先于滚动位置）。
  // 没有焦点（比如刚打开、或用滚动条滚动）时按滚动位置走，否则初始光标落在
  // 文档开头会被误判成「在第一个标题里」，滚动后大纲永远停在第一个标题不动。
  const cursor = view?.hasFocus?.() ? headingIndexAtCursor() : -1
  let index: number
  if (cursor >= 0) {
    index = cursor
  } else {
    // 否则按滚动位置：最后一个「顶部越过阅读线」的标题
    const line = scroller.getBoundingClientRect().top + 24
    let measured = false
    index = 0
    headings.forEach((element, i) => {
      const rect = element.getBoundingClientRect()
      // 首帧还没布局（高度为 0）时别急着算，否则所有标题都「在阅读线以上」
      if (rect.height === 0) return
      measured = true
      if (rect.top <= line) index = i
    })
    if (!measured) return
  }

  if (index === activeHeading.value) return
  activeHeading.value = index
  emit('activeHeading', index)
}
</script>

<template>
  <div class="note-editor">
    <div ref="scrollRef" class="note-editor__scroll" @scroll="onScroll">
      <div ref="docRef" class="note-editor__doc">
        <EditorContent :editor="editor" class="note-editor__content" />

        <DragHandle
          v-if="editor"
          :editor="editor"
          :nested="DRAG_HANDLE_NESTED"
          :compute-position-config="{ strategy: 'absolute' }"
          :on-node-change="onNodeChange"
        >
          <div
            v-if="activeBlock"
            class="block-handle"
            :class="{ 'is-empty': showPlus }"
            :style="{ '--block-h': `${handleBridgeHeight}px` }"
          >
            <!-- 空行：只有一个方框加号，点了直接弹插入菜单 -->
            <button
              v-if="showPlus"
              type="button"
              class="block-handle__plus"
              aria-label="插入内容"
              @mousedown.stop.prevent
              @click="toggleBlockMenu('insert', $event)"
            >
              <span v-html="ICONS.plus" />
            </button>
            <!-- 有内容的块：类型图标 + 拖拽点 -->
            <template v-else>
              <button
                type="button"
                class="block-handle__type"
                aria-label="块操作"
                @mousedown.stop.prevent
                @click="toggleBlockMenu('block', $event)"
              >
                <span class="block-handle__icon" v-html="activeBlock?.icon ?? ICONS.text" />
              </button>
              <span class="block-handle__grip" aria-hidden="true" v-html="ICONS.grip" />
            </template>
          </div>
        </DragHandle>

        <TableOverlay :editor="editor" :container="docRef" :tick="overlayTick" />
        <ImageOverlay :editor="editor" :container="docRef" :tick="overlayTick" />
      </div>
    </div>

    <ImageViewer
      v-model:open="previewOpen"
      :images="previewImages"
      :start-index="previewStart"
      @log="(level, msg) => emit('log', level, msg)"
    />

    <div v-if="showStatus !== false" class="note-editor__status">
      <span>{{ wordCount }} 字</span>
      <span class="status-dot" />
      <span>{{ editing ? '编辑中…' : '已保存' }}</span>
    </div>

    <FormatBubble
      :editor="editor"
      :tick="stateTick"
      :scroll-tick="scrollTick"
      :suppressed="blockMenu.open"
    />

    <BlockMenu
      v-if="blockMenu.open && editor"
      :mode="blockMenu.mode"
      :sections="menuSections"
      :anchor="blockMenu.anchor"
      @select="onMenuSelect"
      @close="closeBlockMenu"
    />

    <SlashMenu />
  </div>
</template>

<style scoped>
.note-editor {
  display: flex;
  flex-direction: column;
  flex: 1;
  min-height: 0;
  /* 无边框：正文区与面板同底，四周不画线 */
  background: var(--bg-primary);
}
.note-editor__scroll {
  flex: 1;
  min-height: 0;
  overflow-y: auto;
  overflow-x: hidden;
  /* 滚动条贴右边、细一点，不额外留白 */
  scrollbar-width: thin;
  scrollbar-color: var(--border-strong) transparent;
}
.note-editor__scroll::-webkit-scrollbar {
  width: 8px;
  height: 8px;
}
.note-editor__scroll::-webkit-scrollbar-track {
  background: transparent;
}
.note-editor__scroll::-webkit-scrollbar-thumb {
  background: var(--border-strong);
  border-radius: 4px;
}
.note-editor__scroll::-webkit-scrollbar-thumb:hover {
  background: var(--text-disabled);
}
.note-editor__doc {
  position: relative;
  min-height: 100%;
  /* 水平留白交给 .note-prose（见下），这样正文左侧的空白也属于可放置区域，
     拖动块时鼠标移到文字左边也能看到落点横线。
     顶部留 56px:表格作为首块时,上方要容纳手柄(top = 表顶 −34)、顶条
     (表顶 −10)与列插入小点(top = 表顶 −16),留白不足时这些浮层会被
     滚动容器顶缘裁掉(主应用里显示在页签栏底下,观感是「层级被遮挡」) */
  padding: 56px 0 72px;
}
.note-editor__content {
  min-height: 100%;
}
.note-editor__status {
  display: flex;
  align-items: center;
  gap: 8px;
  flex-shrink: 0;
  height: 28px;
  padding: 0 12px;
  font-size: 12px;
  color: var(--text-muted);
  background: var(--bg-primary);
  /* 无边框：状态条只靠留白分隔 */
}
.status-dot {
  width: 2px;
  height: 2px;
  border-radius: 50%;
  background: var(--text-disabled);
}
/* 块手柄：贴在被悬停块的左侧，右侧留一条铺满块高的隐形悬停桥 */
.block-handle {
  position: relative;
  display: flex;
  align-items: center;
  gap: 1px;
  height: 24px;
  padding: 0 1px;
  color: var(--text-muted);
  cursor: grab;
}
/* 手柄与正文之间留了 4px 缝，桥要盖过这条缝，鼠标从文字移到手柄时才不会闪没 */
.block-handle::after {
  content: '';
  position: absolute;
  top: 0;
  right: -4px;
  width: 14px;
  height: var(--block-h, 24px);
}
.block-handle:active {
  cursor: grabbing;
}
/* 空行：带方框的加号（对齐飞书）——白底圆角 + 浅灰细描边，加号在框内上下左右居中，
   hover 时描边与加号一起变蓝 */
.block-handle__plus {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  width: 24px;
  height: 24px;
  padding: 0;
  color: var(--text-secondary);
  background: var(--bg-elevated);
  border: 1px solid var(--border-color);
  border-radius: 6px;
  cursor: pointer;
  transition: color 0.12s ease, border-color 0.12s ease;
}
.block-handle__plus :deep(svg) {
  width: 15px;
  height: 15px;
  display: block;
}
.block-handle__plus:hover {
  color: var(--primary);
  border-color: var(--primary);
}
/* 有内容的块：类型图标 + 拖拽点，hover 时整组浮起一层浅底 + 细描边 */
.block-handle:not(.is-empty) {
  padding: 0 2px;
  border-radius: 7px;
  transition:
    background 0.12s ease,
    box-shadow 0.12s ease;
}
.block-handle:not(.is-empty):hover {
  background: var(--bg-elevated);
  box-shadow: 0 0 0 1px var(--border-color);
}
.block-handle__type {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  width: 22px;
  height: 22px;
  padding: 0;
  color: var(--primary);
  background: transparent;
  border: none;
  border-radius: 5px;
  cursor: pointer;
}
.block-handle__type:hover {
  background: var(--primary-soft);
}
.block-handle__icon {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  line-height: 1;
}
.block-handle__icon :deep(svg) {
  width: 15px;
  height: 15px;
  display: block;
}
.block-handle__grip {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  width: 14px;
  height: 18px;
  color: var(--text-disabled);
}
.block-handle__grip :deep(svg) {
  width: 10px;
  height: 16px;
  display: block;
}
</style>

<style>
/* 编辑区排版：EditorContent 渲染出的 DOM 不在 scoped 作用域里，统一放全局 */
.note-prose {
  min-height: 320px;
  /* 左 56px 给块手柄、右 24px 常规留白；放在 contenteditable 自己身上，
     左侧留白也算编辑器命中区域（dropcursor / 点击定位都能用） */
  padding: 0 24px 0 56px;
  font-size: 14px;
  line-height: 1.75;
  color: var(--text-primary);
  outline: none;
  word-break: break-word;
}
.note-prose > * + * {
  margin-top: 0.5em;
}
.note-prose p {
  margin: 0;
  min-height: 1.75em;
}
.note-prose h1,
.note-prose h2,
.note-prose h3,
.note-prose h4 {
  margin: 0.8em 0 0.35em;
  font-weight: 600;
  line-height: 1.4;
  color: var(--text-primary);
}
.note-prose h1 {
  font-size: 24px;
}
.note-prose h2 {
  font-size: 20px;
}
.note-prose h3 {
  font-size: 17px;
}
.note-prose h4 {
  font-size: 15px;
}
.note-prose ul,
.note-prose ol {
  margin: 0.2em 0;
  padding-left: 1.5em;
}
.note-prose li {
  margin: 0.12em 0;
}
.note-prose li > p {
  margin: 0;
}
.note-prose ul[data-type='taskList'] {
  padding-left: 0.2em;
  list-style: none;
}
.note-prose ul[data-type='taskList'] li {
  display: flex;
  align-items: flex-start;
  gap: 6px;
}
.note-prose ul[data-type='taskList'] li > label {
  margin-top: 3px;
  user-select: none;
}
.note-prose ul[data-type='taskList'] li > label input {
  width: 14px;
  height: 14px;
  margin: 0;
  accent-color: var(--primary);
  cursor: pointer;
}
.note-prose ul[data-type='taskList'] li[data-checked='true'] > div {
  color: var(--text-muted);
  text-decoration: line-through;
}
.note-prose ul[data-type='taskList'] li > div {
  flex: 1;
  min-width: 0;
}
/* 高亮块（对齐飞书 callout）：浅色底圆角容器,首列图标,内容区正常排版。
   四色对齐飞书:橙(默认)/蓝/绿/紫;点击图标循环换色 */
.note-prose [data-highlight-block] {
  display: block;
  position: relative;
  padding: 12px 14px 12px 34px;
  border-radius: 8px;
  border: 1px solid transparent;
}
/* 图标 = 容器 ::before 绝对定位在左侧留白带内(内容是多段落时不能占
   grid 单元格,否则第二段落起会被自动流放进图标列,挤成一字一行),
   左右居中于 34px 留白带(灯宽 ~15 → left ≈ 10),按 data-icon 显示
   emoji,点击循环换色 */
.note-prose [data-highlight-block]::before {
  content: '💡';
  position: absolute;
  left: 10px;
  top: 12px;
  font-size: 15px;
  line-height: 1.5;
  width: 14px;
  text-align: center;
  cursor: pointer;
  user-select: none;
}
.note-prose [data-highlight-block][data-icon='warn']::before { content: '⚠️'; }
.note-prose [data-highlight-block][data-icon='question']::before { content: '❓'; }
.note-prose [data-highlight-block][data-icon='check']::before { content: '✅'; }
.note-prose [data-highlight-block][data-icon='fire']::before { content: '🔥'; }
.note-prose [data-highlight-block][data-icon='star']::before { content: '⭐'; }
/* 内容 = grid 第二列:容器内的块级子节点自动落入第二列(grid 自动放置) */
/* 内容区里的块间距压平(容器自带 padding,内部不再叠加 margin) */
.note-prose [data-highlight-block] > * + * {
  margin-top: 0.5em;
}
.note-prose [data-highlight-block][data-color='orange'] {
  background: #fff7ed;
  border-color: #fed7aa;
}
.note-prose [data-highlight-block][data-color='blue'] {
  background: #eff6ff;
  border-color: #bfdbfe;
}
.note-prose [data-highlight-block][data-color='green'] {
  background: #f0fdf4;
  border-color: #bbf7d0;
}
.note-prose [data-highlight-block][data-color='purple'] {
  background: #faf5ff;
  border-color: #e9d5ff;
}
.note-prose [data-highlight-block] > .highlight-block__content p.is-editor-empty:first-child::before {
  content: none;
}

.note-prose blockquote {
  margin: 0.6em 0;
  padding: 2px 0 2px 12px;
  color: var(--text-secondary);
  border-left: 3px solid var(--border-strong);
}
.note-prose code {
  padding: 1px 5px;
  font-family: var(--font-mono);
  font-size: 0.92em;
  color: #b91c1c;
  background: var(--bg-tag);
  border-radius: 4px;
}
.note-prose pre {
  margin: 0.6em 0;
  padding: 12px 14px;
  overflow-x: auto;
  font-family: var(--font-mono);
  font-size: 12.5px;
  line-height: 1.6;
  color: var(--code-fg);
  background: var(--code-bg);
  border-radius: 8px;
}
.note-prose pre code {
  padding: 0;
  color: inherit;
  background: transparent;
  border-radius: 0;
}
.note-prose pre .hljs-comment,
.note-prose pre .hljs-quote {
  color: var(--code-comment);
}
.note-prose pre .hljs-keyword,
.note-prose pre .hljs-selector-tag,
.note-prose pre .hljs-literal,
.note-prose pre .hljs-type,
.note-prose pre .hljs-built_in {
  color: var(--code-keyword);
}
.note-prose pre .hljs-string,
.note-prose pre .hljs-regexp,
.note-prose pre .hljs-attribute,
.note-prose pre .hljs-addition {
  color: var(--code-string);
}
.note-prose pre .hljs-number,
.note-prose pre .hljs-symbol,
.note-prose pre .hljs-bullet {
  color: var(--code-number);
}
.note-prose pre .hljs-title,
.note-prose pre .hljs-section,
.note-prose pre .hljs-title.function_ {
  color: var(--code-title);
}
.note-prose pre .hljs-attr,
.note-prose pre .hljs-variable,
.note-prose pre .hljs-template-variable,
.note-prose pre .hljs-params {
  color: var(--code-attr);
}
.note-prose pre .hljs-emphasis {
  font-style: italic;
}
.note-prose pre .hljs-strong {
  font-weight: 600;
}
.note-prose hr {
  margin: 1em 0;
  border: none;
  border-top: 1px solid var(--border-color);
}
.note-prose a {
  color: var(--primary);
  text-decoration: none;
  cursor: pointer;
}
.note-prose a:hover {
  text-decoration: underline;
}
.note-prose img {
  max-width: 100%;
  height: auto;
  margin: 0.4em 0;
}
/* 图片对齐(data-align 由 ImageOverlay 写入,left 缺省不落属性)。
   data-align 渲染在 img 上;NodeView 链是 container > wrapper(relative) > img,
   img 铺满 wrapper,margin 要加在 container 上,用 :has 反查;
   无容器的老笔记裸 img 直接生效 */
.note-prose img[data-align='center'],
.note-prose [data-resize-container]:has(img[data-align='center']) {
  margin-inline: auto;
}
.note-prose img[data-align='right'],
.note-prose [data-resize-container]:has(img[data-align='right']) {
  margin-left: auto;
  margin-right: 0;
}
/* 官方 ResizableNodeView 外壳:容器让出宽度自适应,wrapper 相对定位放手柄。
   图片带 width 属性时官方直接把 px 写在 img 上,容器要跟随而不是撑满整行 */
.note-prose [data-resize-container] {
  max-width: 100%;
}
.note-prose [data-resize-container][data-node='image'] {
  display: block;
  width: fit-content;
}
/* 图片在 wrapper 里 display:inline 时底部留 baseline 空隙,wrapper 随之变高,
   四角把手(锚 wrapper)与图片边缘脱节——块级化 + 上下 margin 归零(块间空隙
   由容器的 margin-block 提供),把手圆心才能正对图片角 */
.note-prose [data-resize-wrapper] img {
  display: block;
  margin-block: 0;
}
.note-prose [data-resize-container][data-node='image'] {
  margin-block: 0.4em;
}
.note-prose [data-resize-wrapper] {
  line-height: 0;
}
/* 四角缩放把手:默认是 0 尺寸的透明 div,补上品牌蓝圆点与抓取光标。
   官方把手锚在 wrapper 四角(top:0 / bottom:0 …),盒子整体落在图片内侧;
   用 translate 外拉半个身位,让【圆心】正对图片角点(飞书同款,一半压在图外)。
   transform 不影响 mousedown 命中(浏览器按视觉盒命中) */
.note-prose [data-resize-handle] {
  width: 12px;
  height: 12px;
  background: var(--bg-primary);
  border: 1.5px solid var(--primary);
  border-radius: 50%;
  cursor: nwse-resize;
  z-index: 5;
  opacity: 0;
  transition: opacity 0.12s ease;
}
.note-prose [data-resize-handle='top-left'] {
  transform: translate(-50%, -50%);
}
.note-prose [data-resize-handle='top-right'] {
  transform: translate(50%, -50%);
}
.note-prose [data-resize-handle='bottom-left'] {
  transform: translate(-50%, 50%);
}
.note-prose [data-resize-handle='bottom-right'] {
  transform: translate(50%, 50%);
}
.note-prose [data-resize-container]:hover [data-resize-handle],
.note-prose [data-resize-container].is-img-selected [data-resize-handle] {
  opacity: 1;
}
.note-prose [data-resize-handle='top-right'],
.note-prose [data-resize-handle='bottom-left'] {
  cursor: nesw-resize;
}
.note-prose [data-resize-handle]:hover {
  background: var(--primary-soft);
}
/* 三态边框(对齐飞书):
   hover = 品牌蓝 45% 框;点击选中 = 品牌蓝 2px 直角框 + 放大镜光标(再单击进预览)。
   outline 会跟随元素的 border-radius,这里不加 radius,飞书是直角框。
   选中规则多补一个 [data-node] 把特异性提到与 hover 相同,靠源码顺序覆盖 */
.note-prose [data-resize-container][data-node='image']:hover img {
  outline: 1.5px solid color-mix(in srgb, var(--primary) 45%, transparent);
  outline-offset: 2px;
}
.note-prose [data-resize-container][data-node='image'].is-img-selected img {
  outline: 2px solid var(--primary);
  outline-offset: 2px;
  cursor: zoom-in;
}
/* 点击图片时浏览器会给 LI→img 生成原生 Range,::selection 蓝底会盖在正文文字上
   (PM 的 NodeSelection 与它并存);图片自己不参与文字选区 */
.note-prose [data-resize-container][data-node='image']::selection {
  background: transparent;
}
.note-prose [data-resize-container][data-node='image'] *::selection {
  background: transparent;
}
.note-prose mark {
  padding: 0 2px;
  border-radius: 3px;
}
/* 表格：飞书式的细边框、表头浅底、列宽拖拽手柄 */
.note-prose .tableWrapper {
  margin: 0.6em 0;
  overflow-x: auto;
}
.note-prose table {
  /* 不强制 width:100% 撑满：表格按列宽（colgroup）自适应，四周的 + 按钮才点得到。
     保留 table-layout:fixed 是列宽拖拽（column-resize）必需的 */
  width: auto;
  border-collapse: collapse;
  table-layout: fixed;
}
.note-prose th,
.note-prose td {
  position: relative;
  min-width: 64px;
  padding: 6px 10px;
  vertical-align: top;
  text-align: left;
  border: 1px solid var(--border-color);
  word-break: break-word;
}
.note-prose th {
  font-weight: 600;
  background: var(--bg-secondary);
}
.note-prose .selectedCell::after {
  content: '';
  position: absolute;
  inset: 0;
  background: rgba(37, 99, 235, 0.08);
  pointer-events: none;
}
/* 原生 columnResizing 的列宽拖拽把手：官方插件在单元格右缘渲染 5px 宽的
   .column-resize-handle（Decoration.widget），保持官方几何不做改造——
   只给它加深色底以便看见。悬停边界时官方插件把 resize-cursor 类挂在
   ProseMirror 根元素上,光标要让整个表格区域继承(col-resize) */
.note-prose .column-resize-handle {
  background: transparent;
}
.note-prose.resize-cursor,
.note-prose.resize-cursor * {
  cursor: col-resize;
}
/* 占位提示：只在顶层空块显示，表格单元格里一律不显示
   （空表每个格子都飘一句提示太吵；扩展层也会过滤，这里做兜底） */
.note-prose p.is-editor-empty:first-child::before,
.note-prose .is-empty::before {
  content: attr(data-placeholder);
  float: left;
  height: 0;
  color: var(--text-disabled);
  pointer-events: none;
}
.note-prose th .is-empty::before,
.note-prose td .is-empty::before {
  content: none;
}
/* 拖拽中的块高亮（DragHandle 自己会把拖拽中的手柄设成 pointer-events: none，
   这样鼠标停在被拖手柄原来的位置也能收到 dragover） */
.ProseMirror-gapcursor::after {
  border-top-color: var(--text-primary);
}
.drag-handle[data-dragging='true'] {
  opacity: 0.6;
}
/* 手柄贴在被悬停块左侧：DragHandle 用 Floating UI 的 `left-start`，元素右沿本来就落在
   块的左边界（= 正文文字左沿）上，再左移 4px 留一条呼吸缝，免得压住「章丹」这类首字。
   策略用 absolute（相对 .note-editor__doc 定位）：大纲列展开/收起把正文区往右推时，
   手柄跟着正文区一起移动，不会像 fixed 那样停在旧视口坐标上与大纲列/汉堡菜单重叠。 */
.drag-handle {
  position: absolute;
  margin-left: -4px;
}
/* 拖拽排序时跟手的块卡片：setDragImage 的对象画在视口外，
   白底 + 圆角 + 阴影，和飞书拖动时的浮起卡片一致 */
.block-drag-ghost {
  position: fixed;
  top: 0;
  left: -3000px;
  min-height: 0;
  padding: 6px 12px;
  overflow: hidden;
  background: var(--bg-elevated);
  border-radius: 8px;
  box-shadow: 0 12px 32px rgba(15, 23, 42, 0.18);
  pointer-events: none;
}
.block-drag-ghost > * {
  margin-top: 0 !important;
  margin-bottom: 0 !important;
}
</style>
