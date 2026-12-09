<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, watch } from 'vue'
import {
  AlignCenterOutlined,
  AlignLeftOutlined,
  AlignRightOutlined,
} from '@ant-design/icons-vue'
import type { Editor } from '@tiptap/vue-3'
import { NodeSelection } from '@tiptap/pm/state'

/**
 * 图片悬停浮层(对齐飞书):鼠标悬停图片时在图片上方浮出对齐工具栏
 * (靠左 / 居中 / 靠右),点击写图片节点的 data-align 属性,随 HTML 落盘。
 *
 * 结构与 TableOverlay 同模式:document mousemove(capture)建立悬停态,
 * 浮层挂内容容器(`container`,position:relative),坐标用 rect 差值换算,
 * 滚动 / transaction 由父级 tick 触发重算。
 */
const props = defineProps<{
  editor: Editor | null
  container: HTMLElement | null
  /** 父级每次 transaction / 滚动时递增,用来重算位置 */
  tick: number
}>()

interface HoverState {
  /** 图片元素,滚动 / 刷新后重新量位置用 */
  el: HTMLImageElement
  /** 图片的文档位置,执行命令前重建 NodeSelection */
  pos: number
  /** 工具栏位置(相对 container) */
  left: number
  top: number
}

const hover = ref<HoverState | null>(null)

const ALIGNMENTS = [
  { key: 'left', label: '靠左', icon: AlignLeftOutlined },
  { key: 'center', label: '居中', icon: AlignCenterOutlined },
  { key: 'right', label: '靠右', icon: AlignRightOutlined },
] as const

/** 当前悬停图片的对齐态(工具栏按钮高亮用) */
const activeAlign = computed(() => {
  void props.tick
  const current = hover.value
  const editor = props.editor
  if (!current || !editor) return 'left'
  const pos = current.pos
  const node = editor.state.doc.nodeAt(pos)
  if (!node || node.type.name !== 'image') return 'left'
  return (node.attrs.dataAlign as string | undefined) ?? 'left'
})

function toLocal(rect: DOMRect) {
  const base = props.container?.getBoundingClientRect()
  if (!base) return { left: rect.left, top: rect.top }
  return { left: rect.left - base.left, top: rect.top - base.top }
}

/** 图片的文档位置:取不到(DOM 与 doc 短暂不同步)时放弃本次悬停 */
function measureImage(imgEl: HTMLImageElement): HoverState | null {
  const editor = props.editor
  if (!editor) return null
  let pos: number
  try {
    pos = editor.view.posAtDOM(imgEl, 0)
  } catch {
    return null
  }
  const node = editor.state.doc.nodeAt(pos)
  if (!node || node.type.name !== 'image') return null
  const local = toLocal(imgEl.getBoundingClientRect())
  // 工具栏底边压在图片上缘(压线 4px,飞书同款);图片贴容器上缘时往内放,避免被裁
  const toolbarLeft = Math.max(24, local.left + imgEl.getBoundingClientRect().width / 2)
  const toolbarTop = local.top > 56 ? local.top - 36 : local.top + 8
  return { el: imgEl, pos, left: toolbarLeft, top: toolbarTop }
}

function onMouseMove(event: MouseEvent) {
  const editor = props.editor
  if (!editor) return
  const target = event.target
  if (!(target instanceof Element)) return
  // 鼠标在工具栏自己的按钮上时保持现状
  if (rootRef.value?.contains(target)) return
  const imgEl = target.closest('.note-prose img') as HTMLImageElement | null
  // 不在图片上:若悬停的是 resize 把手 / 容器,保持;否则隐藏
  if (!imgEl) {
    if (target.closest('[data-resize-container]')) return
    if (hover.value) hover.value = null
    return
  }
  // 同一张图只重算位置(文档 / 滚动可能变了)
  if (hover.value?.el === imgEl) {
    const next = measureImage(imgEl)
    if (next) hover.value = next
    return
  }
  const next = measureImage(imgEl)
  if (next) hover.value = next
}

function refresh() {
  const current = hover.value
  if (!current) return
  if (!current.el.isConnected) {
    hover.value = null
    return
  }
  const next = measureImage(current.el)
  hover.value = next
}

/** 点击对齐按钮:选中该图(与其他图片操作一致)并写 dataAlign,一次事务 */
function setAlign(align: 'left' | 'center' | 'right') {
  const editor = props.editor
  const current = hover.value
  if (!editor || editor.isDestroyed || !current) return
  try {
    const tr = editor.state.tr
      .setSelection(NodeSelection.create(editor.state.doc, current.pos))
      .setNodeMarkup(current.pos, null, { ...editor.state.doc.nodeAt(current.pos)?.attrs, dataAlign: align })
    editor.view.dispatch(tr)
  } catch (err) {
    console.error('[image-overlay] setAlign failed:', err)
  }
}

/** 鼠标离开编辑器区域(且不在工具栏上)时收起 */
function onMouseLeaveEditor(event: MouseEvent) {
  const editor = props.editor
  if (!editor) return
  const related = event.relatedTarget
  if (related instanceof Node && rootRef.value?.contains(related)) return
  if (related instanceof Node && editor.view.dom.contains(related)) return
  hover.value = null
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
  document.addEventListener('scroll', () => refresh(), true)
})

onBeforeUnmount(() => {
  document.removeEventListener('mousemove', onMouseMove, true)
})
</script>

<template>
  <div v-if="editor" ref="rootRef" class="image-overlay">
    <div v-if="hover" class="image-toolbar" :style="{ left: `${hover.left}px`, top: `${hover.top}px` }">
      <button
        v-for="item in ALIGNMENTS"
        :key="item.key"
        type="button"
        class="image-toolbar__item"
        :class="{ 'is-active': activeAlign === item.key }"
        :title="item.label"
        @mousedown.prevent
        @click="setAlign(item.key)"
      >
        <component :is="item.icon" />
      </button>
    </div>
  </div>
</template>

<style scoped>
.image-overlay {
  position: absolute;
  inset: 0;
  z-index: 12;
  pointer-events: none;
}
/* 白底圆角图标条(对齐飞书):内部分组留竖分隔线,底边压在图片上缘 */
.image-toolbar {
  position: absolute;
  display: flex;
  align-items: center;
  gap: 2px;
  height: 40px;
  padding: 0 6px;
  background: var(--bg-primary);
  border: 1px solid var(--border-color);
  border-radius: 10px;
  box-shadow: var(--shadow-popover);
  transform: translateX(-50%);
  pointer-events: auto;
}
.image-toolbar__item {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  width: 32px;
  height: 32px;
  font-size: 16px;
  color: var(--text-secondary);
  background: transparent;
  border: none;
  border-radius: 6px;
  cursor: pointer;
  transition: background-color 0.12s ease, color 0.12s ease;
}
.image-toolbar__item:hover {
  color: var(--text-primary);
  background: var(--bg-hover);
}
/* 当前对齐态:浅蓝底 + 品牌蓝(飞书选中键同款) */
.image-toolbar__item.is-active {
  color: var(--primary);
  background: var(--primary-soft);
}
/* 分组分隔线:图标组之间的浅灰竖线 */
.image-toolbar__sep {
  width: 1px;
  height: 18px;
  margin: 0 4px;
  background: var(--border-color);
}
</style>
