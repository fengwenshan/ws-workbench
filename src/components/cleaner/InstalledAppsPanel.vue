<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref, watch } from 'vue'
import { Dropdown, Input, Menu, message } from 'ant-design-vue'
import { SearchOutlined } from '@ant-design/icons-vue'
import { listen, type UnlistenFn } from '@tauri-apps/api/event'
import type { CleanerApi } from '@/composables/useCleaner'
import type { InstalledApp } from '@/types/cleaner'
import {
  CLEANER_APPS_CHANGED_EVENT,
  openInstallDir,
  openUninstallWindow,
} from '@/api/cleaner'
import { errorText } from '@/utils/error'
import { safeGet, safeSet } from '@/composables/safeStorage'
import AppIcon from './AppIcon.vue'
import { formatBytes } from './format'

/**
 * 软件卸载页签：搜索 / 排序 / 列表。
 *
 * 卸载交互拆到独立窗口（`uninstall.html`）：右击表格行弹出「卸载 / 打开安装目录」，
 * 「卸载」只调用 `cleaner_open_uninstall_window(appId)`，由后端创建/聚焦单例窗口并
 * 切换目标；卸载确认、运行中强制退出、关联文件勾选与结果展示都在那个窗口里完成。
 *
 * 本面板只保留列表、搜索、排序、扫描进度与错误条；监听 `cleaner-apps-changed`
 * 在卸载/删除成功后静默刷新安装列表。
 */
const props = defineProps<{
  cleaner: CleanerApi
}>()

const cleaner = props.cleaner

// ============================ 搜索 / 排序 ============================

type SortBy = 'name' | 'size' | 'install_date'
type SortDir = 'asc' | 'desc'

const SORT_STORAGE_KEY = 'ws-workbench:cleaner:sort'

const SORT_OPTIONS: Array<{ value: SortBy; label: string }> = [
  { value: 'name', label: '名称' },
  { value: 'size', label: '大小' },
  { value: 'install_date', label: '安装日期' },
]

const search = ref('')
const sort = ref<{ by: SortBy; dir: SortDir }>({ by: 'name', dir: 'asc' })

/** 正在打开卸载窗口的应用 id（防止重复触发） */
const openingId = ref('')

/** 纵向滚动容器：只有内容区滚动，表头在它上面单独一行 */
const scrollEl = ref<HTMLElement | null>(null)
/** 表头的横向滚动容器：和内容区同步 scrollLeft，冻结列仍能贴住左边 */
const headEl = ref<HTMLElement | null>(null)
/**
 * 表头右侧要补的滚动条宽度。
 *
 * 表头不在纵向滚动区里，内容区出现纵向滚动条时两者可用宽度差一个滚动条宽，
 * 不补齐的话「大小 / 安装日期」两列会和表头错位。
 */
const headGutter = ref(0)
/** 横向滚到中间时给冻结的「应用」列补一条发丝线，滚回最左就撤掉 */
const xScrolled = ref(false)

let resizeObserver: ResizeObserver | null = null

function syncHead(left: number): void {
  const element = headEl.value
  if (element && element.scrollLeft !== left) element.scrollLeft = left
}

function updateHeadGutter(): void {
  const element = scrollEl.value
  if (!element) return
  headGutter.value = Math.max(0, element.offsetWidth - element.clientWidth)
  // 纵向滚动条出现/消失会改变内容区宽度，顺手把表头的横向位置对齐
  syncHead(element.scrollLeft)
}

function onBodyScroll(event: Event): void {
  const element = event.currentTarget as HTMLElement
  xScrolled.value = element.scrollLeft > 0
  syncHead(element.scrollLeft)
}

function onHeadScroll(event: Event): void {
  const head = event.currentTarget as HTMLElement
  const body = scrollEl.value
  if (body && body.scrollLeft !== head.scrollLeft) body.scrollLeft = head.scrollLeft
}

// 列表在加载完成后才挂载，模板 ref 会晚于 onMounted 出现：跟着 ref 挂观察器
watch(scrollEl, (element) => {
  resizeObserver?.disconnect()
  resizeObserver = null
  if (element && typeof ResizeObserver !== 'undefined') {
    resizeObserver = new ResizeObserver(() => updateHeadGutter())
    resizeObserver.observe(element)
  }
  updateHeadGutter()
})

const unlisteners: UnlistenFn[] = []

onMounted(async () => {
  // 页签第一次切到「软件卸载」时本组件才挂载：挂载即拉一次安装列表
  // （后端有缓存，之后来回切页签不会重扫）
  if (!cleaner.apps.length && !cleaner.appsLoading) void cleaner.loadApps(false)

  // 卸载/删除完成后后端广播，主窗口刷新列表
  try {
    unlisteners.push(
      await listen(CLEANER_APPS_CHANGED_EVENT, () => {
        void cleaner.loadApps(true)
      }),
    )
  } catch {
    // 事件订阅失败不阻断列表
  }

  const raw = await safeGet(SORT_STORAGE_KEY)
  if (!raw) return
  try {
    const parsed = JSON.parse(raw) as { by?: SortBy; dir?: SortDir }
    const by = parsed.by
    if (by !== 'name' && by !== 'size' && by !== 'install_date') return
    const dir = parsed.dir === 'desc' ? 'desc' : 'asc'
    sort.value = { by, dir }
  } catch {
    // 历史数据坏了就按默认排序，不打断页面
  }
})

onUnmounted(() => {
  unlisteners.forEach((unlisten) => unlisten())
  unlisteners.length = 0
  resizeObserver?.disconnect()
  resizeObserver = null
})

function persistSort() {
  void safeSet(SORT_STORAGE_KEY, JSON.stringify(sort.value))
}

/** 「重新扫描」：重新枚举已安装应用（列表只在首次切到本页签时拉一次） */
async function rescanApps() {
  if (cleaner.appsLoading) return
  await cleaner.loadApps(true)
}

/** 同一列再点一次切升降序；换列时名称升序、大小/日期降序（先看最大的） */
function toggleSort(by: SortBy) {
  if (sort.value.by === by) {
    sort.value = { by, dir: sort.value.dir === 'asc' ? 'desc' : 'asc' }
  } else {
    sort.value = { by, dir: by === 'name' ? 'asc' : 'desc' }
  }
  persistSort()
}

function sourceLabel(app: InstalledApp): string {
  if (app.source === 'registry') return '注册表'
  if (app.source === 'applications') return '应用目录'
  if (app.source === 'system') return '系统应用'
  return app.source
}

const filteredApps = computed<InstalledApp[]>(() => {
  const keyword = search.value.trim().toLowerCase()
  const list = keyword
    ? cleaner.apps.filter((app) =>
        [app.name, app.publisher].join('\n').toLowerCase().includes(keyword),
      )
    : [...cleaner.apps]
  const direction = sort.value.dir === 'asc' ? 1 : -1
  return list.sort((left, right) => {
    // 安装日期为空的一律排最后，不受升降序影响
    if (sort.value.by === 'install_date') {
      const leftEmpty = !left.install_date
      const rightEmpty = !right.install_date
      if (leftEmpty !== rightEmpty) return leftEmpty ? 1 : -1
    }
    switch (sort.value.by) {
      case 'size':
        return (left.size_bytes - right.size_bytes) * direction
      case 'install_date':
        return left.install_date.localeCompare(right.install_date) * direction
      default:
        return (
          left.name.localeCompare(right.name, 'zh-Hans-CN', { sensitivity: 'base' }) *
          direction
        )
    }
  })
})

const emptyText = computed(() =>
  search.value.trim() ? '没有匹配的应用，换个关键词试试。' : '没有扫描到已安装的应用。',
)

// ============================ 行右键菜单 ============================

/** 行右键菜单：卸载 / 打开安装目录（系统应用禁用卸载） */
function onRowMenu(app: InstalledApp, info: { key: string | number }): void {
  const key = String(info.key)
  if (key === 'uninstall') void openUninstall(app)
  else if (key === 'open-dir') void openInstallDirFor(app)
}

// ============================ 打开卸载窗口 / 安装目录 ============================

async function openUninstall(app: InstalledApp): Promise<void> {
  if (openingId.value) return
  openingId.value = app.id
  try {
    await openUninstallWindow(app.id)
  } catch (err) {
    message.error(errorText(err, '打开卸载窗口失败'))
  } finally {
    openingId.value = ''
  }
}

async function openInstallDirFor(app: InstalledApp): Promise<void> {
  try {
    await openInstallDir(app.id)
  } catch (err) {
    message.error(errorText(err, '打开安装目录失败'))
  }
}
</script>

<template>
  <div class="apps-panel">
    <!-- 工具条：搜索 / 排序 / 数量 -->
    <div class="apps-toolbar">
      <Input
        v-model:value="search"
        class="apps-search"
        placeholder="搜索名称、发布者"
        allow-clear
      >
        <template #prefix>
          <SearchOutlined />
        </template>
      </Input>
      <div class="sort-group" role="group" aria-label="排序方式">
        <button
          v-for="option in SORT_OPTIONS"
          :key="option.value"
          type="button"
          class="sort-btn"
          :class="{ active: sort.by === option.value }"
          :aria-pressed="sort.by === option.value"
          :title="`按${option.label}排序`"
          @click="toggleSort(option.value)"
        >
          {{ option.label }}
          <span v-if="sort.by === option.value" class="sort-arrow">{{
            sort.dir === 'asc' ? '↑' : '↓'
          }}</span>
        </button>
      </div>
      <span class="apps-count">
        共 {{ filteredApps.length }} 项<template v-if="search.trim()">
          / {{ cleaner.apps.length }}</template
        >
      </span>
      <button
        type="button"
        class="btn btn-primary apps-rescan"
        :disabled="cleaner.appsLoading"
        title="重新枚举已安装应用"
        @click="rescanApps"
      >
        {{ cleaner.appsLoading ? '扫描中…' : '重新扫描' }}
      </button>
    </div>

    <!-- 扫描进行中：文字 + 细进度条 -->
    <div v-if="cleaner.appsLoading" class="apps-progress">
      <span class="apps-progress-text">
        {{ cleaner.progress?.message || '正在扫描已安装应用…' }}
      </span>
      <span v-if="cleaner.progress && cleaner.progress.total > 0" class="apps-progress-count">
        {{ cleaner.progress.current }} / {{ cleaner.progress.total }}
      </span>
      <div class="progress-track">
        <div
          class="progress-fill"
          :class="{ indeterminate: !cleaner.progress || cleaner.progress.total <= 0 }"
          :style="
            cleaner.progress && cleaner.progress.total > 0
              ? { width: cleaner.scanPercent + '%' }
              : undefined
          "
        ></div>
      </div>
    </div>

    <!-- 错误条：保留已有数据，只提示失败 -->
    <p v-if="cleaner.appsError" class="error-bar">
      <span>{{ cleaner.appsError }}</span>
      <button class="btn btn-secondary btn-xs" @click="cleaner.loadApps(false)">重试</button>
    </p>

    <!-- 首次加载占位 -->
    <div v-if="cleaner.appsLoading && cleaner.apps.length === 0" class="apps-empty">
      首次扫描需要枚举注册表 / /Applications 并统计大小，请稍候…
    </div>
    <div v-else-if="filteredApps.length === 0" class="apps-empty">
      {{ emptyText }}
    </div>

    <!--
      列表：表头单独一行、纵向滚动只发生在内容区（滚动条不会压住表头）；
      两行共用同一套列宽和 scrollLeft，「应用」列横向冻结。右击行弹出操作菜单。
    -->
    <div v-else class="apps-table">
      <div class="apps-head" :style="{ paddingRight: `${headGutter}px` }">
        <div
          ref="headEl"
          class="apps-head-scroll"
          :class="{ 'is-x-scrolled': xScrolled }"
          @scroll="onHeadScroll"
        >
          <div class="apps-row apps-header">
            <span class="col-app">应用</span>
            <span class="col-version">版本</span>
            <span class="col-publisher">发布者</span>
            <span class="col-size">大小</span>
            <span class="col-date">安装日期</span>
          </div>
        </div>
      </div>
      <div
        ref="scrollEl"
        class="apps-scroll"
        :class="{ 'is-x-scrolled': xScrolled }"
        @scroll="onBodyScroll"
      >
        <Dropdown
          v-for="app in filteredApps"
          :key="app.id"
          :trigger="['contextmenu']"
        >
          <div class="apps-row" :title="app.detail || undefined">
            <div class="col-app app-cell">
              <AppIcon :icon="app.icon" :name="app.name" :size="28" />
              <div class="app-meta">
                <span class="app-name" :title="app.name">{{ app.name }}</span>
                <span class="app-source">{{ sourceLabel(app) }}</span>
              </div>
            </div>
            <span class="col-version" :title="app.version">{{ app.version || '—' }}</span>
            <span class="col-publisher" :title="app.publisher">{{ app.publisher || '—' }}</span>
            <span class="col-size">{{ formatBytes(app.size_bytes) }}</span>
            <span class="col-date">{{ app.install_date || '—' }}</span>
          </div>
          <template #overlay>
            <Menu @click="(info) => onRowMenu(app, info)">
              <Menu.Item key="uninstall" :disabled="!app.can_uninstall">卸载</Menu.Item>
              <Menu.Item key="open-dir">打开安装目录</Menu.Item>
            </Menu>
          </template>
        </Dropdown>
      </div>
    </div>
  </div>
</template>

<style scoped>
.apps-panel {
  flex: 1;
  min-height: 0;
  display: flex;
  flex-direction: column;
  gap: 8px;
  /* 列表铺满内容区：左右下不留边，底部圆角交给外层卡片裁切 */
  padding: 12px 0 0;
  overflow: hidden;
}

/* 工具条 */
.apps-toolbar {
  flex-shrink: 0;
  display: flex;
  align-items: center;
  gap: 12px;
  padding: 0 20px;
}
.apps-search {
  width: 300px;
  flex-shrink: 0;
}
.apps-search :deep(.ant-input-prefix) {
  color: var(--text-muted);
}
.sort-group {
  display: flex;
  gap: 4px;
  flex-shrink: 0;
}
.sort-btn {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  height: 32px;
  padding: 0 12px;
  border: 1px solid var(--border-color);
  border-radius: 6px;
  background: var(--bg-input);
  color: var(--text-secondary);
  font-size: 12px;
  cursor: pointer;
}
.sort-btn:hover {
  border-color: var(--primary);
  color: var(--primary);
}
.sort-btn.active {
  border-color: var(--primary);
  background: var(--bg-active);
  color: var(--primary);
}
.sort-arrow {
  font-size: 12px;
  line-height: 1;
}
.apps-count {
  margin-left: auto;
  flex-shrink: 0;
  font-size: 12px;
  color: var(--text-muted);
}
/* 「重新扫描」放在数量右侧并做高亮：主色实心 + 轻投影，扫描时禁用 */
.apps-rescan {
  flex-shrink: 0;
  height: 32px;
  padding: 0 16px;
  border-radius: 6px;
  font-size: 12px;
  transition:
    background-color 0.15s ease,
    box-shadow 0.15s ease;
  box-shadow: 0 2px 6px rgba(59, 130, 246, 0.28);
}
.apps-rescan:hover:not(:disabled) {
  box-shadow: 0 3px 10px rgba(59, 130, 246, 0.38);
}

/* 扫描进度 */
.apps-progress {
  flex-shrink: 0;
  display: flex;
  align-items: center;
  gap: 12px;
  margin: 0 20px;
  padding: 8px 12px;
  border: 1px solid var(--border-color);
  border-radius: 6px;
  background: var(--bg-secondary);
}
.apps-progress-text {
  font-size: 12px;
  color: var(--text-secondary);
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}
.apps-progress-count {
  flex-shrink: 0;
  font-size: 12px;
  color: var(--text-muted);
  font-variant-numeric: tabular-nums;
}
.progress-track {
  flex: 1;
  min-width: 80px;
  height: 4px;
  border-radius: var(--radius-sm);
  background: var(--bg-tag);
  overflow: hidden;
}
.progress-fill {
  height: 100%;
  border-radius: var(--radius-sm);
  background: var(--primary);
  transition: width 0.2s ease;
}
.progress-fill.indeterminate {
  width: 35%;
  animation: cleaner-progress-slide 1.1s ease-in-out infinite;
}
@keyframes cleaner-progress-slide {
  0% {
    transform: translateX(-100%);
  }
  100% {
    transform: translateX(300%);
  }
}

/* 错误条 */
.error-bar {
  flex-shrink: 0;
  display: flex;
  align-items: center;
  gap: 12px;
  margin: 0 20px;
  padding: 8px 12px;
  border: 1px solid rgba(239, 68, 68, 0.28);
  border-radius: 6px;
  background: var(--danger-soft);
  color: var(--danger);
  font-size: 12px;
}
.error-bar span {
  flex: 1;
  min-width: 0;
  word-break: break-all;
}

/* 空态 / 加载态 */
.apps-empty {
  flex: 1;
  display: flex;
  align-items: center;
  justify-content: center;
  padding: 32px 12px;
  font-size: 13px;
  color: var(--text-muted);
  text-align: center;
}

/* 列表：外层不画边框，表头在纵向滚动区之外，内容区自己滚；
   底部左右圆角由 .cleaner-main 的圆角裁切 */
.apps-table {
  flex: 1;
  min-height: 0;
  display: flex;
  flex-direction: column;
  overflow: hidden;
  background: var(--bg-primary);
}
.apps-head {
  flex-shrink: 0;
  background: var(--bg-secondary);
}
/* 表头横向滚动容器：滚动条隐藏，位置由内容区同步过来 */
.apps-head-scroll {
  overflow-x: auto;
  overflow-y: hidden;
  scrollbar-width: none;
}
.apps-head-scroll::-webkit-scrollbar {
  display: none;
}
.apps-scroll {
  flex: 1;
  min-height: 0;
  overflow: auto;
}
.apps-row {
  display: grid;
  grid-template-columns: 200px 72px minmax(140px, 1fr) 78px 96px;
  align-items: center;
  gap: 8px;
  height: 44px;
  padding-right: 20px;
  border-bottom: 1px solid var(--border-color);
  font-size: 12px;
  color: var(--text-secondary);
  /* 窄窗口（加了左栏后只剩 ~720px）时整行保持这个宽度，中间列横向滚动 */
  min-width: 640px;
}
.apps-head-scroll .apps-row {
  border-bottom: none;
}
.apps-scroll .apps-row:last-child {
  border-bottom: none;
}
.apps-scroll .apps-row:hover {
  background: var(--bg-hover);
}
.apps-header {
  height: 32px;
  background: var(--bg-secondary);
  color: var(--text-muted);
  font-size: 12px;
  font-weight: 600;
  letter-spacing: 0.2px;
}
/* 冻结列：左侧「应用」，横向滚动时保持贴边 */
.col-app {
  position: sticky;
  left: 0;
  z-index: 1;
  display: flex;
  align-items: center;
  background: var(--bg-primary);
  padding-left: 20px;
}
.apps-header .col-app {
  z-index: 2;
  background: var(--bg-secondary);
}
.apps-scroll .apps-row:hover .col-app {
  background: var(--bg-hover);
}
/* 只在横向滚动离开最左端时给冻结列补分隔线，贴合时不留多余线条 */
.is-x-scrolled .col-app {
  border-right: 1px solid var(--border-color);
}
.app-cell {
  display: flex;
  align-items: center;
  gap: 8px;
  min-width: 0;
}
.app-meta {
  display: flex;
  flex-direction: column;
  min-width: 0;
  line-height: 1.35;
}
.app-name {
  font-size: 13px;
  font-weight: 500;
  color: var(--text-primary);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
.app-source {
  font-size: 12px;
  color: var(--text-muted);
}
.col-version,
.col-publisher {
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
.col-size {
  text-align: right;
  font-variant-numeric: tabular-nums;
}
.col-date {
  font-variant-numeric: tabular-nums;
}
</style>
