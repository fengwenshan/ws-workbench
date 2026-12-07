<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, watch } from 'vue'
import {
  DeleteColumnOutlined,
  DeleteOutlined,
  DeleteRowOutlined,
  TableOutlined,
} from '@ant-design/icons-vue'
import type { Editor } from '@tiptap/vue-3'
import { CellSelection, TableMap } from '@tiptap/pm/tables'
import { NodeSelection, TextSelection } from '@tiptap/pm/state'
import { DOMSerializer } from '@tiptap/pm/model'
// prosemirror-tables 自带一份 prosemirror-model 类型，与 @tiptap/pm/model 的 Node 声明路径不同、
// 类型不兼容（运行时是同一个对象）。列宽拖拽只读 attrs / firstChild，这里用宽松类型避免声明冲突。
type TablePMNode = any

/**
 * 表格块的浮层交互（对齐飞书）。
 *
 * 悬停单元格出现三层 UI：
 * - 顶条：表格上方 10px，按列分段，悬停加深、点击选中整列；
 * - 左条：表格左侧 10px，按行分段，悬停加深、点击选中整行；
 * - 左上角手柄：表格 icon + 拖拽点，点击弹表格菜单（标题行/标题列/均分列宽/删除），
 *   手柄下方的 + 用来在末尾追加行。
 *
 * 边界小点：每条列边界（含最左/最右）上方、每条行边界（含表底）左方有 3px 灰点，
 * 悬停变蓝色 + 圆按钮并显示 2px 插入预览线，点击在边界处插入列/行。
 *
 * 列宽拖拽：每条列边界（除最左）是 14px 拖拽热区，悬停显示蓝竖线，拖动实时改列宽。
 * 最左边界不可拖（飞书同款限制），只有插入小点。
 *
 * 坐标系：浮层挂在内容容器（`container`，position: relative）里，
 * 用 getBoundingClientRect 的差值换算，容器滚动时由父级重新触发 refresh()。
 */
const props = defineProps<{
  editor: Editor | null
  container: HTMLElement | null
  /** 父级每次 transaction / 滚动时递增，用来重算位置 */
  tick: number
}>()

/** 一次表格悬停的完整几何快照 */
interface TableGeom {
  /** 表格元素，滚动 / 刷新后重新量位置用 */
  el: HTMLTableElement
  /** 表格里第一个单元格的文档位置，执行命令前先 setTextSelection 到它 */
  cellPos: number
  left: number
  top: number
  width: number
  height: number
  /** 各列右边界相对 container 的 x（含最左边界 0 号位），长度 = 列数 + 1 */
  colBounds: number[]
  /** 各行下边界相对 container 的 y（含表格顶边 0 号位），长度 = 行数 + 1 */
  rowBounds: number[]
}

interface HoverState {
  geom: TableGeom
}

/** 被点选的列 / 行（CellSelection 高亮 + 浮动工具栏） */
interface SelectionState {
  kind: 'col' | 'row'
  index: number
  /** 选中区域矩形（相对 container），渲染蓝底用 */
  rect: { left: number; top: number; width: number; height: number }
}

type MenuKind = 'table'

const hover = ref<HoverState | null>(null)
const selection = ref<SelectionState | null>(null)
const menu = ref<{ kind: MenuKind; left: number; top: number; headerRow: boolean; headerCol: boolean } | null>(null)

/**
 * 小点悬停：只记 kind + 边界序号，位置渲染时从 geom 现算。
 * 悬停态由小点的定位 wrapper 托管（dot / 蓝圆 + / tooltip 都在 wrapper 内），
 * wrapper 的 mouseenter / mouseleave 不会因内部元素挂载卸载而抖动。
 */
/** 小点悬停：kind + 边界序号 + 来源。colIndex 取 0..cols（0 = 最左插列，cols = 最右插列）；rowIndex 同理。
 *  source 'dot' = 鼠标直接悬停在小点上（wrapper 内蓝圆显示）；
 *  source 'edge' = 悬停单元格边缘联动（蓝圆显示在左条外的 is-edge 按钮，wrapper 蓝圆不显示） */
const dotHover = ref<{ kind: 'col' | 'row'; index: number; source: 'dot' | 'edge' } | null>(null)

const visible = computed(() => hover.value !== null)

// ========== 几何计算 ==========

function toLocal(rect: DOMRect) {
  const base = props.container?.getBoundingClientRect()
  if (!base) return { left: rect.left, top: rect.top, width: rect.width, height: rect.height }
  return {
    left: rect.left - base.left,
    top: rect.top - base.top,
    width: rect.width,
    height: rect.height,
  }
}

/** 手柄 / 小点 / 预览线贴近容器左缘时的防裁剪 clamp（表格被滚动容器裁剪时仍留在可视区） */
function clampLeft(value: number): number {
  return Math.max(2, value)
}

/** 手柄 y 防裁剪:表格贴内容顶时 top-34 会算出负值,浮层被滚动容器顶缘裁掉
    (主应用里笔记上方是页签栏,负值部分显示在页签栏底下,观感是「被遮挡」)。
    钳到容器顶(0),手柄完整可见,压住表格顶缘是可接受折中 */
function clampTop(value: number): number {
  return Math.max(0, value)
}

/**
 * 小点 wrapper 被 clamp 到左缘时，tooltip 改为左对齐（left 0 + 去掉 translateX），
 * 否则 translateX(-50%) 会让 tooltip 溢出容器左缘被裁掉一半。
 */
function dotTooltipStyle(kind: 'col' | 'row', index: number): { left: string; transform: string } | undefined {
  const current = hover.value
  if (!current) return undefined
  const raw = kind === 'col' ? current.geom.colBounds[index] : current.geom.left - 16
  return raw < 2 ? { left: '0px', transform: 'none' } : undefined
}

/** 量出表格完整几何：边界 x/y 全部相对 container；cellPos 在测量时现算，保证不陈旧 */
function measureTable(tableEl: HTMLTableElement): TableGeom | null {
  const editor = props.editor
  if (!editor) return null
  const base = props.container?.getBoundingClientRect()
  if (!base) return null
  const rect = toLocal(tableEl.getBoundingClientRect())

  // cellPos 现算：文档在表上方增删后，旧位置会落到表外（resolve 出别的表格），
  // 命令就会无声失效或误伤；取不到（DOM 与 doc 短暂不同步）时整体放弃，调用方走 hide()
  let cellPos = 0
  try {
    cellPos = editor.view.posAtDOM(tableEl.querySelector('td, th'), 0)
  } catch {
    return null
  }

  // 列边界:直接用【首行单元格矩形右缘】累加。colgroup 的 col 宽度不含
  // border-collapse 边框,列数多时累计差 3~4px,最右边界与表格真实边框
  // 错开半格 —— 预览线画在边框旁形成「两根竖线」;单元格矩形是浏览器
  // 最终布局的真相,天然含边框,任何状态下都不会漂移
  const colBounds: number[] = [rect.left]
  const row = tableEl.querySelector('tr')
  if (!row) return null
  let acc = 0
  for (const cell of Array.from(row.children) as HTMLElement[]) {
    acc += cell.getBoundingClientRect().width
    colBounds.push(rect.left + acc)
  }
  if (colBounds.length < 2) return null

  // 行边界：逐行 tr 量 bottom
  const rowBounds: number[] = [rect.top]
  const rows = Array.from(tableEl.querySelectorAll('tr'))
  if (rows.length === 0) return null
  for (const tr of rows) {
    rowBounds.push(tr.getBoundingClientRect().bottom - base.top)
  }

  return { el: tableEl, cellPos, left: rect.left, top: rect.top, width: rect.width, height: rect.height, colBounds, rowBounds }
}

function showForCell(cell: HTMLElement) {
  if (!props.editor) return
  const tableEl = cell.closest('table') as HTMLTableElement | null
  if (!tableEl) return
  const geom = measureTable(tableEl)
  if (!geom) return
  hover.value = { geom }
  if (menu.value) menu.value = null
}

function hide() {
  hover.value = null
  menu.value = null
  dotHover.value = null
  // 选中的列/行不随 hover 消失：飞书是点外部或 Esc 才清
}

/** 输入 / 滚动之后同一个单元格的位置会变，重新量已经悬停的那张表 */
function refresh() {
  const current = hover.value
  if (!current) return
  if (!current.geom.el.isConnected) {
    hide()
    return
  }
  const geom = measureTable(current.geom.el)
  if (!geom) {
    hide()
    return
  }
  hover.value = { geom }
  // 选中区域跟着表重算
  if (selection.value) {
    const rect = computeSelectionRect(selection.value.kind, selection.value.index, geom)
    if (rect) selection.value = { ...selection.value, rect }
    else selection.value = null
  }
}

// ========== 选中列 / 行 ==========

function findTableNode(cellPos: number): { node: TablePMNode; start: number } | null {
  const editor = props.editor
  if (!editor) return null
  const $pos = editor.state.doc.resolve(cellPos)
  for (let depth = $pos.depth; depth > 0; depth -= 1) {
    const node = $pos.node(depth)
    if (node.type.name === 'table') {
      return { node, start: $pos.start(depth) }
    }
  }
  return null
}

/** 第 col 列 / 第 row 行的 CellSelection 起止格（文档位置）；找不到所属表格返回 null */
function bandCellRange(kind: 'col' | 'row', index: number, cellPos: number): { anchor: number; head: number } | null {
  const editor = props.editor
  if (!editor) return null
  const found = findTableNode(cellPos)
  if (!found) return null
  const map = TableMap.get(found.node)

  let anchorIdx: number
  let headIdx: number
  if (kind === 'col') {
    const col = Math.min(index, map.width - 1)
    anchorIdx = col // 第一行该列
    headIdx = (map.height - 1) * map.width + col // 最后一行该列
  } else {
    const row = Math.min(index, map.height - 1)
    anchorIdx = row * map.width // 该行第一列
    headIdx = row * map.width + map.width - 1 // 该行最后一列
  }
  return { anchor: found.start + map.map[anchorIdx], head: found.start + map.map[headIdx] }
}

/** 选中第 col 列 / 第 row 行：起止格的文档位置 + 覆盖矩形 */
function selectBand(kind: 'col' | 'row', index: number) {
  const editor = props.editor
  const current = hover.value
  if (!editor || !current) return
  const range = bandCellRange(kind, index, current.geom.cellPos)
  if (!range) return
  editor.view.dispatch(editor.state.tr.setSelection(CellSelection.create(editor.state.doc, range.anchor, range.head)))

  // 边界缺失时保留旧 rect（measureTable 已保证边界齐全，这里只是防御）
  const rect = computeSelectionRect(kind, index, current.geom)
  if (!rect) return
  selection.value = { kind, index, rect }
  menu.value = null
}

function computeSelectionRect(kind: 'col' | 'row', index: number, geom: TableGeom) {
  if (kind === 'col') {
    const left = geom.colBounds[index]
    const right = geom.colBounds[index + 1]
    if (left == null || right == null) return null
    return { left, top: geom.top, width: right - left, height: geom.height }
  }
  const top = geom.rowBounds[index]
  const bottom = geom.rowBounds[index + 1]
  if (top == null || bottom == null) return null
  return { left: geom.left, top, width: geom.width, height: bottom - top }
}

function clearSelection() {
  selection.value = null
}

// ========== 左上角手柄与菜单 ==========

function openTableMenu(event: MouseEvent) {
  const editor = props.editor
  const current = hover.value
  if (!editor || !current) return
  // 点手柄 = 全表选中（飞书同款）
  const found = findTableNode(current.geom.cellPos)
  if (found) {
    const map = TableMap.get(found.node)
    const anchor = found.start + map.map[0]
    const head = found.start + map.map[map.map.length - 1]
    editor.view.dispatch(editor.state.tr.setSelection(CellSelection.create(editor.state.doc, anchor, head)))
  }
  const base = props.container?.getBoundingClientRect()
  if (!base) return
  // 表头开关是打开瞬间的快照：键盘事务下 computed 读不到最新 doc，
  // 且命令跑完事务变化也不会反过来重算快照态
  menu.value = {
    kind: 'table',
    left: event.clientX - base.left + 6,
    top: event.clientY - base.top + 6,
    headerRow: found ? isHeaderRowOn(editor, found) : false,
    headerCol: found ? isHeaderColOn(editor, found) : false,
  }
}

function closeMenu() {
  menu.value = null
}

// ========== 整表拖动 ==========
/**
 * 左上角手柄支持按住整表拖动（对齐飞书），复用 ProseMirror 原生 drop 流程：
 * dragstart 时把表格 slice + NodeSelection 交给 `view.dragging`，落点删除原位、
 * 插入表格、重新选中的全套逻辑由 PM 的 handleDrop 完成（与块手柄拖拽一致）。
 *
 * 手柄 DOM 在 `editor.view.dom` 之外，PM 的原生 dragstart 处理器不会接管这个事件，
 * 所以必须自己构造 `view.dragging`——这也是 Tiptap 官方 DragHandle 的做法。
 * `node` 传 NodeSelection：drop 时 `node.replace(tr)` 才会删除原位（只给 slice 会
 * 走 `tr.deleteSelection()`，删的是拖动前设置的选区而非表格本身）。
 */
function onHandleDragStart(event: DragEvent) {
  const editor = props.editor
  const current = hover.value
  if (!editor || !current || !event.dataTransfer) return
  const found = findTableNode(current.geom.cellPos)
  if (!found) return

  const from = found.start - 1
  const to = from + found.node.nodeSize
  const slice = editor.state.doc.slice(from, to)
  const selection = NodeSelection.create(editor.state.doc, from)
  // 拖影 / 淡化都用源表 DOM：drop（移动）会重建 DOM，清理闭包直接持有该元素
  const tableEl = current.geom.el

  // 全表选中（与点击手柄一致），drop 后表格保持选中状态
  editor.view.dispatch(editor.state.tr.setSelection(selection))
  // 源表淡出（placeholder 语义）
  tableEl.classList.add('is-dragging')

  // 拖影：克隆表格 DOM 放视口外，setDragImage 用它，松手/落点后清理。
  // 列宽由 colgroup 决定，克隆体需要同样的宽度才不挤变形
  const ghost = document.createElement('div')
  ghost.className = 'table-drag-ghost'
  const ghostTable = tableEl.cloneNode(true) as HTMLTableElement
  ghostTable.style.width = `${tableEl.getBoundingClientRect().width}px`
  ghost.appendChild(ghostTable)
  document.body.appendChild(ghost)
  try {
    event.dataTransfer.setDragImage(ghost, 20, 12)
  } catch {
    // 部分平台不支持自定义拖影，退回系统默认
  }
  // 部分 WebView 在 dataTransfer 全空时会取消拖拽，塞一条无害文本保底；
  // PM 的 drop 处理优先读 view.dragging.slice，这条内容不会被真正使用
  event.dataTransfer.setData('text/plain', ' ')
  // PM 用 Alt（Windows 为 Ctrl）区分复制；不按就是移动（slice + move 一起给）
  const copyModifier = navigator.platform.includes('Mac') ? event.altKey : event.ctrlKey
  const dragging = {
    slice,
    move: !copyModifier,
    node: selection,
  } as typeof editor.view.dragging
  editor.view.dragging = dragging
  event.dataTransfer.effectAllowed = copyModifier ? 'copy' : 'move'

  // drop / dragend 的清理兜底：drop 落在编辑器内时由 PM 自己消费（handleDrop
  // 用 view.dragging 完成移动并在 finally 里清掉 dragging），这里不能提前清——
  // 否则 PM 拿不到拖拽数据，会退回「解析剪贴板文本」导致拖动无效。
  // PM 消费完之后的残余（拖影 / 监听器）用 setTimeout(0) 延后一拍再摘：
  // 那时 dragging 已被 PM 置空，cleanup 的守卫不成立，不会动文档选区。
  // 拖拽被取消（Esc / dragend 无 drop）或落在编辑器外则立刻清理：PM 的清理
  // 只挂在 view.dom 上（手柄不在其中），不清会残留全表 NodeSelection，
  // 接下来按 Delete / Backspace 会把整张表删掉
  let done = false
  const cleanup = () => {
    if (done) return
    done = true
    ghost.remove()
    tableEl.classList.remove('is-dragging')
    const state = editor.view.state
    // 情况一：拖拽没被 PM 消费（Esc 取消 / 落在编辑器外）——清掉 dragging 并复位选区
    if (editor.view.dragging === dragging) {
      editor.view.dragging = null
      try {
        const tr = state.tr.setSelection(TextSelection.near(state.doc.resolve(from), 1))
        editor.view.dispatch(tr)
      } catch {
        // 文档已变化导致原位失效时保持现状，仅清拖拽态
      }
    } else {
      // 情况二：PM 已消费 drop。若全表选区还停在原位（拖回表格自身的 no-op），
      // 收拢成普通光标——残留 NodeSelection 时按 Delete 会误删整表；
      // 真正移动过的表格选区在新位置（≠ from），不受影响
      const sel = state.selection
      if (sel instanceof NodeSelection && sel.from === from) {
        try {
          const tr = state.tr.setSelection(TextSelection.near(state.doc.resolve(from), 1))
          editor.view.dispatch(tr)
        } catch {
          // 同上，原位失效时保持现状
        }
      }
    }
    document.removeEventListener('dragend', cleanup, true)
    document.removeEventListener('drop', onDocDrop, true)
  }
  const onDocDrop = (e: DragEvent) => {
    // 落点在编辑器内 → PM 同步消费，延后一拍只清残余
    if (e.target instanceof Node && editor.view.dom.contains(e.target)) {
      window.setTimeout(cleanup, 0)
      return
    }
    cleanup()
  }
  document.addEventListener('dragend', cleanup, true)
  document.addEventListener('drop', onDocDrop, true)
}

/** 拖动经过时把源表格淡出（placeholder 语义），松手恢复（兜底，主清理在 dragstart 闭包） */
function onHandleDragEnd() {
  document.querySelectorAll('.note-prose .is-dragging').forEach((el) => el.classList.remove('is-dragging'))
}

/** 首行每个格子都是 tableHeader 才算「标题行」开着 */
function isHeaderRowOn(editor: Editor, found: { node: TablePMNode }): boolean {
  const map = TableMap.get(found.node)
  const headerType = editor.state.schema.nodes.tableHeader
  for (let col = 0; col < map.width; col += 1) {
    const cell = found.node.nodeAt(map.map[col])
    if (!cell || cell.type !== headerType) return false
  }
  return true
}

/** 首列每个格子都是 tableHeader 才算「标题列」开着 */
function isHeaderColOn(editor: Editor, found: { node: TablePMNode }): boolean {
  const map = TableMap.get(found.node)
  const headerType = editor.state.schema.nodes.tableHeader
  for (let row = 0; row < map.height; row += 1) {
    const cell = found.node.nodeAt(map.map[row * map.width])
    if (!cell || cell.type !== headerType) return false
  }
  return true
}

type Action = 'headerRow' | 'headerCol' | 'distribute' | 'deleteTable' | 'alignLeft' | 'alignCenter' | 'alignRight' | 'deleteCol' | 'deleteRow'

function run(action: Action) {
  const editor = props.editor
  const current = hover.value
  if (!editor || !current) return
  // 有列 / 行选中时，先恢复对应的 CellSelection，再构造命令链：
  // 否则下面的 setTextSelection(cellPos) 会把它覆盖成悬停格所在行列，删错目标。
  if (selection.value) {
    const range = bandCellRange(selection.value.kind, selection.value.index, current.geom.cellPos)
    if (range) {
      editor.view.dispatch(editor.state.tr.setSelection(CellSelection.create(editor.state.doc, range.anchor, range.head)))
    }
  }
  // 先 dispatch 再 chain()，命令链才能拿到恢复选中后的新 state
  const chain = selection.value
    ? editor.chain().focus()
    : editor.chain().focus().setTextSelection(current.geom.cellPos)
  switch (action) {
    case 'headerRow':
      chain.toggleHeaderRow().run()
      break
    case 'headerCol':
      chain.toggleHeaderColumn().run()
      break
    case 'distribute':
      distributeColumns()
      break
    case 'deleteTable':
      chain.deleteTable().run()
      hide()
      clearSelection()
      return
    case 'alignLeft':
      chain.setTextAlign('left').run()
      break
    case 'alignCenter':
      chain.setTextAlign('center').run()
      break
    case 'alignRight':
      chain.setTextAlign('right').run()
      break
    case 'deleteCol':
      chain.deleteColumn().run()
      break
    case 'deleteRow':
      chain.deleteRow().run()
      break
  }
  closeMenu()
  clearSelection()
  // 命令后表格结构变了，延迟一帧重新量一次
  requestAnimationFrame(() => refresh())
}

/** 均分列宽：总宽按列数平分，写入每格 colwidth（含跨列展开），一次 transaction */
function distributeColumns() {
  const editor = props.editor
  const current = hover.value
  if (!editor || !current) return
  const found = findTableNode(current.geom.cellPos)
  if (!found) return
  const { node: tableNode, start: tableStart } = found
  const map = TableMap.get(tableNode)
  const totalWidth = current.geom.colBounds[current.geom.colBounds.length - 1] - current.geom.colBounds[0]
  if (map.width === 0 || totalWidth <= 0) return
  const each = Math.max(24, Math.floor(totalWidth / map.width))

  const tr = editor.state.tr
  for (let row = 0; row < map.height; row += 1) {
    for (let col = 0; col < map.width; col += 1) {
      const mapIndex = row * map.width + col
      // 跳过因 rowspan 与上一行重复的同一单元格
      if (row && map.map[mapIndex] === map.map[mapIndex - map.width]) continue
      // 跳过因 colspan 已被左侧覆盖的单元格（colCount 判断）
      const pos = map.map[mapIndex]
      const cellNode = tableNode.nodeAt(pos)
      if (!cellNode) continue
      const colCount = map.colCount(pos)
      if (colCount < col) continue
      const attrs = cellNode.attrs
      const colwidth = attrs.colwidth ? attrs.colwidth.slice() : new Array(attrs.colspan).fill(each)
      // 跨列的单元格：每段分到 each
      for (let j = 0; j < attrs.colspan; j += 1) colwidth[j] = each
      if (attrs.colwidth && attrs.colwidth.every((w: number) => w === each)) continue
      tr.setNodeMarkup(tableStart + pos, null, { ...attrs, colwidth })
    }
  }
  if (tr.docChanged) editor.view.dispatch(tr)
}

// ========== 边界小点：插入列 / 行 ==========

/** 点边界小点：边界 index（col: 0=表左插到最前, 1..cols-1=第 index-1 列后插, cols=表右末列后插；row 同理） */
function insertAtDot(kind: 'col' | 'row', index: number) {
  const editor = props.editor
  const current = hover.value
  if (!editor || !current) return
  const found = findTableNode(current.geom.cellPos)
  if (!found) return
  const map = TableMap.get(found.node)
  // 插入完成后把光标落到【新插入的列 / 行】的首格文本上：
  // 不留 CellSelection（蓝底选中 + 格式气泡会跟着弹出，用户感知是「选错了」）
  const placeCursorInNewBand = (isColInsert: boolean, at: number) => {
    try {
      // found.start 指向 table 内容开头（第一个 tableRow），
      // nodeAt(start-1) 才是 table 节点本身
      const tableNow = editor.state.doc.nodeAt(found.start - 1)
      if (!tableNow || tableNow.type.name !== 'table') return
      const nextMap = TableMap.get(tableNow)
      const bandCount = isColInsert ? nextMap.width : nextMap.height
      // 新列 / 行的位置 = at 处插入后落在 at + (边界 index 之后则 +1)
      const bandIdx = Math.min(at + (index === 0 ? 0 : 1), bandCount - 1)
      const cellMapIdx = isColInsert ? bandIdx : bandIdx * nextMap.width
      const cellPos = found.start + nextMap.map[cellMapIdx]
      // cellPos+1 是 cell 内段落边界，直接定位会被解析成「cell 元素选区」
      // （anchorNode 落在 td 上，蓝底清不掉）；near() 才会落进段落文本里
      const tr = editor.state.tr.setSelection(
        TextSelection.near(editor.state.doc.resolve(cellPos + 1), 1),
      )
      editor.view.dispatch(tr)
      editor.commands.focus()
    } catch (err) {
      // 文档结构在插入后短暂未同步时静默跳过光标定位（选区仍为空，无副作用）
      console.error('[table-overlay] placeCursorInNewBand failed:', err)
    }
  }
  if (kind === 'col') {
    // 边界 index：0 = 表左 → 在第 0 列前插；1..cols-1 = 第 index-1 列右边界 → 在第 index-1 列后插；cols = 表右 → 末列后插
    const targetCol = index === 0 ? 0 : Math.min(index - 1, map.width - 1)
    const mapIndex = targetCol
    const pos = found.start + map.map[mapIndex]
    editor.view.dispatch(editor.state.tr.setSelection(CellSelection.create(editor.state.doc, pos, pos)))
    if (index === 0) editor.chain().focus().addColumnBefore().run()
    else editor.chain().focus().addColumnAfter().run()
    placeCursorInNewBand(true, targetCol)
  } else {
    // 行边界 index：0 = 表顶 → 在第 0 行前插；1..rows-1 = 第 index-1 行下边界 → 在其后插；rows = 表底 → 末行后插
    const targetRow = index === 0 ? 0 : Math.min(index - 1, map.height - 1)
    const mapIndex = targetRow * map.width
    const pos = found.start + map.map[mapIndex]
    editor.view.dispatch(editor.state.tr.setSelection(CellSelection.create(editor.state.doc, pos, pos)))
    if (index === 0) editor.chain().focus().addRowBefore().run()
    else editor.chain().focus().addRowAfter().run()
    placeCursorInNewBand(false, targetRow)
  }
  requestAnimationFrame(() => refresh())
}

/** 小点悬停回调：wrapper 进出时记录 / 清除，蓝圆与 tooltip 由 wrapper hover 控制显隐 */
function hoverDot(kind: 'col' | 'row', index: number) {
  dotHover.value = { kind, index, source: 'dot' }
}

function leaveDot() {
  dotHover.value = null
}



// ========== 事件分发 ==========

function onMouseMove(event: MouseEvent) {
  const editor = props.editor
  if (!editor) return
  const target = event.target
  if (!(target instanceof Element)) return
  // 鼠标移到浮层自己的元素（手柄 / 菜单 / 小点 / 工具栏）上时保持现状
  if (rootRef.value?.contains(target)) return
  if (!editor.view.dom.contains(target)) {
    if (menu.value || selection.value) return
    hide()
    return
  }
  const cell = target.closest('td, th') as HTMLElement | null
  if (!cell) {
    // 鼠标在表格内的【边界线 / wrapper 空隙】上（border-collapse 的共享边框
    // hit-test 落到 tableWrapper 或 TABLE 自身，落不到 td）→ 用表格建立/复用
    // 悬停几何，继续走边界提示判定（飞书：悬停横线亮行、悬停竖线亮列）。
    // 注意不能用 querySelector('table')——鼠标在正文任意空白处时 target 是
    // prose 根,querySelector 会命中表格导致浮层永不隐藏;只认 target 自身
    // 是 table,或 target 在表格 DOM 子树内
    const wrappedTable = target instanceof Element
      ? (target.matches('table') ? (target as HTMLTableElement) : target.closest('table'))
      : null
    if (wrappedTable) {
      if (!hover.value || hover.value.geom.el !== wrappedTable) {
        showForCell(wrappedTable.querySelector('td, th') as HTMLElement)
        if (!hover.value) return
      }
      updateEdgeHint(event, hover.value.geom.el)
      return
    }
    if (menu.value || selection.value) return
    hide()
    return
  }
  // 换了表格才整体重算；同一表格内只需保证 geom 还在。
  // 换表时旧表格的列 / 行选中对新表已无意义，先清掉再重建悬停
  if (!hover.value || hover.value.geom.el !== cell.closest('table')) {
    clearSelection()
    showForCell(cell)
  } else {
    // 同表悬停也要重算几何（文档 / 滚动变化后 cellPos 与边界都可能陈旧）
    const geom = measureTable(hover.value.geom.el)
    if (!geom) {
      hide()
      return
    }
    hover.value = { geom }
    if (selection.value) {
      const rect = computeSelectionRect(selection.value.kind, selection.value.index, geom)
      if (rect) selection.value = { ...selection.value, rect }
      else selection.value = null
    }
  }
  // 悬停单元格边缘联动插入提示（对齐飞书）：鼠标贴近单元格左缘时该行边界的
  // 插入行 + 变蓝显示，贴近顶缘时该列边界的插入列 + 变蓝显示，不用精确对准小点
  updateEdgeHint(event, cell)
}

/** 边缘检测（对齐飞书）：三级判定——
 *  1. 鼠标贴近【行边界横线】（上下 8px）→ 行插入提示（横线预览）；
 *  2. 鼠标贴近【列边界竖线】（左右 8px）→ 列插入提示（竖线预览）；
 *  3. 鼠标在单元格【左缘 1/3 宽度】内 → 该格所在行的行插入提示（悬停左边就能
 *     看到行 +，不用精确对准小点）。判据是「到哪条边界更近」，避免悬停横线误亮列线 */
function updateEdgeHint(event: MouseEvent, cell: HTMLElement) {
  const current = hover.value
  if (!current) return
  const editor = props.editor
  if (!editor) return
  const geom = current.geom
  // geom 的边界是 container 相对坐标，鼠标坐标要先转换到同一坐标系
  const base = props.container?.getBoundingClientRect()
  if (!base) return
  const px = event.clientX - base.left
  const py = event.clientY - base.top

  // 最近行边界：遍历所有行边界取垂直距离最小者
  let nearestRowIdx = -1
  let nearestRowDist = Number.POSITIVE_INFINITY
  for (let i = 0; i < geom.rowBounds.length; i += 1) {
    const d = Math.abs(py - geom.rowBounds[i])
    if (d < nearestRowDist) {
      nearestRowDist = d
      nearestRowIdx = i
    }
  }
  // 最近列边界：同上取水平距离最小者
  let nearestColIdx = -1
  let nearestColDist = Number.POSITIVE_INFINITY
  for (let i = 0; i < geom.colBounds.length; i += 1) {
    const d = Math.abs(px - geom.colBounds[i])
    if (d < nearestColDist) {
      nearestColDist = d
      nearestColIdx = i
    }
  }

  const EDGE_THRESHOLD = 8
  /** 行/列插入提示(蓝圆 + 预览线)只在靠近对应小点时出现:飞书里插入动作
      只发生在行列边界端点的小点上,悬停线中部只是高亮不出现插入 UI。
      行方向:鼠标 x 在行小点视觉中心(表左 −16)±12 内;
      列方向:鼠标在竖线顶部段(表顶 ~ 表顶 +40,列小点一列)内 */
  const DOT_PROXIMITY_X = 12
  const COL_HINT_TOP_ZONE = 40
  /** 行小点的视觉中心在 container 坐标里的偏移:小点定位在
      表左 −16(wrapper 中心),与 CSS 的 dot 定位一一对应 */
  const ROW_DOT_CENTER_X = -16
  const withinTableY = py >= geom.rowBounds[0] - EDGE_THRESHOLD && py <= geom.rowBounds[geom.rowBounds.length - 1] + EDGE_THRESHOLD
  const withinTableX = px >= geom.colBounds[0] - EDGE_THRESHOLD && px <= geom.colBounds[geom.colBounds.length - 1] + EDGE_THRESHOLD

  let next: { kind: 'col' | 'row'; index: number; source: 'dot' | 'edge' } | null = null
  if (withinTableY && nearestRowDist <= EDGE_THRESHOLD && nearestRowDist <= nearestColDist) {
    // 1. 横线上 → 行提示,仅当 x 落在行小点视觉中心 ±12 内
    if (Math.abs(px - (geom.colBounds[0] + ROW_DOT_CENTER_X)) <= DOT_PROXIMITY_X) {
      next = { kind: 'row', index: nearestRowIdx, source: 'edge' }
    } else {
      next = null
    }
  } else if (withinTableX && nearestColDist <= EDGE_THRESHOLD && nearestColDist < nearestRowDist) {
    // 2. 竖线上 → 列提示,整条竖线任意高度都响应(蓝圆出现在列小点列,预览线
    //    横贯表格);最左边界(index 0)除外——飞书同款「最左边界不可拖」。
    //    最右边界(index = length-1)同样响应插入提示:那里也是可拖边界
    //    (官方 handle 在最后格右缘 5px),无提示会误导用户以为不可操作
    if (nearestColIdx !== 0) {
      next = { kind: 'col', index: nearestColIdx, source: 'edge' }
    } else {
      next = null
    }
  }
  // 列宽可拖光标兜底:官方插件把 resize-cursor 挂在 view.dom,但 hit-test
  // 落到 TABLE 自身(最右边界 0.5px 条)时它的 domCellAround 找不到单元格,
  // 类不会挂 —— 这里按「贴近任一可拖列边界」自己挂/摘,光标语义与官方一致。
  // 最右边界可拖由官方 handleWidth(12px 热区)覆盖:鼠标在边界条上即进入热区,
  // mousedown 直接激活官方拖拽,无需我们再合成事件
  const nearDraggableCol =
    nearestColIdx > 0 &&
    withinTableX &&
    Math.abs(px - geom.colBounds[nearestColIdx]) <= EDGE_THRESHOLD &&
    nearestColDist <= nearestRowDist
  const viewDom = editor.view.dom
  if (nearDraggableCol) viewDom.classList.add('resize-cursor')
  else if (!nearDraggableCol) viewDom.classList.remove('resize-cursor')
  const cur = dotHover.value
  if (next?.kind !== cur?.kind || next?.index !== cur?.index || next?.source !== cur?.source) {
    dotHover.value = next
  }
}

function onDocumentMouseDown(event: MouseEvent) {
  const target = event.target
  if (!(target instanceof Element)) return
  // 点浮层内部（菜单 / 工具栏 / 手柄）不关
  if (rootRef.value?.contains(target)) return
  // 最右边界(表右缘亮线)附近按下:官方 columnResizing 的 hit-test 只认
  // 单元格内(target 是 TABLE 自身或表外空白时 domCellAround 失败),
  // 拖不动最后列宽;这里自己接管:鼠标 x 在【最后边界 ±6px】、y 在表格纵向
  // 范围内即启动,不依赖 target 是什么(亮线在,拖就该生效)
  const editor = props.editor
  if (editor && !editor.isDestroyed && hover.value) {
    const g = hover.value.geom
    const lastBound = g.colBounds[g.colBounds.length - 1]
    const base = props.container?.getBoundingClientRect()
    if (base) {
      const px = event.clientX - base.left
      const py = event.clientY - base.top
      const nearX = Math.abs(px - lastBound) <= 6
      const inY = py >= g.rowBounds[0] && py <= g.rowBounds[g.rowBounds.length - 1]
      if (nearX && inY) {
        startLastColResize(editor, base.left + lastBound)
        event.preventDefault()
        return
      }
    }
  }
  // 点到表格单元格之外：清选中、关菜单、收起悬停浮层。
  // hide 一并执行:点击不产生 mousemove(按下前鼠标已停在目标上),若只清
  // 选区不清 hover,点击标题等正文区域后表格浮层会一直亮着(用户截图的残留)
  const hideNow = () => {
    clearSelection()
    closeMenu()
    hide()
  }
  if (editor && !editor.view.dom.contains(target)) {
    hideNow()
    return
  }
  if (!target.closest('td, th')) {
    hideNow()
  }
}

/** 最右边界列宽自管拖拽:从起始 x 与最后列宽度跟踪 mousemove,
    实时 setNodeMarkup 写 colwidth(与官方 draggedWidth/updateColumnWidth 等价) */
function startLastColResize(editor: Editor, boundaryX: number) {
  const state = editor.state
  // 找鼠标附近(文档里第一个)表格
  let tableNode: import('@tiptap/pm/model').Node | null = null
  let tableStart = 0
  state.doc.descendants((node, pos) => {
    if (!tableNode && node.type.name === 'table') {
      tableNode = node
      tableStart = pos + 1
      return false
    }
  })
  if (!tableNode) return
  const map = TableMap.get(tableNode)
  const lastCol = map.width - 1
  const startX = boundaryX
  const startWidth = currentLastColWidth(state, tableStart, map, lastCol)
  const doc = document
  const onMove = (e: MouseEvent) => {
    const width = Math.max(100, startWidth + (e.clientX - startX))
    applyLastColWidth(editor, tableStart, map, lastCol, width)
  }
  const onUp = () => {
    doc.removeEventListener('mousemove', onMove)
    doc.removeEventListener('mouseup', onUp)
  }
  doc.addEventListener('mousemove', onMove)
  doc.addEventListener('mouseup', onUp)
}

/** 当前 hover 表的最后列宽(取第一行最后格 colwidth 或实测宽度) */
function currentLastColWidth(state: { doc: import('@tiptap/pm/model').Node }, tableStart: number, map: { width: number; map: number[] }, lastCol: number): number {
  const cellPos = tableStart + map.map[lastCol]
  const cell = state.doc.nodeAt(cellPos)
  const colwidth = cell?.attrs.colwidth as number[] | undefined
  return colwidth?.[colwidth.length - 1] ?? 100
}

/** 把 width 写进最后一列所有行最后格的 colwidth(一次事务) */
function applyLastColWidth(editor: Editor, tableStart: number, map: { width: number; height: number; map: number[] }, lastCol: number, width: number) {
  const tr = editor.state.tr
  for (let row = 0; row < map.height; row += 1) {
    const mapIndex = row * map.width + lastCol
    if (row && map.map[mapIndex] === map.map[mapIndex - map.width]) continue
    const pos = tableStart + map.map[mapIndex]
    const cell = editor.state.doc.nodeAt(pos)
    if (!cell) continue
    const colwidth = (cell.attrs.colwidth as number[] | undefined)?.slice() ?? [100]
    colwidth[colwidth.length - 1] = width
    tr.setNodeMarkup(pos, null, { ...cell.attrs, colwidth })
  }
  if (tr.docChanged) editor.view.dispatch(tr)
}

function onKeydown(event: KeyboardEvent) {
  if (event.key === 'Escape') {
    clearSelection()
    closeMenu()
    hide()
  }
}

/**
 * 任意祖先滚动容器的滚动都要重算（capture 捕获 .tableWrapper 的横向滚动、
 * 主滚动区、未来嵌套容器）。父级 tick 只覆盖主滚动与 transaction，
 * tableWrapper 自己横向滚时不经过它，不监听则 band / 小点 / 手柄停在旧坐标。
 */
function onDocScroll(event: Event) {
  const current = hover.value
  if (!current) return
  const target = event.target
  if (!(target instanceof Node)) return
  // target 是悬停表格的祖先滚动容器才重算；无关容器的滚动不跟着抖
  if (target.contains(current.geom.el)) refresh()
}

const rootRef = ref<HTMLElement | null>(null)

watch(
  () => props.tick,
  () => {
    if (hover.value) refresh()
  },
)

onMounted(() => {
  document.addEventListener('mousemove', onMouseMove, true)
  document.addEventListener('mousedown', onDocumentMouseDown, true)
  document.addEventListener('keydown', onKeydown)
  document.addEventListener('scroll', onDocScroll, true)
})

onBeforeUnmount(() => {
  document.removeEventListener('mousemove', onMouseMove, true)
  document.removeEventListener('mousedown', onDocumentMouseDown, true)
  document.removeEventListener('keydown', onKeydown)
  document.removeEventListener('scroll', onDocScroll, true)
})
</script>

<template>
  <div v-if="editor" ref="rootRef" class="table-overlay">
    <template v-if="visible && hover">
      <!-- 顶条：按列分段（容器钉在表格顶上方 10px，分段按钮 left 已是 container 坐标） -->
      <div class="band band--col" :style="{ top: `${hover.geom.top - 10}px` }">
        <button
          v-for="(bound, i) in hover.geom.colBounds.slice(0, -1)"
          :key="`col-${i}`"
          type="button"
          class="band__seg"
          :class="{ 'is-active': selection?.kind === 'col' && selection.index === i }"
          :style="{ left: `${bound}px`, width: `${(hover.geom.colBounds[i + 1] ?? 0) - bound}px` }"
          @click="selectBand('col', i)"
        />
      </div>
      <!-- 左条：按行分段（容器钉在表格左方 10px，分段按钮 top 已是 container 坐标） -->
      <div class="band band--row" :style="{ left: `${hover.geom.left - 10}px` }">
        <button
          v-for="(bound, i) in hover.geom.rowBounds.slice(0, -1)"
          :key="`row-${i}`"
          type="button"
          class="band__seg"
          :class="{ 'is-active': selection?.kind === 'row' && selection.index === i }"
          :style="{ top: `${bound}px`, height: `${(hover.geom.rowBounds[i + 1] ?? 0) - bound}px` }"
          @click="selectBand('row', i)"
        />
      </div>

      <!-- 列宽拖拽走官方 columnResizing 插件(原生 handle + col-resize 光标):
           悬停列边界时光标变化即是提示,不渲染常显竖线 —— 每条列边界都亮
           一条蓝线会盖过表格自己的边框,hover 一进来满屏竖线 -->

      <!-- 左上角表格手柄（left clamp 防被滚动容器左缘裁剪）：悬在表格正上方、
           底缘离表格顶 10px —— y 向与左侧行小点列(从表顶开始)错开,不遮挡;
           点击弹菜单,按住可整表拖动（draggable + dragstart 构造 PM 拖拽数据）。
           末尾追加行走表底边界的插入小点（dot--row 最后一个） -->
      <button
        type="button"
        class="table-handle"
        :style="{ left: `${clampLeft(hover.geom.left - 50)}px`, top: `${clampTop(hover.geom.top - 34)}px` }"
        title="表格操作（按住拖动整表）"
        draggable="true"
        @dragstart="onHandleDragStart"
        @dragend="onHandleDragEnd"
        @click="openTableMenu($event)"
      >
        <span class="table-handle__icon"><TableOutlined /></span>
        <span class="table-handle__grip" aria-hidden="true">⋮⋮</span>
      </button>

      <!-- 边界小点：列边界（含最左与最右）。悬停态托管在定位 wrapper 上，
           灰点 / 蓝圆 + / tooltip 都在 wrapper 内，进出不会因元素挂载卸载而抖动；
           仅鼠标直接悬停小点（source='dot'）时蓝圆显示，边缘联动走独立的 is-edge 按钮 -->
      <template v-for="(bound, i) in hover.geom.colBounds" :key="`cd-${i}`">
        <div
          class="dot dot--col"
          :class="{ 'is-hover': dotHover?.kind === 'col' && dotHover.index === i && dotHover.source === 'dot' }"
          :style="{ left: `${clampLeft(bound)}px`, top: `${hover.geom.top - 16}px` }"
          :title="dotHover?.kind === 'col' && dotHover.index === i && dotHover.source === 'edge' ? undefined : '在此边界左侧插入列'"
          @mouseenter="hoverDot('col', i)"
          @mouseleave="leaveDot"
        >
          <button type="button" class="dot-plus" title="插入列" @click="insertAtDot('col', i)">+</button>
          <div class="dot-tooltip" :style="dotTooltipStyle('col', i)">插入列</div>
        </div>
      </template>
      <!-- 边界小点：行边界（含表底）。边缘联动(is-edge)蓝圆出现时,同一边界的
           灰点要藏起来——否则灰点叠在蓝圆边缘,看起来像多出一个点 -->
      <template v-for="(bound, i) in hover.geom.rowBounds" :key="`rd-${i}`">
        <div
          class="dot dot--row"
          :class="{
            'is-hover': dotHover?.kind === 'row' && dotHover.index === i && dotHover.source === 'dot',
            'is-covered': dotHover?.kind === 'row' && dotHover.index === i && dotHover.source === 'edge',
          }"
          :style="{ left: `${clampLeft(hover.geom.left - 16)}px`, top: `${bound}px` }"
          :title="dotHover?.kind === 'row' && dotHover.index === i && dotHover.source === 'edge' ? undefined : '在此边界上方插入行'"
          @mouseenter="hoverDot('row', i)"
          @mouseleave="leaveDot"
        >
          <button type="button" class="dot-plus" title="插入行" @click="insertAtDot('row', i)">+</button>
          <div class="dot-tooltip" :style="dotTooltipStyle('row', i)">插入行</div>
        </div>
      </template>

      <!-- 悬停单元格左缘时的行插入 + 联动：蓝圆显示在左条左缘外侧（飞书同款位置，
           圆心 ≈ 表左 − 15px），完全不与左条重叠，杜绝「被条带压住」的视觉；
           仅边缘联动（source='edge'）时显示：直接悬停小点（source='dot'）时
           wrapper 自己的蓝圆已在同一位置显示，不关 source 两个圆会叠在一起；
           预览线横贯整行 -->
      <button
        v-if="dotHover && dotHover.kind === 'row' && dotHover.source === 'edge'"
        type="button"
        class="dot-plus is-edge"
        :style="{ left: `${clampLeft(hover.geom.left - 25)}px`, top: `${hover.geom.rowBounds[dotHover.index]}px` }"
        title="在此边界上方插入行"
        @click="insertAtDot('row', dotHover.index)"
      >+</button>

      <!-- 小点悬停的插入预览线（wrapper 外渲染，pointer-events: none 不干扰悬停；left clamp 防裁剪） -->
      <div v-if="dotHover && dotHover.kind === 'col'" class="preview-line preview-line--col" :style="{ left: `${clampLeft(hover.geom.colBounds[dotHover.index])}px`, top: `${hover.geom.top}px`, height: `${hover.geom.height}px` }" />
      <div v-if="dotHover && dotHover.kind === 'row'" class="preview-line preview-line--row" :style="{ top: `${hover.geom.rowBounds[dotHover.index]}px`, left: `${clampLeft(hover.geom.left)}px`, width: `${Math.max(0, hover.geom.width - Math.max(0, 2 - hover.geom.left))}px` }" />


      <!-- 选中列 / 行的蓝底 -->
      <div v-if="selection" class="selection-rect" :style="{ left: `${selection.rect.left}px`, top: `${selection.rect.top}px`, width: `${selection.rect.width}px`, height: `${selection.rect.height}px` }" />

      <!-- 选中后的浮动工具栏 -->
      <div v-if="selection" class="sel-toolbar" :style="{ left: `${selection.rect.left + selection.rect.width / 2}px`, top: `${hover.geom.top - 48}px` }" @mousedown.prevent>
        <button type="button" class="sel-toolbar__item" title="左对齐" @click="run('alignLeft')">L</button>
        <button type="button" class="sel-toolbar__item" title="居中" @click="run('alignCenter')">C</button>
        <button type="button" class="sel-toolbar__item" title="右对齐" @click="run('alignRight')">R</button>
        <span class="sel-toolbar__sep" />
        <button v-if="selection.kind === 'col'" type="button" class="sel-toolbar__item is-danger" title="删除本列" @click="run('deleteCol')"><DeleteColumnOutlined /></button>
        <button v-else type="button" class="sel-toolbar__item is-danger" title="删除本行" @click="run('deleteRow')"><DeleteRowOutlined /></button>
      </div>

      <!-- 表格手柄菜单 -->
      <div v-if="menu" class="handle-menu" :style="{ left: `${menu.left}px`, top: `${menu.top}px` }" @mousedown.prevent>
        <button type="button" class="handle-item" @click="run('headerRow')">
          <TableOutlined /> 标题行 <span class="handle-item__switch" :class="{ 'is-on': menu.headerRow }" />
        </button>
        <button type="button" class="handle-item" @click="run('headerCol')">
          <TableOutlined /> 标题列 <span class="handle-item__switch" :class="{ 'is-on': menu.headerCol }" />
        </button>
        <button type="button" class="handle-item" @click="run('distribute')">
          <TableOutlined /> 均分列宽
        </button>
        <span class="handle-sep" />
        <button type="button" class="handle-item is-danger" @click="run('deleteTable')">
          <DeleteOutlined /> 删除表格
        </button>
      </div>
    </template>
  </div>
</template>

<style scoped>
.table-overlay {
  position: absolute;
  inset: 0;
  /* 要盖过块拖拽手柄（DragHandle 外层 wrapper 是 z-index 10），
     否则左条会被表格块的 block-handle 透明桥挡住、点不到 */
  z-index: 12;
  pointer-events: none;
}
.table-overlay > * {
  pointer-events: auto;
}

/* 顶条 / 左条：10px 浅灰，按列 / 行分段 */
.band {
  position: absolute;
}
.band--col {
  left: 0;
  height: 10px;
}
.band--row {
  top: 0;
  width: 10px;
}
.band__seg {
  position: absolute;
  padding: 0;
  background: var(--bg-hover);
  border: none;
  cursor: pointer;
  transition: background-color 0.12s;
}
.band--col .band__seg {
  top: 0;
  height: 10px;
}
.band--row .band__seg {
  left: 0;
  width: 10px;
}
.band__seg:hover {
  background: var(--border-color);
}
.band__seg.is-active {
  background: var(--primary);
}

/* 左上角表格手柄：白底圆角框，icon + 点阵 */
.table-handle {
  position: absolute;
  display: inline-flex;
  align-items: center;
  gap: 4px;
  height: 24px;
  padding: 0 6px;
  background: var(--bg-primary);
  border: 1px solid var(--border-color);
  border-radius: 6px;
  cursor: grab;
  color: var(--primary);
}
.table-handle:hover {
  background: var(--bg-hover);
}
/* 按住手柄拖动整表时的抓取光标（gragend 后回到 pointer） */
.table-handle:active {
  cursor: grabbing;
}
/* 拖动中的源表格整体淡出，作为「从这里拿走」的占位提示（drop 移动会重建 DOM） */
.note-prose table.is-dragging {
  opacity: 0.35;
}
.table-handle__icon {
  display: inline-flex;
  font-size: 14px;
}
.table-handle__grip {
  font-size: 10px;
  line-height: 1;
  color: var(--text-secondary);
  letter-spacing: -2px;
}

/* 边界小点：12px 透明热区（定位 wrapper），中心 4px 灰点 */
.dot {
  position: absolute;
  width: 12px;
  height: 12px;
  cursor: pointer;
  /* 小点与其蓝圆 + / tooltip 是主要交互目标，压在条带与拖拽热区之上 */
  z-index: 10;
}
/* 灰点只是视觉装饰，不能挡住蓝圆 + 的点击（::after 绘制在子元素上层，
   不加 pointer-events:none 时点击蓝圆中心会命中 wrapper 而不是按钮） */
.dot::after {
  pointer-events: none;
}
.dot::after {
  content: '';
  position: absolute;
  top: 50%;
  left: 50%;
  width: 4px;
  height: 4px;
  background: var(--text-disabled);
  border-radius: 50%;
  transform: translate(-50%, -50%);
}
.dot.is-hover::after {
  opacity: 0;
}
/* 边缘联动(is-edge)蓝圆盖住同边界的灰点时,灰点视觉也藏起来,
   免得灰点叠在蓝圆边缘看起来像多出一个点 */
.dot.is-covered::after {
  opacity: 0;
}
.dot--col {
  margin-left: -6px;
  margin-top: -6px;
}
.dot--row {
  margin-left: -6px;
  margin-top: -6px;
}
/* 灰点热区扩大到 22px 并压过 is-edge 蓝圆:鼠标靠近小点时命中灰点热区
   (is-hover 亮蓝圆),远离时才轮到边缘联动的 is-edge——两者互斥不叠影,
   点灰点与点蓝圆等效(insertAtDot),不用再"精确点蓝圆" */
.dot--col,
.dot--row {
  z-index: 30;
}
.dot--col::before,
.dot--row::before {
  content: '';
  position: absolute;
  inset: -5px;
}

/* 小点悬停后的蓝色 + 圆按钮（20px，中心对齐灰点）与 tooltip，都在 wrapper 内 */
.dot-plus {
  position: absolute;
  top: -4px;
  left: -4px;
  display: none;
  align-items: center;
  justify-content: center;
  width: 20px;
  height: 20px;
  font-size: 12px;
  line-height: 1;
  color: var(--on-primary);
  background: var(--primary);
  border: none;
  border-radius: 50%;
  cursor: pointer;
}
.dot.is-hover .dot-plus {
  display: flex;
}
.preview-line {
  position: absolute;
  background: var(--primary);
  pointer-events: none;
}
.preview-line--col {
  width: 2px;
  /* border-collapse 下 1px 边框绘制在共享边界右侧半像素:colBounds 累加值是
     边界左格的右缘,边框中心在 +0.5 —— 线中心(offset -1 + left + 1)对准它,
     否则与表格自身边框并排错出半像素,看起来像两根线 */
  margin-left: -0.5px;
}
.preview-line--row {
  height: 2px;
  margin-top: -0.5px;
}
.dot-tooltip {
  position: absolute;
  top: -36px;
  left: 6px;
  z-index: 30;
  display: none;
  padding: 4px 10px;
  font-size: 12px;
  color: var(--on-primary);
  background: var(--text-primary);
  border-radius: 4px;
  transform: translateX(-50%);
  pointer-events: none;
  white-space: nowrap;
}
.dot.is-hover .dot-tooltip {
  display: block;
}

/* 悬停单元格左缘时的行插入 + 联动按钮：显示在左条左缘外侧、全部浮层元素之上 */
.dot-plus.is-edge {
  z-index: 25;
  margin: -10px 0 0 -10px;
  display: flex;
  box-shadow: 0 1px 4px rgba(15, 23, 42, 0.18);
}

/* 条带是衬底，永远在浮层其他元素之下（用户反馈：+ 被条带压住） */
.band {
  z-index: 0;
}

/* 选中列 / 行的蓝底（盖在单元格上方，不挡文字点击） */
.selection-rect {
  position: absolute;
  background: var(--primary-soft);
  pointer-events: none;
}

/* 选中后的浮动工具栏 */
.sel-toolbar {
  position: absolute;
  z-index: 20;
  display: flex;
  align-items: center;
  gap: 2px;
  padding: 4px;
  background: var(--bg-primary);
  border: 1px solid var(--border-color);
  border-radius: 6px;
  box-shadow: var(--shadow-popover);
  transform: translateX(-50%);
}
.sel-toolbar__item {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  width: 26px;
  height: 26px;
  font-size: 12px;
  color: var(--text-primary);
  background: transparent;
  border: none;
  border-radius: 4px;
  cursor: pointer;
}
.sel-toolbar__item:hover {
  background: var(--bg-hover);
}
.sel-toolbar__item.is-danger {
  color: var(--danger);
}
.sel-toolbar__sep {
  width: 1px;
  height: 16px;
  margin: 0 2px;
  background: var(--border-color);
}

/* 手柄菜单 */
.handle-menu {
  position: absolute;
  z-index: 20;
  min-width: 168px;
  padding: 4px;
  background: var(--bg-primary);
  border: 1px solid var(--border-color);
  border-radius: 6px;
  box-shadow: var(--shadow-popover);
}
.handle-item {
  display: flex;
  align-items: center;
  gap: 8px;
  width: 100%;
  height: 30px;
  padding: 0 8px;
  font-size: 12px;
  color: var(--text-primary);
  text-align: left;
  background: transparent;
  border: none;
  border-radius: 4px;
  cursor: pointer;
}
.handle-item:hover {
  background: var(--bg-hover);
}
.handle-item.is-danger {
  color: var(--danger);
}
.handle-item__switch {
  width: 22px;
  height: 12px;
  margin-left: auto;
  background: var(--border-color);
  border-radius: 6px;
  position: relative;
}
.handle-item__switch::after {
  content: '';
  position: absolute;
  top: 2px;
  left: 2px;
  width: 8px;
  height: 8px;
  background: var(--bg-primary);
  border-radius: 50%;
  transition: left 0.15s;
}
.handle-item__switch.is-on {
  background: var(--primary);
}
.handle-item__switch.is-on::after {
  left: 12px;
}
.handle-sep {
  display: block;
  height: 1px;
  margin: 4px 6px;
  background: var(--border-color);
}
</style>

<style>
/* 整表拖动跟手卡片：setDragImage 的对象画在视口外，白底 + 圆角 + 阴影，
   与块手柄拖拽的 .block-drag-ghost 一致；克隆 DOM 不在 scoped 作用域，放全局 */
.table-drag-ghost {
  position: fixed;
  top: 0;
  left: -3000px;
  background: var(--bg-elevated);
  border-radius: 8px;
  box-shadow: 0 12px 32px rgba(15, 23, 42, 0.18);
  pointer-events: none;
}
.table-drag-ghost table {
  border-collapse: collapse;
}
.table-drag-ghost th,
.table-drag-ghost td {
  min-width: 64px;
  padding: 6px 10px;
  border: 1px solid var(--border-color);
}
</style>
