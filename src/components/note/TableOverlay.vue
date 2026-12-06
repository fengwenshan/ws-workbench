<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, watch } from 'vue'
import {
  DeleteColumnOutlined,
  DeleteOutlined,
  DeleteRowOutlined,
  TableOutlined,
} from '@ant-design/icons-vue'
import type { Editor } from '@tiptap/vue-3'
import { CellSelection, TableMap, updateColumnsOnResize } from '@tiptap/pm/tables'
import { TextSelection } from '@tiptap/pm/state'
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
/** 拖拽列宽时记录悬停边界，显示蓝竖线 */
const dragLine = ref<number | null>(null)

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

  // 列边界：优先 colgroup 的 col（最准），拿不到或量出异常退回第一行单元格累加。
  // colgroup 的 col 宽度在某些状态（WebView 布局时序、老笔记迁移中的表格）可能量出 0，
  // 顶条/小点/拖拽热区全部依赖 colBounds，空推导会让它们整体消失且无任何提示；
  // 首行单元格矩形是浏览器最终布局的真相，永远可用，所以做二次校验兜底。
  const colBounds: number[] = [rect.left]
  const colgroup = tableEl.querySelector('colgroup')
  const cols = colgroup ? Array.from(colgroup.querySelectorAll('col')) : []
  if (cols.length > 0) {
    let acc = 0
    for (const col of cols) {
      acc += col.getBoundingClientRect().width
      colBounds.push(rect.left + acc)
    }
    const totalFromCols = colBounds[colBounds.length - 1] - colBounds[0]
    const tableWidth = tableEl.getBoundingClientRect().width
    // col 宽度合计与表格实际宽度差超过 2px 视为 colgroup 量测失真（0 宽 / 半布局态），
    // 丢弃后走单元格兜底
    if (totalFromCols < tableWidth - 2) {
      colBounds.length = 1
    }
  }
  if (colBounds.length < 2) {
    const row = tableEl.querySelector('tr')
    if (!row) return null
    let acc = 0
    for (const cell of Array.from(row.children) as HTMLElement[]) {
      acc += cell.getBoundingClientRect().width
      colBounds.push(rect.left + acc)
    }
    if (colBounds.length < 2) return null
  }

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
  dragLine.value = null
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

type Action = 'headerRow' | 'headerCol' | 'distribute' | 'deleteTable' | 'alignLeft' | 'alignCenter' | 'alignRight' | 'deleteCol' | 'deleteRow' | 'appendRow'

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
    case 'appendRow':
      chain.addRowAfter().run()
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

// ========== 列宽拖拽 ==========

/** 拖拽中的列宽调整状态 */
interface ResizeDrag {
  colIndex: number
  startX: number
  startWidth: number
  cellMinWidth: number
  tableNode: TablePMNode
  /** 表格在文档中的起始位置，开拖时快照；mouseup 不能依赖悬停态（Esc 会清掉 hover） */
  tableStart: number
  tableEl: HTMLTableElement
  colgroup: HTMLTableColElement
}

const resizeDrag = ref<ResizeDrag | null>(null)

/**
 * 从表格节点读出各列宽度（数字数组）。
 * colwidth 存在第一行各单元格的 attrs 上（跨列时是数组），
 * 这里按 colspan 展开成「一列一个值」；没有显式宽度的列用 cellMinWidth 兜底。
 */
function readColWidths(tableNode: TablePMNode, cellMinWidth: number): number[] {
  const widths: number[] = []
  const row = tableNode.firstChild
  if (!row) return widths
  for (let i = 0; i < row.childCount; i += 1) {
    const cell = row.child(i)
    const { colspan, colwidth } = cell.attrs
    for (let j = 0; j < colspan; j += 1) {
      widths.push((colwidth && colwidth[j]) || cellMinWidth)
    }
  }
  return widths
}

/** 开始拖某条列边界：guideIndex 是 colBounds 序号（1..cols = 第 1..cols 条右边界） */
/** 列宽拖拽：按下时先记录起点，鼠标移动超过 3px 才真正开始拖（转 prevent 阻止
 *  PM 选区）；未超过就松开 = 一次点击，光标已由 PM 自己定位到边界旁的文本上 */
function startColResize(guideIndex: number, event: MouseEvent) {
  const editor = props.editor
  const current = hover.value
  if (!editor || !current) return
  const found = findTableNode(current.geom.cellPos)
  if (!found) return
  const tableEl = current.geom.el
  const colgroup = tableEl.querySelector('colgroup')
  if (!colgroup) return

  const cellMinWidth = 100
  const widths = readColWidths(found.node, cellMinWidth)
  // guideIndex 是 colBounds 序号（1..cols），列序号要减 1
  const colIndex = Math.max(0, Math.min(guideIndex - 1, widths.length - 1))
  const startWidth = widths[colIndex] ?? cellMinWidth

  pendingColResize.value = {
    guideIndex,
    colIndex,
    startX: event.clientX,
    startY: event.clientY,
    tableNode: found.node,
    tableStart: found.start,
    tableEl,
    colgroup: colgroup as HTMLTableColElement,
    cellMinWidth,
    startWidth,
  }
}

/** 待拖拽状态：mousedown 已按下但未超过拖动阈值 */
const pendingColResize = ref<{ guideIndex: number; colIndex: number; startX: number; startY: number; tableNode: TablePMNode; tableStart: number; tableEl: HTMLTableElement; colgroup: HTMLTableColElement; cellMinWidth: number; startWidth: number } | null>(null)

function onMouseMovePending(event: MouseEvent) {
  const pending = pendingColResize.value
  if (!pending || resizeDrag.value) return
  const dx = Math.abs(event.clientX - pending.startX)
  const dy = Math.abs(event.clientY - pending.startY)
  if (dx < 3 && dy < 3) return
  // 超过阈值：转入真正的列宽拖拽
  pendingColResize.value = null
  resizeDrag.value = {
    colIndex: pending.colIndex,
    startX: pending.startX,
    startWidth: pending.startWidth,
    cellMinWidth: pending.cellMinWidth,
    tableNode: pending.tableNode,
    tableStart: pending.tableStart,
    tableEl: pending.tableEl,
    colgroup: pending.colgroup,
  }
  dragLine.value = pending.guideIndex
  // 拖拽开始后要阻止 PM 的文本选区跟随
  event.preventDefault()
}

/**
 * guide 上的一次「点击」（按下未拖动）：把光标定位到【左侧格】内容末尾
 * （飞书同款：点列边界 = 光标进左格）。拖拽转入后 pending 已清空，这里直接跳过；
 * 不用 posAtCoords——边界线上的坐标常解析到表格外段落，直接用 TableMap 定位更稳。
 */
function locateCursorAfterGuideClick(guideIndex: number, event: MouseEvent) {
  if (pendingColResize.value) return
  const editor = props.editor
  if (!editor) return
  const current = hover.value
  if (!current) return
  const found = findTableNode(current.geom.cellPos)
  if (!found) return
  const map = TableMap.get(found.node)
  // guideIndex 是 colBounds 序号（1..cols），点击第 i 条右边界 = 光标进第 i-1 列
  const col = Math.min(guideIndex - 1, map.width - 1)
  const cellPos = found.start + map.map[col]
  editor.chain().setTextSelection(cellPos + 1).focus().run()
}

function moveColResize(event: MouseEvent) {
  const drag = resizeDrag.value
  if (!drag) return
  const editor = props.editor
  if (!editor) return
  const delta = event.clientX - drag.startX
  const width = Math.max(drag.cellMinWidth, drag.startWidth + delta)
  // 实时预览：只改 colgroup / table 宽度，不写文档（等 mouseup 再落盘）
  updateColumnsOnResize(drag.tableNode, drag.colgroup, drag.tableEl, drag.cellMinWidth, drag.colIndex, width)
}

/**
 * 结束拖拽：把最终列宽写入该列所有单元格的 colwidth（含 colspan 处理），刷新后宽度仍在。
 */
function endColResize() {
  const drag = resizeDrag.value
  dragLine.value = null
  // 未转入拖拽的「点击」：清掉 pending，并把光标定位到点击处
  // （guide 不在 PM DOM 内，PM 收不到这次 mousedown，得手动定位）
  const pending = pendingColResize.value
  pendingColResize.value = null
  if (!drag && pending) {
    const editor = props.editor
    if (editor) {
      // 边界线上 posAtCoords 可能返回 null（该点不落在任何 td 矩形内），
      // 先试原坐标，再试左右各 2px；guide 的 click 兜底在 locateCursorAfterGuideClick
      let coords = editor.view.posAtCoords({ left: pending.startX, top: pending.startY })
      if (!coords) coords = editor.view.posAtCoords({ left: pending.startX - 2, top: pending.startY })
      if (!coords) coords = editor.view.posAtCoords({ left: pending.startX + 2, top: pending.startY })
      if (coords) {
        editor.commands.setTextSelection(coords.pos)
        editor.commands.focus()
      }
    }
    return
  }
  if (!drag) return
  resizeDrag.value = null
  const editor = props.editor
  if (!editor) return

  const { tableNode, colIndex, tableStart } = drag
  const map = TableMap.get(tableNode)
  const width = computeFinalWidth(drag)

  const tr = editor.state.tr

  for (let row = 0; row < map.height; row += 1) {
    const mapIndex = row * map.width + colIndex
    // 跳过因 rowspan 而与上一行是同一单元格的情况
    if (row && map.map[mapIndex] === map.map[mapIndex - map.width]) continue
    const pos = map.map[mapIndex]
    const cellNode = tableNode.nodeAt(pos)
    if (!cellNode) continue
    const attrs = cellNode.attrs
    const index = attrs.colspan === 1 ? 0 : colIndex - map.colCount(pos)
    if (attrs.colwidth && attrs.colwidth[index] === width) continue
    const colwidth = attrs.colwidth ? attrs.colwidth.slice() : new Array(attrs.colspan).fill(0)
    colwidth[index] = width
    tr.setNodeMarkup(tableStart + pos, null, { ...attrs, colwidth })
  }

  if (tr.docChanged) editor.view.dispatch(tr)
  requestAnimationFrame(() => refresh())
}

function computeFinalWidth(drag: ResizeDrag): number {
  // 结束位置从最后一次 mousemove 后的 colgroup 实际宽度读，最稳
  const col = drag.colgroup.querySelectorAll('col')[drag.colIndex] as HTMLElement | undefined
  if (col) {
    const w = parseFloat(col.style.width || '')
    if (w > 0) return w
  }
  return drag.startWidth
}

// ========== 事件分发 ==========

function onMouseMove(event: MouseEvent) {
  const editor = props.editor
  if (!editor) return
  // 拖列宽时冻结常规逻辑（鼠标可能拖出表格范围）
  if (resizeDrag.value) return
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
    // 鼠标在表格内的【边界线】上（border-collapse 的共享边框 hit-test 落到
    // tableWrapper，落不到 td）→ 用 wrapper 里的表格建立/复用悬停几何，
    // 继续走边界提示判定（飞书：悬停横线亮行、悬停竖线亮列）
    const wrappedTable = target instanceof Element ? target.querySelector('table') : null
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
  const CELL_LEFT_ZONE = 1 / 3
  const withinTableY = py >= geom.rowBounds[0] - EDGE_THRESHOLD && py <= geom.rowBounds[geom.rowBounds.length - 1] + EDGE_THRESHOLD
  const withinTableX = px >= geom.colBounds[0] - EDGE_THRESHOLD && px <= geom.colBounds[geom.colBounds.length - 1] + EDGE_THRESHOLD

  // 单元格矩形（相对 container）
  const cellRect = cell.getBoundingClientRect()
  const cellLeft = cellRect.left - base.left
  const cellWidth = cellRect.width

  let next: { kind: 'col' | 'row'; index: number; source: 'dot' | 'edge' } | null = null
  if (withinTableY && nearestRowDist <= EDGE_THRESHOLD && nearestRowDist <= nearestColDist) {
    // 1. 横线上 → 行提示（优先级最高，避免悬停横线误亮列线）
    next = { kind: 'row', index: nearestRowIdx, source: 'edge' }
  } else if (withinTableX && nearestColDist <= EDGE_THRESHOLD && nearestColDist < nearestRowDist) {
    // 2. 竖线上 → 列提示
    next = { kind: 'col', index: nearestColIdx, source: 'edge' }
  } else if (cellLeft >= geom.colBounds[0] && px - cellLeft <= cellWidth * CELL_LEFT_ZONE) {
    // 3. 单元格左缘 1/3 区域 → 该格所在行的行提示
    let rowIdx = -1
    const cellMidY = cellRect.top + cellRect.height / 2 - base.top
    for (let i = 0; i < geom.rowBounds.length - 1; i += 1) {
      if (cellMidY >= geom.rowBounds[i] && cellMidY < geom.rowBounds[i + 1]) {
        rowIdx = i
        break
      }
    }
    if (rowIdx >= 0) next = { kind: 'row', index: rowIdx, source: 'edge' }
  }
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
  // 点到表格单元格之外：清选中、关菜单
  const editor = props.editor
  if (editor && !editor.view.dom.contains(target)) {
    clearSelection()
    closeMenu()
    hide()
    return
  }
  if (!target.closest('td, th')) {
    clearSelection()
    closeMenu()
  }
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
  document.addEventListener('mousemove', onMouseMovePending, true)
  document.addEventListener('mousemove', moveColResize)
  document.addEventListener('mouseup', endColResize)
  document.addEventListener('keydown', onKeydown)
  document.addEventListener('scroll', onDocScroll, true)
})

onBeforeUnmount(() => {
  document.removeEventListener('mousemove', onMouseMove, true)
  document.removeEventListener('mousedown', onDocumentMouseDown, true)
  document.removeEventListener('mousemove', onMouseMovePending, true)
  document.removeEventListener('mousemove', moveColResize)
  document.removeEventListener('mouseup', endColResize)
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

      <!-- 列宽拖拽热区：除最左边界外每条列边界一条（飞书：最左不可拖）。
           mousedown 不 prevent——点击（未拖动）时让 PM 正常把光标定位到边界旁的
           文本上，只有真正拖动超过 3px 才转入列宽拖拽 -->
      <div
        v-for="(bound, i) in hover.geom.colBounds.slice(1)"
        :key="`cr-${i}`"
        class="col-resize-guide"
        :class="{ 'is-dragging': resizeDrag && resizeDrag.colIndex === i }"
        :style="{ left: `${bound}px`, top: `${hover.geom.top}px`, height: `${hover.geom.height}px` }"
        title="拖动调整列宽"
        @mouseenter="dragLine = i + 1"
        @mouseleave="dragLine = null"
        @mousedown="startColResize(i + 1, $event)"
        @click.stop="locateCursorAfterGuideClick(i + 1, $event)"
      />

      <!-- 左上角表格手柄 + 加行按钮（left clamp 防被滚动容器左缘裁剪） -->
      <button type="button" class="table-handle" :style="{ left: `${clampLeft(hover.geom.left - 50)}px`, top: `${hover.geom.top - 34}px` }" title="表格操作" @click="openTableMenu($event)">
        <span class="table-handle__icon"><TableOutlined /></span>
        <span class="table-handle__grip" aria-hidden="true">⋮⋮</span>
      </button>
      <button type="button" class="table-plus" :style="{ left: `${clampLeft(hover.geom.left - 50)}px`, top: `${hover.geom.top - 6}px` }" title="在下方插入行" @click="run('appendRow')">+</button>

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
      <!-- 边界小点：行边界（含表底） -->
      <template v-for="(bound, i) in hover.geom.rowBounds" :key="`rd-${i}`">
        <div
          class="dot dot--row"
          :class="{ 'is-hover': dotHover?.kind === 'row' && dotHover.index === i && dotHover.source === 'dot' }"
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
           预览线横贯整行 -->
      <button
        v-if="dotHover && dotHover.kind === 'row'"
        type="button"
        class="dot-plus is-edge"
        :style="{ left: `${clampLeft(hover.geom.left - 25)}px`, top: `${hover.geom.rowBounds[dotHover.index]}px` }"
        title="在此边界上方插入行"
        @click="insertAtDot('row', dotHover.index)"
      >+</button>

      <!-- 小点悬停的插入预览线（wrapper 外渲染，pointer-events: none 不干扰悬停；left clamp 防裁剪） -->
      <div v-if="dotHover && dotHover.kind === 'col'" class="preview-line preview-line--col" :style="{ left: `${clampLeft(hover.geom.colBounds[dotHover.index])}px`, top: `${hover.geom.top}px`, height: `${hover.geom.height}px` }" />
      <div v-if="dotHover && dotHover.kind === 'row'" class="preview-line preview-line--row" :style="{ top: `${hover.geom.rowBounds[dotHover.index]}px`, left: `${clampLeft(hover.geom.left)}px`, width: `${Math.max(0, hover.geom.width - Math.max(0, 2 - hover.geom.left))}px` }" />

      <!-- 拖列宽时的蓝竖线 -->
      <div v-if="dragLine !== null && !resizeDrag" class="preview-line preview-line--col" :style="{ left: `${hover.geom.colBounds[dragLine]}px`, top: `${hover.geom.top}px`, height: `${hover.geom.height}px` }" />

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
  cursor: pointer;
  color: var(--primary);
}
.table-handle:hover {
  background: var(--bg-hover);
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
.table-plus {
  position: absolute;
  width: 24px;
  height: 24px;
  font-size: 14px;
  line-height: 1;
  color: var(--text-primary);
  background: var(--bg-primary);
  border: 1px solid var(--border-color);
  border-radius: 6px;
  cursor: pointer;
}
.table-plus:hover {
  color: var(--primary);
  border-color: var(--primary);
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
.dot--col {
  margin-left: -6px;
  margin-top: -6px;
}
.dot--row {
  margin-left: -6px;
  margin-top: -6px;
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
  margin-left: -1px;
}
.preview-line--row {
  height: 2px;
  margin-top: -1px;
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

/* 列宽拖拽热区：14px 透明命中区，悬停显示 2px 蓝竖线 */
.col-resize-guide {
  position: absolute;
  width: 14px;
  margin-left: -7px;
  cursor: col-resize;
  z-index: 2;
}
.col-resize-guide::after {
  content: '';
  position: absolute;
  top: 0;
  bottom: 0;
  left: 50%;
  width: 2px;
  margin-left: -1px;
  background: var(--primary);
  opacity: 0;
  transition: opacity 0.12s;
}
.col-resize-guide:hover::after,
.col-resize-guide.is-dragging::after {
  opacity: 0.9;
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
