<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, watch } from 'vue'
import { MenuOutlined, PaperClipOutlined } from '@ant-design/icons-vue'
import NoteEditor from './NoteEditor.vue'
import NoteSidebar from './NoteSidebar.vue'
import NoteOutline from './note/NoteOutline.vue'
import type { LogLevel } from '@/types'
import { parseNoteAssets } from '@/utils/note-assets'
import { parseNoteHeadings } from '@/utils/note-text'

/**
 * 笔记工作区：左侧大纲列 + 正文 + 右下附件浮层。
 *
 * - 左侧：大纲是**布局里的常驻列**（飞书式），展开时占 232px 把正文往右推；
 *   无底色、无边框（和正文同底），靠留白区分。
 *   收起时整列不渲染、不占位，只在正文左上角浮一个透明底的 ☰，需要时才点。
 * - 右下角：附件（不占一列）。鼠标悬停按钮 / 面板即展开，移出整个浮层后延迟 180ms 收起；
 *   点按钮可把面板钉住，钉住后只有「收起」按钮、Esc、点面板外才关。
 *
 * 弹出类 UI（Modal / 下拉 / 气泡）是 teleport 到 body 的，点它们不算「点了面板外」，
 * 否则重命名 / 删除确认一弹出来面板就被关掉了。
 */
const props = defineProps<{
  note: string
  /** 设置里配置的全局上传目录（null 表示 App 私有目录） */
  defaultUploadDir: string | null
}>()

const emit = defineEmits<{
  update: [note: string]
  log: [level: LogLevel, message: string]
}>()

const markdown = ref(props.note ?? '')
const floatOpen = ref(false)
const floatPinned = ref(false)
const floatRef = ref<HTMLElement | null>(null)
const editorRef = ref<InstanceType<typeof NoteEditor> | null>(null)

/** 左侧大纲列：默认收起成窄轨 */
const outlineOpen = ref(false)
/** 正文当前读到的标题（编辑器按滚动位置算好回传），大纲用它做高亮 */
const activeHeading = ref(-1)

function onActiveHeading(index: number) {
  activeHeading.value = index
}

let hideTimer: number | undefined

// 外部（切换实体 / 配置回写）传入新笔记时同步本地与编辑器
watch(
  () => props.note,
  (value) => {
    const next = value ?? ''
    if (next === markdown.value) return
    markdown.value = next
    editorRef.value?.setMarkdown(next)
  },
)

const assetCount = computed(() => parseNoteAssets(markdown.value).length)
/** 正文里有没有标题:没有标题的笔记没有大纲可展开,左侧不显示展开 icon */
const hasHeadings = computed(() => parseNoteHeadings(markdown.value).length > 0)

function onEditorUpdate(value: string) {
  markdown.value = value
  emit('update', value)
}

/** 输入过程中同步最新正文（不落盘），避免侧栏拿到 500ms 前的旧内容 */
function onEditorChange(value: string) {
  markdown.value = value
}

/** 侧栏改正文（重命名 alt / 删除资源）：同步编辑器并立即落盘，避免再次防抖 */
function onSidebarUpdate(next: string) {
  if (next === markdown.value) return
  markdown.value = next
  editorRef.value?.setMarkdown(next)
  emit('update', next)
}

function scrollToHeading(index: number) {
  editorRef.value?.scrollToHeading(index)
}

// ========== 左侧大纲列 ==========
function toggleOutline() {
  outlineOpen.value = !outlineOpen.value
}

function onLog(level: LogLevel, message: string) {
  emit('log', level, message)
}

// ========== 悬浮面板 ==========
function openFloat() {
  if (hideTimer) {
    window.clearTimeout(hideTimer)
    hideTimer = undefined
  }
  floatOpen.value = true
}

function scheduleClose() {
  if (floatPinned.value) return
  if (hideTimer) window.clearTimeout(hideTimer)
  hideTimer = window.setTimeout(() => {
    hideTimer = undefined
    floatOpen.value = false
  }, 180)
}

function closeFloat() {
  if (hideTimer) {
    window.clearTimeout(hideTimer)
    hideTimer = undefined
  }
  floatOpen.value = false
  floatPinned.value = false
}

function toggleFloat() {
  if (floatOpen.value && floatPinned.value) {
    closeFloat()
    return
  }
  floatPinned.value = true
  openFloat()
}

function onDocumentMouseDown(event: MouseEvent) {
  if (!floatOpen.value) return
  const target = event.target as Node | null
  if (!target) return
  // teleport 出去的弹层不属于「面板外」
  const inOverlay =
    target instanceof Element &&
    target.closest('.ant-modal-root, .ant-dropdown, .ant-popover, .ant-tooltip')
  if (inOverlay) return
  if (floatOpen.value && !floatRef.value?.contains(target)) closeFloat()
}

function onKeydown(event: KeyboardEvent) {
  if (event.key !== 'Escape') return
  if (floatOpen.value) closeFloat()
}

onMounted(() => {
  document.addEventListener('mousedown', onDocumentMouseDown, true)
  document.addEventListener('keydown', onKeydown)
})

onBeforeUnmount(() => {
  if (hideTimer) window.clearTimeout(hideTimer)
  document.removeEventListener('mousedown', onDocumentMouseDown, true)
  document.removeEventListener('keydown', onKeydown)
})
</script>

<template>
  <div class="note-workspace">
    <!-- 左侧大纲列：展开时占一列把正文推右（无底色、无边框，和正文同底）；
         收起时整列不渲染，只在正文左上角留一个无底色的按钮，不占位 -->
    <aside v-if="outlineOpen" class="note-outline-col">
      <NoteOutline
        :markdown="markdown"
        :active-index="activeHeading"
        @scroll-to-heading="scrollToHeading"
        @close="toggleOutline"
      />
    </aside>

    <div class="note-main">
      <NoteEditor
        ref="editorRef"
        :note="markdown"
        :default-upload-dir="defaultUploadDir"
        @update="onEditorUpdate"
        @change="onEditorChange"
        @active-heading="onActiveHeading"
        @log="onLog"
      />

      <!-- 收起时的大纲入口：浮在正文左上角，透明底，不占位。
           没有标题的笔记没有大纲可展开,不渲染 -->
      <button
        v-if="!outlineOpen && hasHeadings"
        type="button"
        class="note-outline-open"
        aria-label="展开大纲"
        @click="toggleOutline"
      >
        <MenuOutlined />
      </button>

      <!-- 右下角悬浮入口 + 附件面板：按钮无边框，面板浮在正文之上 -->
      <div
        ref="floatRef"
        class="note-float"
        :class="{ 'is-open': floatOpen, 'is-pinned': floatPinned }"
      >
        <div
          class="note-float__panel"
          @mouseenter="openFloat"
          @mouseleave="scheduleClose"
        >
          <NoteSidebar
            :markdown="markdown"
            @update-markdown="onSidebarUpdate"
            @collapse="closeFloat"
            @log="onLog"
          />
        </div>
        <button
          type="button"
          class="note-float__trigger"
          aria-label="附件"
          @mouseenter="openFloat"
          @mouseleave="scheduleClose"
          @click="toggleFloat"
        >
          <PaperClipOutlined />
          <span>附件</span>
          <span v-if="assetCount > 0" class="note-float__count">{{ assetCount }}</span>
        </button>
      </div>
    </div>
  </div>
</template>

<style scoped>
.note-workspace {
  display: flex;
  height: 100%;
  min-height: 0;
}
.note-main {
  position: relative;
  display: flex;
  flex-direction: column;
  flex: 1;
  min-width: 0;
  min-height: 0;
}

/* ===== 左侧大纲列（占位、无底色，和正文同底） ===== */
.note-outline-col {
  display: flex;
  flex-direction: column;
  flex: 0 0 200px;
  width: 200px;
  min-height: 0;
  overflow: hidden;
  animation: note-outline-in 0.14s ease;
}
@keyframes note-outline-in {
  from {
    opacity: 0;
    transform: translateX(-6px);
  }
}
/* 收起后的入口：浮在正文左上角，透明底、无边框，hover 只把图标变蓝（不铺背景）。
   图标左沿要和页签「笔记」的左边缘落在同一条竖线上：`.detail-panel` 的 20px
   内边距就是那条线，所以按钮左移 1px、图标在按钮里靠左排（居中会把线推右 4px）。 */
.note-outline-open {
  position: absolute;
  top: 6px;
  left: -1px;
  z-index: 5;
  display: inline-flex;
  align-items: center;
  justify-content: flex-start;
  width: 28px;
  height: 28px;
  padding: 0;
  font-size: 16px;
  line-height: 1;
  color: var(--text-muted);
  background: transparent;
  border: none;
  border-radius: var(--radius-md);
  cursor: pointer;
  transition: color 0.15s;
}
.note-outline-open:hover {
  color: var(--primary);
  background: transparent;
}
.note-outline-open:focus-visible {
  outline: none;
  color: var(--primary);
  background: transparent;
  box-shadow: 0 0 0 2px var(--primary-soft);
}

/* ===== 悬浮入口 ===== */
.note-float {
  position: absolute;
  right: 10px;
  bottom: 34px;
  z-index: 20;
  display: flex;
  flex-direction: column;
  align-items: flex-end;
  gap: 8px;
  /* 容器本身不挡鼠标，只有按钮和面板可点 */
  pointer-events: none;
}
.note-float__trigger {
  display: inline-flex;
  align-items: center;
  gap: 5px;
  height: 28px;
  padding: 0 10px;
  font-size: 12px;
  line-height: 1;
  color: var(--text-secondary);
  background: var(--bg-elevated);
  border: none;
  border-radius: 14px;
  box-shadow: 0 1px 3px rgba(15, 23, 42, 0.1), 0 0 0 1px rgba(15, 23, 42, 0.04);
  cursor: pointer;
  pointer-events: auto;
  transition: color 0.15s, box-shadow 0.15s;
}
.note-float__trigger:hover,
.note-float.is-open .note-float__trigger {
  color: var(--primary);
  box-shadow: 0 2px 8px rgba(15, 23, 42, 0.14), 0 0 0 1px rgba(15, 23, 42, 0.05);
}
.note-float__count {
  min-width: 15px;
  padding: 0 4px;
  border-radius: 8px;
  font-size: 11px;
  line-height: 15px;
  text-align: center;
  color: var(--on-primary);
  background: var(--primary);
}
.note-float__panel {
  width: 268px;
  /* 内容少时贴着内容走，条目多时封顶并内部滚动 */
  height: auto;
  max-height: min(62vh, 500px);
  overflow: hidden;
  border-radius: var(--radius-lg);
  background: var(--bg-elevated);
  box-shadow: 0 14px 36px rgba(15, 23, 42, 0.16), 0 2px 8px rgba(15, 23, 42, 0.06);
  opacity: 0;
  visibility: hidden;
  transform: translateY(6px);
  pointer-events: none;
  transition: opacity 0.14s ease, transform 0.14s ease, visibility 0.14s;
}
.note-float.is-open .note-float__panel {
  opacity: 1;
  visibility: visible;
  transform: none;
  pointer-events: auto;
}
</style>
