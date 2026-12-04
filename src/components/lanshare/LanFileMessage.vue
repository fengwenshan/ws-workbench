<script setup lang="ts">
import { computed, onBeforeUnmount, ref, watch } from 'vue'
import { message as antMessage } from 'ant-design-vue'
import { type ChatMessage, type SendProgress } from '@/api/lanshare'
import { openFile, revealPath, fileExists } from '@/api/system'
import { formatBytes } from '@/components/cleaner/format'
import { loadLanShareImagePreview } from './imagePreviewCache'

/**
 * 聊天里的文件消息（设计 §2.2）。
 *
 * 两种展示，按「本机还有没有这个文件」分流：
 * - 图片且本机还有原图 → 微信式纯图气泡（不套卡片、不显示文件名大小），点开全窗口大图；
 * - 其余情况 → 文件卡：图标 + 文件名 + 大小，分隔线下方左侧状态、右侧胶囊按钮。
 *
 * 文件不在本机时（删除附件 / 手动删了）状态写「已删除」，只留「打开文件夹」——
 * 后端 `reveal_path` 定位不到文件会退到最近存在的上级目录，所以这条仍有意义。
 * 局域网直传没有服务器，所以没有「查收 / 下载」这类云端语义。
 *
 * 进度用 `transfer_id + file_index` 从父组件的 map 里取，
 * 消息状态（sending / sent / failed / received）仍以落库消息为准。
 */
const props = defineProps<{
  message: ChatMessage
  /** 对应的实时发送进度；还没收到进度事件时为 null */
  progress: SendProgress | null
}>()

const emit = defineEmits<{
  retry: [message: ChatMessage]
  /** 已经发过的文件再发一次：父组件直接用本机路径走 send_files */
  resend: [message: ChatMessage]
}>()

function errText(err: unknown): string {
  if (typeof err === 'string') return err
  if (err instanceof Error) return err.message
  return String(err)
}

const isSending = computed(
  () => props.message.direction === 'out' && props.message.status === 'sending',
)
const isFailed = computed(() => props.message.status === 'failed')
/** 本机收到的文件被「删除附件」清掉：文件卡只显示「已删除」 */
const isDeleted = computed(() => props.message.status === 'deleted')
const hasPath = computed(() => !!props.message.file_path)
/** 已落盘（发出成功 / 接收成功）：文件本来该在本机，要查一次真实存在性 */
const shouldBeOnDisk = computed(
  () => props.message.status === 'sent' || props.message.status === 'received',
)

/** 本机文件状态：checking 还没查出来 / present 在 / missing 已经没了 */
type LocalPresence = 'checking' | 'present' | 'missing'
const localPresence = ref<LocalPresence>('checking')
const previewSrc = ref<string | null>(null)
const viewerOpen = ref(false)

/** 图片扩展名白名单：后端预览命令也只认这几类，认不出就当普通文件 */
const IMAGE_FILE_RE = /\.(png|jpe?g|gif|webp|bmp)$/i
const isImage = computed(() => IMAGE_FILE_RE.test(props.message.file_name || ''))

/**
 * 查一次本机文件还在不在（消息落盘 / 路径变了才重查）。
 * 图片顺手把预览读出来：读到了就说明文件在，省一次 stat；
 * 读不到再补一次存在性判断——超过 20MB 的图只是不预览，文件本身还在。
 */
let presenceSeq = 0
watch(
  () => (hasPath.value && shouldBeOnDisk.value ? props.message.file_path : ''),
  async (path) => {
    const seq = ++presenceSeq
    previewSrc.value = null
    viewerOpen.value = false
    if (!path) {
      localPresence.value = 'missing'
      return
    }
    localPresence.value = 'checking'
    if (isImage.value) {
      const url = await loadLanShareImagePreview(path)
      if (seq !== presenceSeq) return
      previewSrc.value = url
      if (url) {
        localPresence.value = 'present'
        return
      }
    }
    const exists = await fileExists(path).catch(() => false)
    if (seq !== presenceSeq) return
    localPresence.value = exists ? 'present' : 'missing'
  },
  { immediate: true },
)

/**
 * 本机已经没有这个文件了：
 * 删除附件写的是 status=deleted；手动删掉文件时 status 仍是 sent / received，
 * 靠上面的存在性检查兜住，两种情况都按「已删除」展示。
 */
const fileGone = computed(
  () =>
    hasPath.value &&
    (isDeleted.value || (shouldBeOnDisk.value && localPresence.value === 'missing')),
)
/** 打开文件：只有文件真的还在才给，避免点了弹「文件不存在」 */
const canOpen = computed(() => hasPath.value && shouldBeOnDisk.value && !fileGone.value)
/** 打开文件夹：文件没了也保留（退到上级目录），所以和 canOpen 分开判断 */
const canReveal = computed(() => hasPath.value && (canOpen.value || fileGone.value))
/** 已发送且本机源文件还在：直接再发一份，不用重新选文件 */
const canResend = computed(
  () =>
    props.message.direction === 'out' &&
    props.message.status === 'sent' &&
    localPresence.value === 'present',
)
/** 图片纯气泡：本机有原图且预览读出来了 */
const showImageBubble = computed(
  () => isImage.value && !fileGone.value && !!previewSrc.value,
)
/** 还没查完：先占个位，避免先闪一下文件卡再变成图片 */
const showImageSkeleton = computed(
  () =>
    isImage.value &&
    hasPath.value &&
    shouldBeOnDisk.value &&
    localPresence.value === 'checking',
)

function closeViewer() {
  viewerOpen.value = false
}

function onViewerKeydown(event: KeyboardEvent) {
  if (event.key === 'Escape') closeViewer()
}

watch(viewerOpen, (open) => {
  if (open) window.addEventListener('keydown', onViewerKeydown)
  else window.removeEventListener('keydown', onViewerKeydown)
})

onBeforeUnmount(() => window.removeEventListener('keydown', onViewerKeydown))

const percent = computed(() => {
  const p = props.progress
  if (!p) return 0
  if (p.total_bytes <= 0) return p.done && !p.error ? 100 : 0
  return Math.min(100, Math.max(0, Math.floor((p.sent_bytes / p.total_bytes) * 100)))
})

const stateText = computed(() => {
  if (fileGone.value) return '已删除'
  switch (props.message.status) {
    case 'deleted':
      return '已删除'
    case 'failed':
      // 接收失败的 in 消息后端目前不会写库；这里按方向兜底，别把接收失败写成「发送失败」
      return props.message.direction === 'in' ? '接收失败' : '发送失败'
    case 'received':
      return '已保存'
    case 'sending':
      // 有进度事件时带上百分比；文件刚建出来、还没开始传时只显示「发送中」
      return props.progress ? `发送中 ${percent.value}%` : '发送中'
    default:
      return '已发送'
  }
})

async function openFileAction() {
  const path = props.message.file_path
  if (!path) return
  try {
    await openFile(path)
  } catch (err) {
    antMessage.error(`打开文件失败：${errText(err)}`)
  }
}

/**
 * 「打开文件夹」= 在文件管理器里定位并选中这个文件（不是只打开目录），
 * 和打包产物的「在 Finder / 资源管理器中显示」共用后端 `reveal_path` 一份实现。
 * 文件已被删除时后端退到最近存在的上级目录打开。
 */
async function openFolderAction() {
  const path = props.message.file_path
  if (!path) return
  try {
    await revealPath(path)
  } catch (err) {
    antMessage.error(`打开文件夹失败：${errText(err)}`)
  }
}
</script>

<template>
  <!-- 图片且本机还有原图：微信式纯图气泡，点开大图 -->
  <button
    v-if="showImageBubble"
    class="image-bubble"
    type="button"
    :title="`查看大图：${message.file_name || '图片'}`"
    @click="viewerOpen = true"
  >
    <img
      :src="previewSrc || ''"
      :alt="message.file_name || '图片预览'"
      @error="previewSrc = null"
    />
  </button>
  <div v-else-if="showImageSkeleton" class="image-bubble is-loading" aria-hidden="true"></div>

  <div v-else class="file-card" :class="{ 'is-failed': isFailed, 'is-deleted': fileGone }">
    <div class="file-card-main">
      <span class="file-icon">
        <!-- 蓝色文档图标（大号） -->
        <svg
          viewBox="0 0 24 24"
          fill="none"
          stroke="currentColor"
          stroke-width="1.6"
          stroke-linecap="round"
          stroke-linejoin="round"
          aria-hidden="true"
        >
          <path d="M14 3H8a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h8a2 2 0 0 0 2-2V9z" />
          <path d="M14 3v6h6" />
        </svg>
      </span>
      <div class="file-meta">
        <span class="file-name" :title="message.file_name || ''">
          {{ message.file_name || '未命名文件' }}
        </span>
        <span class="file-sub">
          {{ formatBytes(message.file_size ?? 0) }}
          <template v-if="(message.file_total ?? 1) > 1">
            · 第 {{ (message.file_index ?? 0) + 1 }}/{{ message.file_total }} 个
          </template>
        </span>
      </div>
    </div>

    <!-- 底部分隔线：左侧状态，右侧胶囊按钮 -->
    <div class="file-foot">
      <div class="file-state">
        <span
          class="state-text"
          :class="{ 'is-primary': isSending, 'is-danger': isFailed, 'is-muted': fileGone }"
        >
          {{ stateText }}
        </span>
        <!-- 发送中：细进度条跟在状态下面；失败时把原因压成一行，完整内容在 title 里 -->
        <div v-if="isSending" class="progress">
          <div class="progress-fill" :style="{ width: percent + '%' }"></div>
        </div>
        <span v-else-if="isFailed" class="state-error" :title="message.error || ''">
          {{ message.error || '传输中断，请重试' }}
        </span>
      </div>
      <div class="file-actions">
        <button v-if="canOpen" class="pill-btn" type="button" @click="openFileAction">打开</button>
        <!-- 文件已不在本机时只剩这一项：定位不到就退到上级目录 -->
        <button v-if="canReveal" class="pill-btn" type="button" @click="openFolderAction">
          打开文件夹
        </button>
        <!-- 已发送 + 本机源文件还在：直接再发一份，不用重新选文件 -->
        <button
          v-if="canResend"
          class="pill-btn"
          type="button"
          title="用本机文件再发一次"
          @click="emit('resend', message)"
        >
          重发
        </button>
        <!-- 接收失败没有可重试的本地源文件；只有 out 失败才给重试 -->
        <button
          v-if="isFailed && message.direction === 'out'"
          class="pill-btn is-primary"
          type="button"
          title="重新发送"
          @click="emit('retry', message)"
        >
          重试
        </button>
      </div>
    </div>
  </div>

  <!-- 大图预览：点遮罩 / Esc 关闭，不额外引入图片查看器依赖 -->
  <Teleport to="body">
    <div v-if="viewerOpen && previewSrc" class="image-viewer" @click="closeViewer">
      <img :src="previewSrc" :alt="message.file_name || '图片预览'" @click.stop />
      <button class="image-viewer-close" type="button" aria-label="关闭预览" @click="closeViewer">
        ×
      </button>
    </div>
  </Teleport>
</template>

<style scoped>
/* 文件卡：白底 12px 圆角 + 阴影分层（与消息气泡同一套 elevation），小窗收到容器宽度内 */
.file-card {
  width: 320px;
  max-width: 100%;
  border: 1px solid var(--border-color);
  border-radius: var(--radius-lg);
  background: var(--bg-primary);
  overflow: hidden;
}
.file-card.is-failed {
  border-color: rgba(239, 68, 68, 0.35);
}
/* 已删除：整卡降饱和，文件内容已经不在了，只留历史记录 */
.file-card.is-deleted {
  background: var(--bg-readonly);
}
.file-card.is-deleted .file-icon {
  background: var(--bg-tag);
  color: var(--text-muted);
}

/* 图片消息：微信式纯图气泡，不套卡片外壳；长截图压高度，宽图压宽度 */
.image-bubble {
  display: block;
  max-width: min(280px, 100%);
  padding: 0;
  border: none;
  border-radius: var(--radius-md);
  background: var(--bg-secondary);
  overflow: hidden;
  line-height: 0;
  cursor: zoom-in;
}
.image-bubble img {
  display: block;
  width: auto;
  height: auto;
  max-width: 100%;
  max-height: 360px;
  border-radius: var(--radius-md);
}
/* 存在性还没查完：占位块，避免先闪一下文件卡再变成图片 */
.image-bubble.is-loading {
  width: 160px;
  height: 110px;
  cursor: default;
}

.file-card-main {
  display: flex;
  align-items: center;
  gap: 12px;
  padding: 12px 12px 12px;
}
.file-icon {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  width: 40px;
  height: 40px;
  flex-shrink: 0;
  border-radius: var(--radius-md);
  background: rgba(59, 130, 246, 0.1);
  color: var(--primary);
}
.file-icon svg {
  width: 22px;
  height: 22px;
}
.file-meta {
  flex: 1;
  min-width: 0;
  display: flex;
  flex-direction: column;
  gap: 4px;
}
.file-name {
  font-size: 13px;
  font-weight: 600;
  color: var(--text-primary);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
.file-sub {
  font-size: 12px;
  color: var(--text-muted);
}

.file-foot {
  display: flex;
  align-items: center;
  gap: 8px;
  padding: 8px 12px;
  background: var(--bg-secondary);
}
.file-state {
  flex: 1;
  min-width: 0;
  display: flex;
  flex-direction: column;
  gap: 4px;
}
.state-text {
  font-size: 12px;
  color: var(--text-secondary);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
.state-text.is-primary {
  color: var(--primary);
}
.state-text.is-danger {
  color: var(--danger);
}
.state-text.is-muted {
  color: var(--text-muted);
}
.state-error {
  font-size: 12px;
  color: var(--danger);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
.progress {
  width: 120px;
  max-width: 100%;
  height: 3px;
  border-radius: var(--radius-sm);
  background: var(--bg-readonly);
  overflow: hidden;
}
.progress-fill {
  height: 100%;
  border-radius: var(--radius-sm);
  background: var(--primary);
  transition: width 0.25s ease;
}

.file-actions {
  flex-shrink: 0;
  display: flex;
  align-items: center;
  gap: 8px;
}
.pill-btn {
  padding: 4px 12px;
  border: 1px solid var(--border-color);
  border-radius: var(--radius-sm);
  background: var(--bg-primary);
  color: var(--text-secondary);
  font-size: 12px;
  line-height: 1.6;
  white-space: nowrap;
  cursor: pointer;
  transition: color 0.15s, border-color 0.15s, background 0.15s;
}
.pill-btn:hover {
  border-color: var(--primary);
  color: var(--primary);
}
.pill-btn.is-primary {
  border-color: var(--primary);
  color: var(--primary);
}

/* 大图预览：铺满窗口的遮罩，图片按比例缩到视口内 */
.image-viewer {
  position: fixed;
  inset: 0;
  z-index: 3000;
  display: flex;
  align-items: center;
  justify-content: center;
  padding: 32px;
  background: rgba(15, 23, 42, 0.82);
  cursor: zoom-out;
}
.image-viewer img {
  max-width: 92vw;
  max-height: 88vh;
  border-radius: var(--radius-md);
  box-shadow: 0 24px 64px rgba(0, 0, 0, 0.45);
  object-fit: contain;
  cursor: default;
}
.image-viewer-close {
  position: absolute;
  top: 16px;
  right: 20px;
  width: 32px;
  height: 32px;
  border: none;
  border-radius: 50%;
  background: rgba(255, 255, 255, 0.16);
  color: #fff;
  font-size: 20px;
  line-height: 1;
  cursor: pointer;
}
.image-viewer-close:hover {
  background: rgba(255, 255, 255, 0.28);
}
</style>
