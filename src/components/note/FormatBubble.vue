<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, ref, watch } from 'vue'
import { Dropdown, Input, Menu, MenuItem, Popover, Tooltip } from 'ant-design-vue'
import {
  AlignCenterOutlined,
  AlignLeftOutlined,
  AlignRightOutlined,
  BoldOutlined,
  ClearOutlined,
  CodeOutlined,
  DownOutlined,
  FontColorsOutlined,
  HighlightOutlined,
  ItalicOutlined,
  LinkOutlined,
  MenuOutlined,
  StrikethroughOutlined,
  UnderlineOutlined,
} from '@ant-design/icons-vue'
import { NodeSelection } from '@tiptap/pm/state'
import type { Editor } from '@tiptap/vue-3'
import { CODE_LANGUAGES } from '@/editor/note/extensions'

/**
 * 选区悬浮格式栏（对齐飞书：选中文字后浮在选区上方）。
 *
 * 定位不用 Tiptap 自带的 BubbleMenu，而是拿 `view.coordsAtPos()` 自己算：
 * 面板宽度经常只有几百像素，自带插件的翻转让位不好控，这里按视口夹取、顶上放不下就翻到选区下方。
 *
 * 元素常驻 DOM（隐藏用 visibility），因为要量 `offsetWidth` 才能把气泡居中并夹在视口里。
 */
const props = defineProps<{
  editor: Editor | null
  /** 父级在每次 transaction 时递增，用来刷新按钮状态 */
  tick: number
  /** 滚动时递增，用来重算位置 */
  scrollTick: number
  /** 块菜单打开时隐藏：块菜单会选中整块，格式气泡压上去会互相干扰 */
  suppressed?: boolean
}>()

const TEXT_COLORS = [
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
const HIGHLIGHT_COLORS = [
  '#fef08a',
  '#bbf7d0',
  '#bfdbfe',
  '#fbcfe8',
  '#fed7aa',
  '#e9d5ff',
  '#e5e7eb',
]
/** 气泡与选区之间的间距；贴边时留出的视口安全距离 */
const GAP = 8
const EDGE = 8

const rootRef = ref<HTMLElement | null>(null)
const visible = ref(false)
const pos = ref<{ left: string; top: string; transform: string }>({
  left: '0px',
  top: '0px',
  transform: 'translate(-50%, -100%)',
})
/** 用户点了编辑器外面：本次选区不再弹，等下一次选区变化再放出来 */
let dismissed = false
let frame: number | undefined

function active(name: string, attrs?: Record<string, unknown>): boolean {
  void props.tick
  return props.editor?.isActive(name, attrs) ?? false
}

function place(left: number, top: number, transform: string) {
  pos.value = { left: `${Math.round(left)}px`, top: `${Math.round(top)}px`, transform }
}

function update() {
  frame = undefined
  const editor = props.editor
  const root = rootRef.value
  if (!editor || editor.isDestroyed || !root) {
    visible.value = false
    return
  }
  if (dismissed || !editor.isEditable || props.suppressed) {
    visible.value = false
    return
  }
  const { selection } = editor.state
  // 空选区不弹；选中整张图片这种 NodeSelection 也不弹（那是块的交互，不是格式）
  if (selection.empty || selection instanceof NodeSelection) {
    visible.value = false
    return
  }

  let start: { top: number; bottom: number; left: number; right: number }
  let end: typeof start
  try {
    start = editor.view.coordsAtPos(selection.from)
    end = editor.view.coordsAtPos(selection.to)
  } catch {
    visible.value = false
    return
  }

  const width = root.offsetWidth || 320
  const height = root.offsetHeight || 38
  const selTop = Math.min(start.top, end.top)
  const selBottom = Math.max(start.bottom, end.bottom)
  const centerX = (Math.min(start.left, end.left) + Math.max(start.right, end.right)) / 2

  // 横向夹在正文栏里（气泡飘到侧栏上很难看），栏太窄时退化成视口夹取
  const bounds = editor.view.dom.getBoundingClientRect()
  const minLeft = Math.max(EDGE + width / 2, bounds.left + width / 2)
  const maxLeft = Math.min(window.innerWidth - EDGE - width / 2, bounds.right - width / 2)
  const left = Math.min(Math.max(centerX, minLeft), Math.max(minLeft, maxLeft))

  visible.value = true
  if (selTop - GAP - height >= EDGE) {
    place(left, selTop - GAP, 'translate(-50%, -100%)')
  } else {
    place(left, selBottom + GAP, 'translate(-50%, 0)')
  }
  // 首次显示时宽度还是 0，量到宽高后再校一次
  if (!width) void nextTick(update)
}

function schedule() {
  if (frame !== undefined) return
  frame = window.requestAnimationFrame(update)
}

function dismiss() {
  dismissed = true
  visible.value = false
}

function onSelectionUpdate() {
  dismissed = false
  schedule()
}

function onDocumentMouseDown(event: MouseEvent) {
  if (!visible.value) return
  const target = event.target as Node | null
  if (!target) return
  if (rootRef.value?.contains(target)) return
  if (props.editor?.view.dom.contains(target)) return
  // 下拉 / 弹层是 teleport 到 body 的，点它们不算「点了外面」
  if (target instanceof Element && target.closest('.ant-dropdown, .ant-popover, .ant-tooltip')) return
  dismiss()
}

function onWindowResize() {
  schedule()
}

watch(() => [props.tick, props.scrollTick, props.suppressed], schedule)

watch(
  () => props.editor,
  (editor, previous) => {
    previous?.off('selectionUpdate', onSelectionUpdate)
    editor?.on('selectionUpdate', onSelectionUpdate)
    schedule()
  },
  { immediate: true },
)

onMounted(() => {
  window.addEventListener('resize', onWindowResize)
  document.addEventListener('mousedown', onDocumentMouseDown, true)
  schedule()
})

onBeforeUnmount(() => {
  if (frame !== undefined) window.cancelAnimationFrame(frame)
  window.removeEventListener('resize', onWindowResize)
  document.removeEventListener('mousedown', onDocumentMouseDown, true)
  props.editor?.off('selectionUpdate', onSelectionUpdate)
})

// ========== 块类型 ==========
const blockLabel = computed(() => {
  void props.tick
  const editor = props.editor
  if (!editor) return '正文'
  if (editor.isActive('codeBlock')) return '代码块'
  if (editor.isActive('blockquote')) return '引用'
  for (const level of [1, 2, 3, 4] as const) {
    if (editor.isActive('heading', { level })) return `${['一', '二', '三', '四'][level - 1]}级标题`
  }
  return '正文'
})

function onBlockMenu(info: { key: string | number }) {
  const editor = props.editor
  if (!editor) return
  const key = String(info.key)
  const chain = editor.chain().focus()
  if (key === 'p') chain.setParagraph().run()
  else if (key === 'quote') chain.toggleBlockquote().run()
  else if (key === 'code') chain.toggleCodeBlock().run()
  else chain.setHeading({ level: Number(key.slice(1)) as 1 | 2 | 3 | 4 }).run()
  schedule()
}

// ========== 行内格式 ==========
function toggle(mark: 'bold' | 'italic' | 'underline' | 'strike' | 'code') {
  const editor = props.editor
  if (!editor) return
  const chain = editor.chain().focus()
  if (mark === 'bold') chain.toggleBold().run()
  if (mark === 'italic') chain.toggleItalic().run()
  if (mark === 'underline') chain.toggleUnderline().run()
  if (mark === 'strike') chain.toggleStrike().run()
  if (mark === 'code') chain.toggleCode().run()
  schedule()
}

function clearFormat() {
  props.editor?.chain().focus().unsetAllMarks().clearNodes().run()
  schedule()
}

// ========== 颜色 / 高亮 ==========
function applyTextColor(color: string) {
  props.editor?.chain().focus().setColor(color).run()
  schedule()
}
function clearTextColor() {
  props.editor?.chain().focus().unsetColor().run()
  schedule()
}
function applyHighlight(color: string | null) {
  const editor = props.editor
  if (!editor) return
  if (!color || editor.isActive('highlight', { color })) {
    editor.chain().focus().unsetHighlight().run()
  } else {
    editor.chain().focus().toggleHighlight({ color }).run()
  }
  schedule()
}

// ========== 对齐 ==========
/** 段落 / 标题上的 textAlign 不是 left 时点亮对齐按钮 */
const alignActive = computed(() => {
  void props.tick
  const editor = props.editor
  if (!editor) return false
  const value = (editor.getAttributes('heading').textAlign ??
    editor.getAttributes('paragraph').textAlign) as string | undefined
  return value === 'center' || value === 'right' || value === 'justify'
})

function onAlignMenu(info: { key: string | number }) {
  const editor = props.editor
  if (!editor) return
  const key = String(info.key)
  editor
    .chain()
    .focus()
    .setTextAlign(key === 'justify' ? 'justify' : (key as 'left' | 'center' | 'right'))
    .run()
  schedule()
}

// ========== 链接 ==========
const linkOpen = ref(false)
const linkValue = ref('')

function openLink() {
  const editor = props.editor
  if (!editor) return
  linkValue.value = (editor.getAttributes('link').href as string) || ''
  linkOpen.value = true
}

function confirmLink() {
  const editor = props.editor
  if (!editor) return
  const href = linkValue.value.trim()
  if (!href) {
    editor.chain().focus().extendMarkRange('link').unsetLink().run()
  } else {
    const url = /^[a-z][a-z0-9+.-]*:/i.test(href) ? href : `https://${href}`
    editor.chain().focus().extendMarkRange('link').setLink({ href: url }).run()
  }
  linkOpen.value = false
  schedule()
}

function removeLink() {
  props.editor?.chain().focus().extendMarkRange('link').unsetLink().run()
  linkOpen.value = false
  schedule()
}

// ========== 代码块语言 ==========
const currentLanguage = computed(() => {
  void props.tick
  const language = (props.editor?.getAttributes('codeBlock').language as string) || 'plaintext'
  return CODE_LANGUAGES.find((item) => item.value === language)?.label ?? language
})

function onLanguageMenu(info: { key: string | number }) {
  props.editor?.chain().focus().updateAttributes('codeBlock', { language: String(info.key) }).run()
  schedule()
}
</script>

<template>
  <div
    ref="rootRef"
    class="format-bubble"
    :class="{ 'is-hidden': !visible }"
    :style="{ left: pos.left, top: pos.top, transform: pos.transform }"
  >
    <Dropdown :trigger="['click']" placement="bottomLeft">
      <button type="button" class="fb-btn fb-btn--text" aria-label="块类型">
        <span class="fb-block-label">{{ blockLabel }}</span>
        <DownOutlined class="fb-caret" />
      </button>
      <template #overlay>
        <Menu @click="onBlockMenu">
          <MenuItem key="p">正文</MenuItem>
          <MenuItem key="h1">一级标题</MenuItem>
          <MenuItem key="h2">二级标题</MenuItem>
          <MenuItem key="h3">三级标题</MenuItem>
          <MenuItem key="h4">四级标题</MenuItem>
          <MenuItem key="quote">引用</MenuItem>
          <MenuItem key="code">代码块</MenuItem>
        </Menu>
      </template>
    </Dropdown>

    <span class="fb-divider" />

    <Tooltip title="加粗">
      <button
        type="button"
        class="fb-btn"
        aria-label="加粗"
        :class="{ 'is-active': active('bold') }"
        @click="toggle('bold')"
      >
        <BoldOutlined />
      </button>
    </Tooltip>
    <Tooltip title="斜体">
      <button
        type="button"
        class="fb-btn"
        aria-label="斜体"
        :class="{ 'is-active': active('italic') }"
        @click="toggle('italic')"
      >
        <ItalicOutlined />
      </button>
    </Tooltip>
    <Tooltip title="下划线">
      <button
        type="button"
        class="fb-btn"
        aria-label="下划线"
        :class="{ 'is-active': active('underline') }"
        @click="toggle('underline')"
      >
        <UnderlineOutlined />
      </button>
    </Tooltip>
    <Tooltip title="删除线">
      <button
        type="button"
        class="fb-btn"
        aria-label="删除线"
        :class="{ 'is-active': active('strike') }"
        @click="toggle('strike')"
      >
        <StrikethroughOutlined />
      </button>
    </Tooltip>
    <Tooltip title="行内代码">
      <button
        type="button"
        class="fb-btn"
        aria-label="行内代码"
        :class="{ 'is-active': active('code') }"
        @click="toggle('code')"
      >
        <CodeOutlined />
      </button>
    </Tooltip>

    <span class="fb-divider" />

    <Popover trigger="click" placement="bottom" :arrow="false">
      <template #content>
        <div class="fb-color-panel">
          <p class="fb-color-title">文字颜色</p>
          <div class="fb-color-grid">
            <button
              v-for="color in TEXT_COLORS"
              :key="color"
              type="button"
              class="fb-color-dot"
              :style="{ background: color }"
              :title="color"
              @click="applyTextColor(color)"
            />
          </div>
          <button type="button" class="fb-color-reset" @click="clearTextColor">恢复默认颜色</button>
        </div>
      </template>
      <button type="button" class="fb-btn" aria-label="文字颜色" title="文字颜色">
        <FontColorsOutlined />
      </button>
    </Popover>

    <Popover trigger="click" placement="bottom" :arrow="false">
      <template #content>
        <div class="fb-color-panel">
          <p class="fb-color-title">背景高亮</p>
          <div class="fb-color-grid">
            <button
              v-for="color in HIGHLIGHT_COLORS"
              :key="color"
              type="button"
              class="fb-color-dot fb-color-dot--hl"
              :style="{ background: color }"
              :title="color"
              @click="applyHighlight(color)"
            />
          </div>
          <button type="button" class="fb-color-reset" @click="applyHighlight(null)">清除高亮</button>
        </div>
      </template>
      <button
        type="button"
        class="fb-btn"
        aria-label="背景高亮"
        title="背景高亮"
        :class="{ 'is-active': active('highlight') }"
      >
        <HighlightOutlined />
      </button>
    </Popover>

    <Popover
      v-model:open="linkOpen"
      trigger="click"
      placement="bottom"
      :arrow="false"
      overlay-class-name="fb-link-popover"
    >
      <template #content>
        <div class="fb-link-panel">
          <Input
            v-model:value="linkValue"
            size="small"
            placeholder="粘贴或输入链接地址"
            @press-enter="confirmLink"
          />
          <div class="fb-link-actions">
            <button type="button" class="fb-link-btn" @click="removeLink">移除</button>
            <button type="button" class="fb-link-btn is-primary" @click="confirmLink">确定</button>
          </div>
        </div>
      </template>
      <button
        type="button"
        class="fb-btn"
        aria-label="链接"
        title="链接"
        :class="{ 'is-active': active('link') }"
        @click="openLink"
      >
        <LinkOutlined />
      </button>
    </Popover>

    <Dropdown :trigger="['click']" placement="bottomLeft">
      <button
        type="button"
        class="fb-btn"
        aria-label="对齐"
        title="对齐"
        :class="{ 'is-active': alignActive }"
      >
        <AlignLeftOutlined />
      </button>
      <template #overlay>
        <Menu @click="onAlignMenu">
          <MenuItem key="left"><AlignLeftOutlined /> 左对齐</MenuItem>
          <MenuItem key="center"><AlignCenterOutlined /> 居中</MenuItem>
          <MenuItem key="right"><AlignRightOutlined /> 右对齐</MenuItem>
          <MenuItem key="justify"><MenuOutlined /> 两端对齐</MenuItem>
        </Menu>
      </template>
    </Dropdown>

    <Tooltip title="清除格式">
      <button type="button" class="fb-btn" aria-label="清除格式" @click="clearFormat">
        <ClearOutlined />
      </button>
    </Tooltip>

    <Dropdown v-if="active('codeBlock')" :trigger="['click']" placement="bottomLeft">
      <button type="button" class="fb-btn fb-btn--text fb-lang">
        <span>{{ currentLanguage }}</span>
        <DownOutlined class="fb-caret" />
      </button>
      <template #overlay>
        <Menu class="fb-lang-menu" @click="onLanguageMenu">
          <MenuItem v-for="item in CODE_LANGUAGES" :key="item.value">
            {{ item.label }}
          </MenuItem>
        </Menu>
      </template>
    </Dropdown>
  </div>
</template>

<style scoped>
.format-bubble {
  position: fixed;
  z-index: 1100;
  display: flex;
  align-items: center;
  gap: 1px;
  height: 38px;
  padding: 0 6px;
  background: var(--bg-elevated);
  border: 1px solid var(--border-color);
  border-radius: 8px;
  box-shadow: 0 6px 18px rgba(15, 23, 42, 0.16);
  transition: opacity 0.1s ease;
}
.format-bubble.is-hidden {
  visibility: hidden;
  opacity: 0;
  pointer-events: none;
}
.fb-divider {
  width: 1px;
  height: 18px;
  margin: 0 4px;
  background: var(--border-color);
  flex-shrink: 0;
}
.fb-btn {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  gap: 3px;
  min-width: 28px;
  height: 28px;
  padding: 0 5px;
  font-size: 14px;
  color: var(--text-secondary);
  background: transparent;
  border: none;
  border-radius: 5px;
  cursor: pointer;
  transition: background 0.12s, color 0.12s;
  flex-shrink: 0;
}
.fb-btn:hover {
  color: var(--text-primary);
  background: var(--bg-hover);
}
.fb-btn.is-active {
  color: var(--primary);
  background: var(--primary-soft);
}
.fb-btn--text {
  font-size: 12.5px;
  padding: 0 7px;
}
.fb-block-label {
  min-width: 38px;
  text-align: left;
  white-space: nowrap;
}
.fb-caret {
  font-size: 10px;
  color: var(--text-muted);
}
.fb-lang {
  max-width: 104px;
}
.fb-lang span {
  overflow: hidden;
  white-space: nowrap;
  text-overflow: ellipsis;
}
</style>

<style>
/* 弹层内容在 Popover 的 teleport 容器里，scoped 样式够不到 */
.fb-link-popover .ant-popover-inner {
  padding: 8px;
}
.fb-link-panel {
  width: 250px;
}
.fb-link-actions {
  display: flex;
  justify-content: flex-end;
  gap: 8px;
  margin-top: 8px;
}
.fb-link-btn {
  height: 26px;
  padding: 0 10px;
  font-size: 12px;
  color: var(--text-secondary);
  background: transparent;
  border: 1px solid var(--border-color);
  border-radius: 5px;
  cursor: pointer;
}
.fb-link-btn.is-primary {
  color: var(--on-primary);
  background: var(--primary);
  border-color: var(--primary);
}
.fb-color-panel {
  width: 188px;
}
.fb-color-title {
  margin: 0 0 8px;
  font-size: 12px;
  color: var(--text-muted);
}
.fb-color-grid {
  display: grid;
  grid-template-columns: repeat(7, 1fr);
  gap: 6px;
}
.fb-color-dot {
  width: 20px;
  height: 20px;
  border: 1px solid rgba(15, 23, 42, 0.12);
  border-radius: 5px;
  cursor: pointer;
}
.fb-color-dot--hl {
  border-radius: 3px;
}
.fb-color-reset {
  width: 100%;
  height: 26px;
  margin-top: 10px;
  font-size: 12px;
  color: var(--text-secondary);
  background: var(--bg-secondary);
  border: 1px solid var(--border-color);
  border-radius: 5px;
  cursor: pointer;
}
.fb-lang-menu {
  max-height: 260px;
  overflow-y: auto;
}
</style>
