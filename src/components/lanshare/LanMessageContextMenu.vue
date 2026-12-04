<script setup lang="ts">
import { computed, nextTick, onMounted, onUnmounted, ref, watch } from 'vue'
import { fileExists } from '@/api/system'
import type { ChatMessage } from '@/api/lanshare'

/**
 * 消息右键菜单（补充需求 14 / 设计 §4）。
 *
 * 和左栏 LanPeerContextMenu 同一套交互：fixed 跟随鼠标、Teleport 到 body 避免被
 * 消息流 overflow 裁掉，打开先按可视区域收边，再监听「点外部 / Esc / 滚动 /
 * 改变窗口大小 / 失焦」关闭。
 *
 * 菜单项：文件消息 + 自己发出的 + 已发送 + 本机源文件还在 → 多一项「重发」
 * （图片消息展示成纯图气泡后没有卡片按钮，重发入口就落在这里）；末尾永远是
 * 「删除消息」，危险色。
 */
const props = defineProps<{
  /** 右键命中的消息 */
  message: ChatMessage
  /** 鼠标位置（clientX / clientY） */
  x: number
  y: number
}>()

const emit = defineEmits<{
  resend: [message: ChatMessage]
  delete: []
  close: []
}>()

/** 本机源文件还在才给「重发」：文件删了点了必然失败，不如不给入口 */
const canResend = ref(false)

const menuRef = ref<HTMLElement | null>(null)
const left = ref(props.x)
const top = ref(props.y)

const menuStyle = computed(() => ({ left: `${left.value}px`, top: `${top.value}px` }))

/** 菜单贴边时往回收，避免超出窗口 */
async function clampToViewport() {
  await nextTick()
  const el = menuRef.value
  if (!el) return
  const margin = 8
  const rect = el.getBoundingClientRect()
  const maxLeft = window.innerWidth - rect.width - margin
  const maxTop = window.innerHeight - rect.height - margin
  left.value = Math.max(margin, Math.min(props.x, maxLeft))
  top.value = Math.max(margin, Math.min(props.y, maxTop))
}

function close() {
  emit('close')
}

function onDelete() {
  emit('delete')
  close()
}

function onResend() {
  emit('resend', props.message)
  close()
}

function onPointerDown(event: PointerEvent) {
  if (menuRef.value?.contains(event.target as Node)) return
  close()
}

function onKeydown(event: KeyboardEvent) {
  if (event.key === 'Escape') close()
}

// 同一个实例会被复用来打开另一条消息：位置 / 贴边按新坐标重算
watch(
  () => [props.x, props.y],
  () => {
    left.value = props.x
    top.value = props.y
    void clampToViewport()
  },
)

onMounted(() => {
  void clampToViewport()
  document.addEventListener('pointerdown', onPointerDown, true)
  document.addEventListener('keydown', onKeydown, true)
  window.addEventListener('scroll', close, true)
  window.addEventListener('resize', close)
  window.addEventListener('blur', close)

  // 只有「自己发出的已发送文件」可能重发，其余消息不用查盘
  const msg = props.message
  if (
    msg.kind === 'file' &&
    msg.direction === 'out' &&
    msg.status === 'sent' &&
    msg.file_path
  ) {
    void fileExists(msg.file_path)
      .then((exists) => {
        canResend.value = exists
      })
      .catch(() => {
        canResend.value = false
      })
  }
})

onUnmounted(() => {
  document.removeEventListener('pointerdown', onPointerDown, true)
  document.removeEventListener('keydown', onKeydown, true)
  window.removeEventListener('scroll', close, true)
  window.removeEventListener('resize', close)
  window.removeEventListener('blur', close)
})
</script>

<template>
  <Teleport to="body">
    <div ref="menuRef" class="ctx-menu" :style="menuStyle" role="menu" @contextmenu.prevent>
      <button v-if="canResend" class="ctx-item" type="button" role="menuitem" @click="onResend">
        <svg
          viewBox="0 0 24 24"
          fill="none"
          stroke="currentColor"
          stroke-width="1.8"
          stroke-linecap="round"
          stroke-linejoin="round"
          aria-hidden="true"
        >
          <path d="M21 12a9 9 0 1 1-3-6.7" />
          <path d="M21 4v6h-6" />
        </svg>
        <span class="ctx-label">重发</span>
      </button>
      <button class="ctx-item is-danger" type="button" role="menuitem" @click="onDelete">
        <svg
          viewBox="0 0 24 24"
          fill="none"
          stroke="currentColor"
          stroke-width="1.8"
          stroke-linecap="round"
          stroke-linejoin="round"
          aria-hidden="true"
        >
          <path d="M3 6h18" />
          <path d="M8 6V4h8v2" />
          <path d="M19 6l-1 14H6L5 6" />
          <path d="M10 11v5M14 11v5" />
        </svg>
        <span class="ctx-label">删除消息</span>
      </button>
    </div>
  </Teleport>
</template>

<style scoped>
.ctx-menu {
  position: fixed;
  z-index: 1050;
  min-width: 140px;
  padding: 4px;
  border: 1px solid var(--border-color);
  border-radius: var(--radius-md);
  background: var(--bg-primary);
  box-shadow: var(--shadow-popover);
  user-select: none;
}

.ctx-item {
  display: flex;
  align-items: center;
  gap: 8px;
  width: 100%;
  padding: 8px 8px;
  border: 0;
  border-radius: 6px;
  background: transparent;
  color: var(--text-primary);
  font-size: 13px;
  line-height: 20px;
  text-align: left;
  cursor: pointer;
}

.ctx-item:hover {
  background: var(--bg-hover);
}

/* 删除是破坏性操作：图标和文字都用危险色，hover 才是红底 */
.ctx-item.is-danger {
  color: var(--danger);
}
.ctx-item.is-danger:hover {
  background: rgba(239, 68, 68, 0.08);
}

.ctx-item svg {
  width: 15px;
  height: 15px;
  flex-shrink: 0;
  color: inherit;
}

.ctx-label {
  flex: 1;
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
</style>
