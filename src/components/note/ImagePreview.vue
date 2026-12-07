<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, watch } from 'vue'
import { message } from 'ant-design-vue'
import {
  CopyOutlined,
  DownloadOutlined,
  LeftOutlined,
  OneToOneOutlined,
  PlusOutlined,
  RightOutlined,
  MinusOutlined,
} from '@ant-design/icons-vue'
import type { LogLevel } from '@/types'

/**
 * 笔记图片全屏预览(对齐飞书/豆包的查看器):
 *
 * - 暗色遮罩 + 居中大图,底部工具栏:◀ n/N ▶ 翻页 | 缩小 百分比 放大 适应窗口 | 复制 下载
 * - 缩放:按钮 ±25%、Ctrl/普通滚轮 ±10%、双击切换 100% ↔ 适应窗口;放大后按住图片拖拽平移
 * - 关闭:右上角 ×、Esc、点遮罩空白
 *
 * 图片地址直接进 <img src>:demo 是 objectURL,应用内是 wst-img 协议按需解密,
 * 两条链路都不落临时文件。复制 / 下载用 fetch → blob,失败给可见提示并记日志。
 */
const props = defineProps<{
  open: boolean
  /** 正文里全部图片地址,预览在其间切换 */
  images: string[]
  /** 初始聚焦第几张(0 起) */
  startIndex: number
}>()

const emit = defineEmits<{
  'update:open': [value: boolean]
  log: [level: LogLevel, message: string]
}>()

const MIN_SCALE = 0.1
const MAX_SCALE = 5
/** 单步缩放:按钮 ±25%,滚轮 ±10% */
const BUTTON_STEP = 0.25
const WHEEL_STEP = 0.1

const index = ref(0)
const broken = ref(false)
const imgRef = ref<HTMLImageElement | null>(null)
/** 图片自然尺寸(适应窗口计算用,加载完成后量) */
const natural = ref<{ width: number; height: number } | null>(null)

const scale = ref(1)
/** 基准缩放:适应窗口的值;双击/切图时回到它 */
const fitScale = ref(1)
/** 平移偏移(以容器中心为原点) */
const offset = ref({ x: 0, y: 0 })
/** 拖拽平移 / 滚轮缩放时关 transition,松手恢复 */
const animating = ref(true)
const dragging = ref(false)
const dragStart = ref({ x: 0, y: 0, ox: 0, oy: 0 })
/** 双击切换记住的缩放(100% ↔ 适应窗口) */
let lastClickTime = 0

const total = computed(() => props.images.length)
const currentSrc = computed(() => props.images[index.value] ?? '')
const percent = computed(() => `${Math.round(scale.value * 100)}%`)
/** 大图直接按缩放后的视觉尺寸渲染,平移由 transform 完成 */
const displaySize = computed(() => {
  const n = natural.value
  if (!n) return {}
  return {
    width: `${Math.round(n.width * scale.value)}px`,
    height: `${Math.round(n.height * scale.value)}px`,
  }
})
const canPrev = computed(() => index.value > 0)
const canNext = computed(() => index.value < total.value - 1)

function close() {
  emit('update:open', false)
}

/** 适应窗口:容器与图片留 80px 呼吸边,超宽图最小缩到 0.1 */
function computeFit() {
  const img = imgRef.value
  if (!img || !natural.value) return
  const view = img.parentElement
  if (!view) return
  const pad = 80
  const ratio = Math.min(
    (view.clientWidth - pad) / natural.value.width,
    (view.clientHeight - pad) / natural.value.height,
    1,
  )
  fitScale.value = Math.max(MIN_SCALE, ratio)
  scale.value = fitScale.value
  offset.value = { x: 0, y: 0 }
}

function clampScale(value: number) {
  return Math.min(MAX_SCALE, Math.max(MIN_SCALE, value))
}

function zoomTo(next: number) {
  scale.value = clampScale(next)
}

function zoomIn() {
  zoomTo(scale.value + BUTTON_STEP)
}

function zoomOut() {
  zoomTo(scale.value - BUTTON_STEP)
}

function fitWindow() {
  computeFit()
}

/** 双击:100% ↔ 适应窗口 */
function onDoubleClick() {
  if (Math.abs(scale.value - 1) < 0.01) zoomTo(fitScale.value)
  else zoomTo(1)
}

function onWheel(event: WheelEvent) {
  event.preventDefault()
  animating.value = false
  zoomTo(scale.value + (event.deltaY > 0 ? -WHEEL_STEP : WHEEL_STEP))
}

function onImageMouseDown(event: MouseEvent) {
  // 只响应左键;拖拽平移时禁用原生图片拖拽
  if (event.button !== 0) return
  event.preventDefault()
  dragging.value = true
  animating.value = false
  dragStart.value = { x: event.clientX, y: event.clientY, ox: offset.value.x, oy: offset.value.y }
}

function onMouseMove(event: MouseEvent) {
  if (!dragging.value) return
  offset.value = {
    x: dragStart.value.ox + (event.clientX - dragStart.value.x),
    y: dragStart.value.oy + (event.clientY - dragStart.value.y),
  }
}

function onMouseUp() {
  dragging.value = false
}

/** 单击(非双击)不做事;双击切换缩放。位移过大说明在平移,不算 */
function onImageClick() {
  const now = Date.now()
  if (now - lastClickTime < 300) return
  lastClickTime = now
}

function prev() {
  if (canPrev.value) index.value -= 1
}

function next() {
  if (canNext.value) index.value += 1
}

function onKeydown(event: KeyboardEvent) {
  if (!props.open) return
  if (event.key === 'Escape') close()
  else if (event.key === 'ArrowLeft') prev()
  else if (event.key === 'ArrowRight') next()
  else if (event.key === '+' || event.key === '=') zoomIn()
  else if (event.key === '-') zoomOut()
  else if (event.key === '0') fitWindow()
}

/** 从地址提取下载文件名:wst-img 没有文件名,用序号兜底 */
function fileNameFor(src: string, fallbackIndex: number): string {
  try {
    const url = new URL(src, 'http://placeholder.local')
    const last = url.pathname.split('/').filter(Boolean).pop()
    if (last && /\.[a-z0-9]+$/i.test(last)) return decodeURIComponent(last)
  } catch {
    // 相对地址或协议解析失败走兜底
  }
  const ext = /\.(png|jpe?g|gif|webp|bmp|svg|avif)/i.exec(src)?.[1] ?? 'png'
  return `图片-${fallbackIndex + 1}.${ext}`
}

async function fetchBlob(src: string): Promise<Blob> {
  const response = await fetch(src)
  if (!response.ok) throw new Error(`HTTP ${response.status}`)
  return response.blob()
}

async function copyImage() {
  try {
    const blob = await fetchBlob(currentSrc.value)
    // ClipboardItem 的键是 MIME 类型(如 image/png),blob.type 就是它
    await navigator.clipboard.write([new ClipboardItem({ [blob.type]: blob })])
    message.success('已复制图片')
  } catch (error) {
    const detail = error instanceof Error ? error.message : String(error)
    message.error('复制失败')
    emit('log', 'error', `图片复制失败: ${detail}`)
  }
}

async function downloadImage() {
  let objectUrl: string | undefined
  try {
    const blob = await fetchBlob(currentSrc.value)
    objectUrl = URL.createObjectURL(blob)
    const name = fileNameFor(currentSrc.value, index.value)
    const link = document.createElement('a')
    link.href = objectUrl
    link.download = name
    link.click()
    message.success('已开始下载')
  } catch (error) {
    const detail = error instanceof Error ? error.message : String(error)
    message.error('下载失败')
    emit('log', 'error', `图片下载失败: ${detail}`)
  } finally {
    if (objectUrl) URL.revokeObjectURL(objectUrl)
  }
}

// 打开 / 切图:重置失败态,等图片量出自然尺寸后适应窗口
watch(
  () => [props.open, index.value] as const,
  ([open]) => {
    broken.value = false
    animating.value = true
    if (open) natural.value = null
  },
)

function onImgLoad() {
  const img = imgRef.value
  if (!img) return
  natural.value = { width: img.naturalWidth, height: img.naturalHeight }
  computeFit()
}

function onImgError() {
  broken.value = true
}

// 打开时定位到调用方指定的图片
watch(
  () => props.open,
  (open) => {
    if (open) index.value = Math.min(Math.max(0, props.startIndex), Math.max(0, props.images.length - 1))
  },
)

onMounted(() => {
  document.addEventListener('keydown', onKeydown)
  document.addEventListener('mousemove', onMouseMove)
  document.addEventListener('mouseup', onMouseUp)
})

onBeforeUnmount(() => {
  document.removeEventListener('keydown', onKeydown)
  document.removeEventListener('mousemove', onMouseMove)
  document.removeEventListener('mouseup', onMouseUp)
})
</script>

<template>
  <Teleport to="body">
    <div v-if="open" class="img-preview-mask">
      <button type="button" class="img-preview-close" title="关闭 (Esc)" @click="close">×</button>

      <!-- 点空白关闭:stage 铺满遮罩,空白点击落在 stage 上(click.self 只放行
           非图片目标);图片自身点击交给缩放/平移,不冒泡关闭 -->
      <div class="img-preview-stage" @wheel="onWheel" @click.self="close">
        <img
          v-if="!broken"
          ref="imgRef"
          :src="currentSrc"
          class="img-preview-image"
          :class="{ 'is-dragging': dragging }"
          :style="{ ...displaySize, transform: `translate(${offset.x}px, ${offset.y}px)`, transition: animating ? 'transform 0.15s ease, width 0.15s ease, height 0.15s ease' : 'none' }"
          draggable="false"
          @load="onImgLoad"
          @error="onImgError"
          @mousedown="onImageMouseDown"
          @click="onImageClick"
          @dblclick="onDoubleClick"
        />
        <div v-else class="img-preview-broken">
          <span>图片无法预览(资源可能已删除)</span>
        </div>
      </div>

      <div class="img-preview-toolbar" @mousedown.prevent>
        <button type="button" class="img-preview-btn" :disabled="!canPrev" title="上一张 (←)" @click="prev">
          <LeftOutlined />
        </button>
        <span class="img-preview-index">{{ index + 1 }}/{{ Math.max(total, 1) }}</span>
        <button type="button" class="img-preview-btn" :disabled="!canNext" title="下一张 (→)" @click="next">
          <RightOutlined />
        </button>
        <span class="img-preview-sep" />
        <button type="button" class="img-preview-btn" title="缩小 (-)" @click="zoomOut">
          <MinusOutlined />
        </button>
        <span class="img-preview-percent">{{ percent }}</span>
        <button type="button" class="img-preview-btn" title="放大 (+)" @click="zoomIn">
          <PlusOutlined />
        </button>
        <button type="button" class="img-preview-btn" title="适应窗口 (0)" @click="fitWindow">
          <OneToOneOutlined />
        </button>
        <span class="img-preview-sep" />
        <button type="button" class="img-preview-btn" title="复制图片" @click="copyImage">
          <CopyOutlined />
        </button>
        <button type="button" class="img-preview-btn" title="下载图片" @click="downloadImage">
          <DownloadOutlined />
        </button>
      </div>
    </div>
  </Teleport>
</template>

<style scoped>
.img-preview-mask {
  position: fixed;
  inset: 0;
  z-index: 1000;
  display: flex;
  align-items: center;
  justify-content: center;
  background: rgba(0, 0, 0, 0.78);
}
.img-preview-close {
  position: absolute;
  top: 16px;
  right: 16px;
  display: flex;
  align-items: center;
  justify-content: center;
  width: 36px;
  height: 36px;
  font-size: 20px;
  color: #fff;
  background: rgba(255, 255, 255, 0.12);
  border: none;
  border-radius: 50%;
  cursor: pointer;
}
.img-preview-close:hover {
  background: rgba(255, 255, 255, 0.22);
}
.img-preview-stage {
  display: flex;
  align-items: center;
  justify-content: center;
  width: 100%;
  height: 100%;
  overflow: hidden;
}
.img-preview-image {
  max-width: none;
  border-radius: 4px;
  box-shadow: 0 12px 48px rgba(0, 0, 0, 0.45);
  cursor: grab;
  user-select: none;
}
.img-preview-image.is-dragging {
  cursor: grabbing;
}
.img-preview-broken {
  display: flex;
  align-items: center;
  justify-content: center;
  font-size: 14px;
  color: rgba(255, 255, 255, 0.7);
}
.img-preview-toolbar {
  position: absolute;
  bottom: 28px;
  left: 50%;
  display: flex;
  align-items: center;
  gap: 6px;
  padding: 8px 12px;
  background: rgba(28, 30, 34, 0.92);
  border-radius: 10px;
  transform: translateX(-50%);
}
.img-preview-btn {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  width: 30px;
  height: 30px;
  font-size: 14px;
  color: rgba(255, 255, 255, 0.88);
  background: transparent;
  border: none;
  border-radius: 6px;
  cursor: pointer;
}
.img-preview-btn:hover:not(:disabled) {
  background: rgba(255, 255, 255, 0.14);
}
.img-preview-btn:disabled {
  color: rgba(255, 255, 255, 0.3);
  cursor: default;
}
.img-preview-index {
  min-width: 44px;
  font-size: 13px;
  color: rgba(255, 255, 255, 0.88);
  text-align: center;
}
.img-preview-percent {
  min-width: 46px;
  font-size: 13px;
  color: rgba(255, 255, 255, 0.88);
  text-align: center;
}
.img-preview-sep {
  width: 1px;
  height: 16px;
  margin: 0 4px;
  background: rgba(255, 255, 255, 0.18);
}
</style>
