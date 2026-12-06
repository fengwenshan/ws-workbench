<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, ref, watch } from 'vue'
import { ICONS } from '@/editor/note/icons'
import {
  HIGHLIGHT_COLORS,
  INDENT_ITEMS,
  TEXT_COLORS,
  type MenuItem,
  type MenuSection,
} from '@/editor/note/block-menu'

/**
 * 块手柄的两个弹出菜单。
 *
 * - `+`：插入菜单（基础类型网格 + 常用富内容）
 * - `T`：块操作菜单（就地转换类型 + 缩进对齐 / 颜色 / 剪切复制删除）
 *
 * 组件本身无状态：点击只 emit 动作 id，执行交给持有 editor 的 NoteEditor。
 * 定位锚在手柄按钮上，放不下时翻到手柄上方，横向夹在视口内。
 *
 * 两个细节：
 * - 菜单比视口高时自己滚（.bm-body），不用整页滚 —— 否则滚轮会滚到背后的正文，
 *   触发外层的 scroll 监听，菜单当场关掉（用户反馈的「滚一下就消失」）。
 * - 二级菜单不能放在滚动容器里（会被 overflow 裁掉），所以单独浮在菜单右侧，
 *   用 fixed 定位按父行位置算坐标。
 */
const props = defineProps<{
  mode: 'insert' | 'block'
  sections: MenuSection[]
  /** 锚点：left 为手柄左边缘，top 为手柄下边缘（含间距），handleTop 用于向上翻转 */
  anchor: { left: number; top: number; handleTop: number }
}>()

const emit = defineEmits<{
  select: [id: string]
  close: []
}>()

const rootRef = ref<HTMLElement | null>(null)
const bodyRef = ref<HTMLElement | null>(null)
const subRef = ref<HTMLElement | null>(null)
const style = ref<Record<string, string>>({ visibility: 'hidden' })
const subStyle = ref<Record<string, string>>({ visibility: 'hidden' })
const openSub = ref<'indent' | 'color' | null>(null)

const heading = computed(() => (props.mode === 'insert' ? '插入内容' : '块操作'))

let subTimer: number | undefined

function place() {
  const root = rootRef.value
  if (!root) return
  const width = root.offsetWidth
  const height = root.offsetHeight
  const vw = window.innerWidth
  const vh = window.innerHeight
  const left = Math.min(
    Math.max(8, props.anchor.left - 2),
    Math.max(8, vw - width - 8),
  )
  const top =
    props.anchor.top + height > vh - 8
      ? Math.max(8, props.anchor.handleTop - height - 6)
      : props.anchor.top
  style.value = {
    left: `${Math.round(left)}px`,
    top: `${Math.round(top)}px`,
    visibility: 'visible',
  }
}

/** 二级菜单贴在父行右侧；右边放不下就翻到左侧，上下夹在视口内 */
function placeSub(row: HTMLElement | null) {
  if (!row) return
  const sub = subRef.value
  if (!sub) return
  const rowRect = row.getBoundingClientRect()
  const width = sub.offsetWidth
  const height = sub.offsetHeight
  const vw = window.innerWidth
  const vh = window.innerHeight
  const parentRect = (row.closest('.block-menu') as HTMLElement | null)?.getBoundingClientRect()
  const rightEdge = parentRect ? parentRect.right : rowRect.right

  let left = rightEdge - 2
  if (left + width > vw - 8) left = Math.max(8, (parentRect?.left ?? rowRect.left) - width + 2)
  let top = rowRect.top - 6
  if (top + height > vh - 8) top = Math.max(8, vh - height - 8)

  subStyle.value = {
    left: `${Math.round(left)}px`,
    top: `${Math.round(top)}px`,
    visibility: 'visible',
  }
}

function cancelCloseSub() {
  if (subTimer) {
    window.clearTimeout(subTimer)
    subTimer = undefined
  }
}

function closeSubSoon() {
  cancelCloseSub()
  subTimer = window.setTimeout(() => {
    subTimer = undefined
    openSub.value = null
  }, 180)
}

function setSub(kind: 'indent' | 'color' | null, row: HTMLElement | null) {
  cancelCloseSub()
  if (!kind) {
    openSub.value = null
    return
  }
  if (openSub.value === kind) return
  openSub.value = kind
  subStyle.value = { visibility: 'hidden' }
  void nextTick(() => placeSub(row))
}

function pick(item: MenuItem, event: MouseEvent) {
  if (item.submenu) {
    const row = (event.currentTarget as HTMLElement).closest('.bm-row-wrap') as HTMLElement | null
    // 悬停已经会展开二级菜单了，点击时不要再 toggle 一次，
    // 否则「移上去 → 点一下」正好把它关掉
    setSub(item.submenu, row)
    return
  }
  emit('select', item.id)
}

function pickColor(kind: 'color' | 'highlight', color: string) {
  emit('select', `${kind}:${color}`)
}

function onRowEnter(item: MenuItem, event: MouseEvent) {
  const row = (event.currentTarget as HTMLElement).closest('.bm-row-wrap') as HTMLElement | null
  // 悬停普通行时收起二级菜单，避免它一直挂在旁边
  setSub(item.submenu ?? null, row)
}

/** 菜单内部滚动：二级菜单跟着父行定位，直接收起更省事 */
function onBodyScroll() {
  openSub.value = null
}

/**
 * 滚轮兜底：菜单内容装得下（.bm-body 没得滚）或在二级菜单上滚时，
 * 滚轮会顺着滚动链漏到背后的正文，把正文滚走、再触发 scroll 监听把菜单关掉。
 * 这两种情况直接吃掉滚轮；真正需要滚的时候仍交给 .bm-body 自己滚。
 */
function onWheel(event: WheelEvent) {
  const body = bodyRef.value
  if (!body) return
  const target = event.target
  const inBody = target instanceof Node && body.contains(target)
  const scrollable = body.scrollHeight > body.clientHeight + 1
  if (!inBody || !scrollable) event.preventDefault()
}

function onDocumentMouseDown(event: MouseEvent) {
  const target = event.target as Node | null
  if (!target) return
  if (rootRef.value?.contains(target)) return
  // 手柄按钮自己处理开关（再次点击同一个按钮要能收起）
  if ((target as HTMLElement).closest?.('.drag-handle')) return
  emit('close')
}

function onKeyDown(event: KeyboardEvent) {
  if (event.key !== 'Escape') return
  event.stopPropagation()
  emit('close')
}

/** 只有正文自己滚动时才收起菜单；页面别处（含菜单内部）的滚动不影响 */
function onScroll(event: Event) {
  const target = event.target
  if (!(target instanceof Element)) return
  if (rootRef.value?.contains(target)) return
  if (!target.closest('.note-editor__scroll')) return
  emit('close')
}

/** 视口变化会让锚点失效，直接收起重建 */
function onResize() {
  emit('close')
}

onMounted(() => {
  void nextTick(place)
  document.addEventListener('mousedown', onDocumentMouseDown, true)
  document.addEventListener('keydown', onKeyDown, true)
  window.addEventListener('scroll', onScroll, true)
  window.addEventListener('resize', onResize)
})

onBeforeUnmount(() => {
  cancelCloseSub()
  document.removeEventListener('mousedown', onDocumentMouseDown, true)
  document.removeEventListener('keydown', onKeyDown, true)
  window.removeEventListener('scroll', onScroll, true)
  window.removeEventListener('resize', onResize)
})

// 内容变化（例如切到另一块）后重新贴合锚点
watch(
  () => [props.anchor.left, props.anchor.top, props.mode],
  () => {
    style.value = { visibility: 'hidden' }
    openSub.value = null
    void nextTick(place)
  },
)
</script>

<template>
  <Teleport to="body">
    <div
      ref="rootRef"
      class="block-menu"
      :class="`block-menu--${mode}`"
      :style="style"
      role="menu"
      :aria-label="heading"
      @mousedown.stop
      @wheel.stop="onWheel"
      @mouseleave="closeSubSoon"
    >
      <!-- 可滚动区：菜单过高时在这里滚，滚轮不会漏到背后的正文 -->
      <div ref="bodyRef" class="bm-body" @scroll="onBodyScroll">
        <template v-for="(section, index) in sections" :key="index">
          <p v-if="section.title" class="bm-section">{{ section.title }}</p>

          <div v-if="section.layout === 'grid'" class="bm-grid">
            <button
              v-for="item in section.items"
              :key="item.id"
              type="button"
              class="bm-grid-btn"
              :class="{ 'is-active': item.active }"
              :aria-label="item.title"
              role="menuitem"
              @click="pick(item, $event)"
            >
              <span class="bm-icon" :class="`tone-${item.tone ?? 'gray'}`" v-html="item.icon" />
            </button>
          </div>

          <div v-else class="bm-list">
            <div
              v-for="item in section.items"
              :key="item.id"
              class="bm-row-wrap"
              @mouseenter="onRowEnter(item, $event)"
            >
              <button
                type="button"
                class="bm-row"
                :class="{ 'is-danger': item.danger, 'is-open': !!item.submenu && openSub === item.submenu }"
                role="menuitem"
                @click="pick(item, $event)"
              >
                <span class="bm-icon" :class="`tone-${item.tone ?? 'gray'}`" v-html="item.icon" />
                <span class="bm-row-title">{{ item.title }}</span>
                <span v-if="item.submenu" class="bm-chevron" v-html="ICONS.chevron" />
              </button>
            </div>
          </div>
        </template>
      </div>

      <!-- 二级菜单：脱离滚动容器，fixed 贴在右侧（放不下翻左侧） -->
      <div
        v-if="openSub"
        ref="subRef"
        class="bm-sub"
        :style="subStyle"
        @mousedown.stop
        @mouseenter="cancelCloseSub"
      >
        <template v-if="openSub === 'indent'">
          <button
            v-for="entry in INDENT_ITEMS"
            :key="entry.id"
            type="button"
            class="bm-row bm-sub-row"
            role="menuitem"
            @click="emit('select', entry.id)"
          >
            <span class="bm-icon tone-gray" v-html="entry.icon" />
            <span class="bm-row-title">{{ entry.title }}</span>
          </button>
        </template>

        <template v-else>
          <p class="bm-sub-title">文字颜色</p>
          <div class="bm-swatches">
            <button
              v-for="color in TEXT_COLORS"
              :key="color"
              type="button"
              class="bm-swatch"
              :style="{ background: color }"
              :aria-label="`文字颜色 ${color}`"
              @click="pickColor('color', color)"
            />
          </div>
          <button type="button" class="bm-row bm-sub-row" @click="emit('select', 'color:none')">
            <span class="bm-row-title">恢复默认</span>
          </button>
          <p class="bm-sub-title">背景高亮</p>
          <div class="bm-swatches">
            <button
              v-for="color in HIGHLIGHT_COLORS"
              :key="color"
              type="button"
              class="bm-swatch"
              :style="{ background: color }"
              :aria-label="`背景高亮 ${color}`"
              @click="pickColor('highlight', color)"
            />
          </div>
          <button
            type="button"
            class="bm-row bm-sub-row"
            @click="emit('select', 'highlight:none')"
          >
            <span class="bm-row-title">清除高亮</span>
          </button>
        </template>
      </div>
    </div>
  </Teleport>
</template>

<style scoped>
.block-menu {
  position: fixed;
  z-index: 1300;
  display: flex;
  flex-direction: column;
  /* 比视口矮一点，永远不把页面撑出滚动条 */
  max-height: calc(100vh - 16px);
  padding: 6px;
  background: var(--bg-elevated);
  border-radius: 10px;
  box-shadow:
    0 16px 40px rgba(15, 23, 42, 0.16),
    0 2px 8px rgba(15, 23, 42, 0.08);
  /* 飞书式的细描边，暗色下靠明度分层就够，不另加线 */
  border: 1px solid var(--border-color);
}
.block-menu--insert {
  width: 268px;
}
.block-menu--block {
  width: 288px;
}
/* 菜单内容超过视口高度时在这里滚；contain 阻止滚到尽头后把滚轮传给正文 */
.bm-body {
  flex: 1;
  min-height: 0;
  overflow-y: auto;
  overscroll-behavior: contain;
  scrollbar-width: thin;
  scrollbar-color: var(--border-strong) transparent;
}
.bm-body::-webkit-scrollbar {
  width: 6px;
}
.bm-body::-webkit-scrollbar-track {
  background: transparent;
}
.bm-body::-webkit-scrollbar-thumb {
  background: var(--border-strong);
  border-radius: 3px;
}
.bm-section {
  margin: 6px 8px 4px;
  font-size: 12px;
  line-height: 18px;
  color: var(--text-muted);
}
.bm-grid {
  display: grid;
  grid-template-columns: repeat(6, 1fr);
  gap: 2px;
  padding: 0 4px 6px;
}
.block-menu--block .bm-grid {
  padding-bottom: 8px;
  margin-bottom: 4px;
  border-bottom: 1px solid var(--border-color);
}
.bm-grid-btn {
  display: flex;
  align-items: center;
  justify-content: center;
  height: 38px;
  padding: 0;
  background: transparent;
  border: none;
  border-radius: 6px;
  cursor: pointer;
}
.bm-grid-btn:hover {
  background: var(--bg-hover);
}
.bm-grid-btn.is-active {
  background: var(--primary-soft);
}
.bm-list {
  display: flex;
  flex-direction: column;
  gap: 1px;
  padding: 0 2px 2px;
}
.bm-row-wrap {
  position: relative;
}
.bm-row {
  display: flex;
  align-items: center;
  gap: 10px;
  width: 100%;
  height: 34px;
  padding: 0 8px;
  font-size: 13px;
  color: var(--text-primary);
  text-align: left;
  background: transparent;
  border: none;
  border-radius: 6px;
  cursor: pointer;
}
.bm-row:hover,
.bm-row.is-open {
  background: var(--bg-hover);
}
.bm-row.is-danger:hover {
  color: #dc2626;
  background: #fef2f2;
}
.bm-row-title {
  flex: 1;
  min-width: 0;
  overflow: hidden;
  white-space: nowrap;
  text-overflow: ellipsis;
}
.bm-chevron {
  display: inline-flex;
  color: var(--text-disabled);
}
.bm-chevron :deep(svg),
.bm-icon :deep(svg) {
  width: 17px;
  height: 17px;
}
.bm-icon {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  width: 20px;
  height: 20px;
  border-radius: 4px;
  color: var(--text-secondary);
}
.bm-icon.tone-blue {
  color: #2563eb;
}
.bm-icon.tone-green {
  color: #0d9488;
}
.bm-icon.tone-orange {
  color: #ea580c;
}
.bm-icon.tone-purple {
  color: #7c3aed;
}
/* 二级菜单：fixed 定位，贴在父行右侧（坐标由 placeSub 算） */
.bm-sub {
  position: fixed;
  z-index: 1301;
  width: 264px;
  padding: 6px;
  background: var(--bg-elevated);
  border: 1px solid var(--border-color);
  border-radius: 10px;
  box-shadow:
    0 16px 40px rgba(15, 23, 42, 0.16),
    0 2px 8px rgba(15, 23, 42, 0.08);
}
.bm-sub-title {
  margin: 4px 8px 6px;
  font-size: 12px;
  line-height: 16px;
  color: var(--text-muted);
}
.bm-sub-title + .bm-swatches {
  margin-bottom: 6px;
}
.bm-sub-row {
  height: 32px;
  padding: 0 8px;
}
.bm-swatches {
  display: flex;
  flex-wrap: wrap;
  gap: 6px;
  padding: 0 8px 4px;
}
.bm-swatch {
  width: 18px;
  height: 18px;
  padding: 0;
  border: 1px solid rgba(15, 23, 42, 0.12);
  border-radius: 5px;
  cursor: pointer;
}
.bm-swatch:hover {
  transform: scale(1.12);
}
</style>
