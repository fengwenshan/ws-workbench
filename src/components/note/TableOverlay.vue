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
const menu = ref<{ kind: MenuKind; left: number; top: number } | null>(null)

/** 小点悬停：kind + 边界序号。colIndex 取 0..cols（0 = 最左插列，cols = 最右插列）；rowIndex 同理 */
const dotHover = ref<{ kind: 'col' | 'row'; index: number; left: number; top: number } | null>(null)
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

/** 量出表格完整几何：边界 x/y 全部相对 container */
function measureTable(tableEl: HTMLTableElement, cellPos: number): TableGeom | null {
  const base = props.container?.getBoundingClientRect()
  if (!base) return null
  const rect = toLocal(tableEl.getBoundingClientRect())

  // 列边界：优先 colgroup 的 col（最准），拿不到退回第一行单元格累加
  const colBounds: number[] = [rect.left]
  const colgroup = tableEl.querySelector('colgroup')
  const cols = colgroup ? Array.from(colgroup.querySelectorAll('col')) : []
  if (cols.length > 0) {
    let acc = 0
    for (const col of cols) {
      acc += col.getBoundingClientRect().width
      colBounds.push(rect.left + acc)
    }
  } else {
    const row = tableEl.querySelector('tr')
    if (!row) return null
    let acc = 0
    for (const cell of Array.from(row.children) as HTMLElement[]) {
      acc += cell.getBoundingClientRect().width
      colBounds.push(rect.left + acc)
    }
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
  const editor = props.editor
  if (!editor) return
  const tableEl = cell.closest('table') as HTMLTableElement | null
  if (!tableEl) return
  let cellPos = 0
  try {
    cellPos = editor.view.posAtDOM(cell, 0)
  } catch {
    return
  }
  const geom = measureTable(tableEl, cellPos)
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
  const geom = measureTable(current.geom.el, current.geom.cellPos)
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

function findTableStart(cellPos: number): number | null {
  const editor = props.editor
  if (!editor) return null
  const $pos = editor.state.doc.resolve(cellPos)
  for (let depth = $pos.depth; depth > 0; depth -= 1) {
    if ($pos.node(depth).type.name === 'table') return $pos.start(depth)
  }
  return null
}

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

  const geom = current.geom
  const rect =
    kind === 'col'
      ? { left: geom.colBounds[index] ?? geom.left, top: geom.top, width: (geom.colBounds[index + 1] ?? geom.left + geom.width) - (geom.colBounds[index] ?? geom.left), height: geom.height }
      : { left: geom.left, top: geom.rowBounds[index] ?? geom.top, width: geom.width, height: (geom.rowBounds[index + 1] ?? geom.top + geom.height) - (geom.rowBounds[index] ?? geom.top) }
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
  menu.value = {
    kind: 'table',
    left: event.clientX - base.left + 6,
    top: event.clientY - base.top + 6,
  }
}

function closeMenu() {
  menu.value = null
}

/** 当前表格首行是否是表头（决定「标题行」开关的显示态） */
const headerRowOn = computed(() => {
  const current = hover.value
  const editor = props.editor
  if (!current || !editor) return false
  const found = findTableNode(current.geom.cellPos)
  if (!found) return false
  const map = TableMap.get(found.node)
  const headerType = editor.state.schema.nodes.tableHeader
  for (let col = 0; col < map.width; col += 1) {
    const cell = found.node.nodeAt(map.map[col])
    if (!cell || cell.type !== headerType) return false
  }
  return true
})

/** 当前表格首列是否是表头 */
const headerColOn = computed(() => {
  const current = hover.value
  const editor = props.editor
  if (!current || !editor) return false
  const found = findTableNode(current.geom.cellPos)
  if (!found) return false
  const map = TableMap.get(found.node)
  const headerType = editor.state.schema.nodes.tableHeader
  for (let row = 0; row < map.height; row += 1) {
    const cell = found.node.nodeAt(map.map[row * map.width])
    if (!cell || cell.type !== headerType) return false
  }
  return true
})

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
  if (kind === 'col') {
    // 边界 index：0 = 表左 → 在第 0 列前插；1..cols-1 = 第 index-1 列右边界 → 在第 index-1 列后插；cols = 表右 → 末列后插
    const targetCol = index === 0 ? 0 : Math.min(index - 1, map.width - 1)
    const mapIndex = targetCol
    const pos = found.start + map.map[mapIndex]
    editor.view.dispatch(editor.state.tr.setSelection(CellSelection.create(editor.state.doc, pos, pos)))
    if (index === 0) editor.chain().focus().addColumnBefore().run()
    else editor.chain().focus().addColumnAfter().run()
  } else {
    // 行边界 index：0 = 表顶 → 在第 0 行前插；1..rows-1 = 第 index-1 行下边界 → 在其后插；rows = 表底 → 末行后插
    const targetRow = index === 0 ? 0 : Math.min(index - 1, map.height - 1)
    const mapIndex = targetRow * map.width
    const pos = found.start + map.map[mapIndex]
    editor.view.dispatch(editor.state.tr.setSelection(CellSelection.create(editor.state.doc, pos, pos)))
    if (index === 0) editor.chain().focus().addRowBefore().run()
    else editor.chain().focus().addRowAfter().run()
  }
  requestAnimationFrame(() => refresh())
}

/** 小点悬停回调：记录位置给 template 渲染蓝圆 + 预览线 + tooltip */
function hoverDot(kind: 'col' | 'row', index: number, event: MouseEvent) {
  const current = hover.value
  if (!current) return
  const rect = (event.currentTarget as HTMLElement).getBoundingClientRect()
  const base = props.container?.getBoundingClientRect()
  if (!base) return
  dotHover.value = {
    kind,
    index,
    left: rect.left - base.left + rect.width / 2,
    top: rect.top - base.top + rect.height / 2,
  }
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

  resizeDrag.value = {
    colIndex,
    startX: event.clientX,
    startWidth,
    cellMinWidth,
    tableNode: found.node,
    tableEl,
    colgroup: colgroup as HTMLTableColElement,
  }
  dragLine.value = guideIndex
  event.preventDefault()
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
  if (!drag) return
  resizeDrag.value = null
  const editor = props.editor
  if (!editor) return

  const { tableNode, colIndex } = drag
  const map = TableMap.get(tableNode)
  const width = computeFinalWidth(drag)

  const tableStart = findTableStart(hover.value?.geom.cellPos ?? 0)
  if (tableStart == null) return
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
    if (menu.value || selection.value) return
    hide()
    return
  }
  // 换了表格才整体重算；同一表格内只需保证 geom 还在。
  // 换表时旧表格的列 / 行选中对新表已无意义，先清掉再重建悬停
  if (!hover.value || hover.value.geom.el !== cell.closest('table')) {
    clearSelection()
    showForCell(cell)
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
  document.addEventListener('mousemove', moveColResize)
  document.addEventListener('mouseup', endColResize)
  document.addEventListener('keydown', onKeydown)
})

onBeforeUnmount(() => {
  document.removeEventListener('mousemove', onMouseMove, true)
  document.removeEventListener('mousedown', onDocumentMouseDown, true)
  document.removeEventListener('mousemove', moveColResize)
  document.removeEventListener('mouseup', endColResize)
  document.removeEventListener('keydown', onKeydown)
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

      <!-- 列宽拖拽热区：除最左边界外每条列边界一条（飞书：最左不可拖） -->
      <div
        v-for="(bound, i) in hover.geom.colBounds.slice(1)"
        :key="`cr-${i}`"
        class="col-resize-guide"
        :class="{ 'is-dragging': resizeDrag && resizeDrag.colIndex === i }"
        :style="{ left: `${bound}px`, top: `${hover.geom.top}px`, height: `${hover.geom.height}px` }"
        title="拖动调整列宽"
        @mouseenter="dragLine = i + 1"
        @mouseleave="dragLine = null"
        @mousedown.prevent="startColResize(i + 1, $event)"
      />

      <!-- 左上角表格手柄 + 加行按钮 -->
      <button type="button" class="table-handle" :style="{ left: `${hover.geom.left - 50}px`, top: `${hover.geom.top - 34}px` }" title="表格操作" @click="openTableMenu($event)">
        <span class="table-handle__icon"><TableOutlined /></span>
        <span class="table-handle__grip" aria-hidden="true">⋮⋮</span>
      </button>
      <button type="button" class="table-plus" :style="{ left: `${hover.geom.left - 50}px`, top: `${hover.geom.top - 6}px` }" title="在下方插入行" @click="run('appendRow')">+</button>

      <!-- 边界小点：列边界（含最左与最右） -->
      <template v-for="(bound, i) in hover.geom.colBounds" :key="`cd-${i}`">
        <button
          type="button"
          class="dot dot--col"
          :style="{ left: `${bound}px`, top: `${hover.geom.top - 16}px` }"
          @mouseenter="hoverDot('col', i, $event)"
          @mouseleave="leaveDot"
          @click="insertAtDot('col', i)"
        />
      </template>
      <!-- 边界小点：行边界（含表底） -->
      <template v-for="(bound, i) in hover.geom.rowBounds" :key="`rd-${i}`">
        <button
          type="button"
          class="dot dot--row"
          :style="{ left: `${hover.geom.left - 16}px`, top: `${bound}px` }"
          @mouseenter="hoverDot('row', i, $event)"
          @mouseleave="leaveDot"
          @click="insertAtDot('row', i)"
        />
      </template>

      <!-- 小点悬停：蓝圆 + 预览线 + tooltip -->
      <template v-if="dotHover">
        <div v-if="dotHover.kind === 'col'" class="preview-line preview-line--col" :style="{ left: `${hover.geom.colBounds[dotHover.index]}px`, top: `${hover.geom.top}px`, height: `${hover.geom.height}px` }" />
        <div v-else class="preview-line preview-line--row" :style="{ top: `${hover.geom.rowBounds[dotHover.index]}px`, left: `${hover.geom.left}px`, width: `${hover.geom.width}px` }" />
        <button
          type="button"
          class="dot-plus"
          :style="dotHover.kind === 'col' ? { left: `${hover.geom.colBounds[dotHover.index]}px`, top: `${dotHover.top}px` } : { left: `${dotHover.left}px`, top: `${hover.geom.rowBounds[dotHover.index]}px` }"
          @mouseenter="hoverDot(dotHover.kind, dotHover.index, $event)"
          @mouseleave="leaveDot"
          @click="insertAtDot(dotHover.kind, dotHover.index)"
        >+</button>
        <div class="dot-tooltip" :style="{ left: `${dotHover.left}px`, top: `${dotHover.top - 40}px` }">
          {{ dotHover.kind === 'col' ? '插入列' : '插入行' }}
        </div>
      </template>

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
          <TableOutlined /> 标题行 <span class="handle-item__switch" :class="{ 'is-on': headerRowOn }" />
        </button>
        <button type="button" class="handle-item" @click="run('headerCol')">
          <TableOutlined /> 标题列 <span class="handle-item__switch" :class="{ 'is-on': headerColOn }" />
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

/* 边界小点：3px 灰点 + 12px 透明热区 */
.dot {
  position: absolute;
  width: 12px;
  height: 12px;
  padding: 0;
  background: transparent;
  border: none;
  cursor: pointer;
}
.dot::after {
  content: '';
  position: absolute;
  top: 50%;
  left: 50%;
  width: 3px;
  height: 3px;
  background: var(--text-disabled);
  border-radius: 50%;
  transform: translate(-50%, -50%);
}
.dot:hover::after {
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

/* 小点悬停后的蓝色 + 圆按钮（20px）与预览线（2px） */
.dot-plus {
  position: absolute;
  display: flex;
  align-items: center;
  justify-content: center;
  width: 20px;
  height: 20px;
  margin: -10px 0 0 -10px;
  font-size: 12px;
  line-height: 1;
  color: var(--on-primary);
  background: var(--primary);
  border: none;
  border-radius: 50%;
  cursor: pointer;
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
  z-index: 30;
  padding: 4px 10px;
  font-size: 12px;
  color: var(--on-primary);
  background: var(--text-primary);
  border-radius: 4px;
  transform: translateX(-50%);
  pointer-events: none;
  white-space: nowrap;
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
  top: 1px;
  left: 1px;
  width: 10px;
  height: 10px;
  background: var(--bg-primary);
  border-radius: 50%;
  transition: left 0.15s;
}
.handle-item__switch.is-on {
  background: var(--primary);
}
.handle-item__switch.is-on::after {
  left: 11px;
}
.handle-sep {
  display: block;
  height: 1px;
  margin: 4px 6px;
  background: var(--border-color);
}
</style>
