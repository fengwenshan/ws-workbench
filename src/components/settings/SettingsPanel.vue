<script setup lang="ts">
import { computed, h, onMounted, ref, watch } from 'vue'
import { Menu, Modal, Segmented, Switch } from 'ant-design-vue'
import PaneResizer from '@/components/PaneResizer.vue'
import { getConfigPath, getStorageInfo, type StorageInfo } from '@/api/config'
import { resolveUploadDir } from '@/api/attachments'
import { ensureDir, getNetworkInfo, openDir, type NetworkInfo } from '@/api/system'
import { getAppVersion } from '@/api/app'
import { platform } from '@/platform'
import {
  AUTO_CHECK_INTERVAL_MS,
  isUpdateBusy,
  useUpdater,
} from '@/composables/useUpdater'
import { pickDirectory } from '@/utils/dialog'
import { useTheme, type ThemeMode } from '@/composables/useTheme'
import ResourcePanel from '@/components/settings/ResourcePanel.vue'

const props = defineProps<{
  /** 左侧分区导航是否收起（再点一次「设置」图标切换，和项目树 / VPN 列表一致） */
  menuCollapsed?: boolean
  defaultUploadDir: string | null
  /** 本机是否有 vpn.risencn.com:1218 配置：没有时资源卡不显示 Risen OA 插件 */
  oaVpnConfigured: boolean
  /** 开发者模式开关（打开 = 接收内测版更新） */
  developerMode: boolean
  /** 当前工具页是否激活（App.vue 的 view === 'settings'）；设置页是 v-show 常驻挂载的 */
  active: boolean
}>()

const emit = defineEmits<{
  updateDefaultUploadDir: [dir: string | null]
  changeDeveloperMode: [enabled: boolean]
}>()

/** 外观：三档主题，切换即时生效；偏好由 useTheme 加密持久化 */
const { mode: themeMode, setThemeMode } = useTheme()
const themeOptions = [
  { label: '跟随系统', value: 'system' },
  { label: '浅色', value: 'light' },
  { label: '深色', value: 'dark' },
]


const configPath = ref('')

/** 左侧分区导航当前项 */
type SettingsSection = 'appearance' | 'update' | 'env' | 'upload' | 'resources'
const section = ref<SettingsSection>('appearance')
const bodyEl = ref<HTMLElement | null>(null)

/** 点击左侧导航：滚到对应分区 */
function onNavSelect(key: string): void {
  const target = key as SettingsSection
  section.value = target
  const body = bodyEl.value
  const el = body?.querySelector<HTMLElement>(`[data-section="${target}"]`)
  if (!body || !el) return
  body.scrollTo({ top: el.offsetTop - 16, behavior: 'smooth' })
}

/** 滚动右侧内容：左侧自动选中当前看到的分区（和文档站的目录一样） */
function onScroll(): void {
  const body = bodyEl.value
  if (!body) return
  const items = body.querySelectorAll<HTMLElement>('[data-section]')
  if (items.length === 0) return
  let current: SettingsSection = 'appearance'
  // 滚到底时最后一节可能永远够不到视口顶部，直接选中它
  if (body.scrollTop + body.clientHeight >= body.scrollHeight - 8) {
    current = items[items.length - 1].dataset.section as SettingsSection
  } else {
    const probe = body.scrollTop + 40
    items.forEach((el) => {
      if (el.offsetTop <= probe) current = el.dataset.section as SettingsSection
    })
  }
  if (current !== section.value) section.value = current
}

const navItems = [
  { key: 'appearance', label: '外观' },
  { key: 'update', label: '检查更新' },
  { key: 'env', label: '运行环境' },
  { key: 'upload', label: '附件上传' },
  { key: 'resources', label: '资源' },
]
const storageInfo = ref<StorageInfo | null>(null)
const networkInfo = ref<NetworkInfo | null>(null)
const networkError = ref('')
const networkLoading = ref(false)
/** 操作失败时的提示（贴在设置页顶部） */
const message = ref('')
/** 资源卡：顶部「重新检测」也要一起重查（卡片通过 defineExpose 暴露 recheck） */
const resourcePanel = ref<InstanceType<typeof ResourcePanel> | null>(null)
/** 资源检查/安装在忙：顶部按钮显示「检测中…」 */
const resourceBusy = ref(false)
/** 附件实际落盘目录：设置里的地址，未设置时解析成 App 私有 attachments 目录 */
const resolvedUploadDir = ref('')

async function loadStorageInfo() {
  try {
    configPath.value = await getConfigPath()
  } catch (err: any) {
    configPath.value = `读取失败：${err}`
  }
  try {
    storageInfo.value = await getStorageInfo()
  } catch {
    storageInfo.value = null
  }
}

/** MAC / IP 会随插拔网线、连 VPN 变化，所以跟着右上角的「重新检测」一起刷新 */
async function loadNetworkInfo() {
  networkLoading.value = true
  try {
    networkInfo.value = await getNetworkInfo()
    networkError.value = ''
  } catch (err: any) {
    networkInfo.value = null
    networkError.value = String(err)
  } finally {
    networkLoading.value = false
  }
}

/** 始终展示真实路径，而不是「未设置」——用户要知道附件到底存在哪 */
async function loadUploadDir() {
  try {
    resolvedUploadDir.value = await resolveUploadDir(props.defaultUploadDir)
  } catch {
    resolvedUploadDir.value = ''
  }
}

onMounted(() => {
  loadStorageInfo()
  loadNetworkInfo()
  loadUploadDir()
  loadCurrentVersion()
})

// 父组件改完默认目录后立刻重算，避免继续显示旧路径
watch(() => props.defaultUploadDir, loadUploadDir)

async function refreshAll() {
  await Promise.all([
    loadNetworkInfo(),
    loadStorageInfo(),
    loadUploadDir(),
    loadCurrentVersion(),
    resourcePanel.value?.recheck() ?? Promise.resolve(),
  ])
  // 顶部「重新检测」同时触发一次更新检查：卡片里不再单独放「检查更新」按钮。
  // 下载中/准备中不打断；已下载完成等重启时也不重复查，否则「重启生效」会变回「立即更新」。
  if (updaterBusy.value || updateStatus.value === 'installed') return
  await checkUpdate()
}

async function openUploadDir() {
  const path = resolvedUploadDir.value
  if (!path) return
  await run(async () => {
    // 首次上传前目录还不存在，先建出来再打开
    const dir = await ensureDir(path)
    await openDir(dir)
  }, '打开上传目录失败')
}

async function changeDefaultDir() {
  await run(async () => {
    const selected = await pickDirectory()
    if (!selected) return
    emit('updateDefaultUploadDir', selected)
  }, '选择目录失败')
}

function resetDefaultDir() {
  emit('updateDefaultUploadDir', null)
}

/** 统一把操作失败的原因提示到顶部，避免每个按钮各写一套 */
async function run(action: () => Promise<unknown>, failureLabel: string) {
  try {
    await action()
  } catch (err: any) {
    message.value = `${failureLabel}：${err}`
  }
}

// ========== 检查更新 ==========
// 与标题栏「更新」按钮共用 useUpdater 的模块级单例状态：这里看到的进度/结果就是
// 标题栏那一份，不存在两处各查各的。
/** 开发者模式默认藏起来：连点「当前版本」8 下（每次间隔 < 1.2s）才显示开关 */
const DEV_TAP_TARGET = 8
const DEV_TAP_WINDOW_MS = 1200
const devTapCount = ref(0)
const devTapLastAt = ref(0)
const devRowUnlocked = ref(false)
/** 已经开着开发者模式就一直显示；否则要连点解锁，且离开设置页后重新隐藏 */
const devRowVisible = computed(() => props.developerMode || devRowUnlocked.value)

function onVersionTap(): void {
  if (devRowVisible.value) return
  const now = Date.now()
  devTapCount.value = now - devTapLastAt.value <= DEV_TAP_WINDOW_MS ? devTapCount.value + 1 : 1
  devTapLastAt.value = now
  if (devTapCount.value < DEV_TAP_TARGET) return
  devTapCount.value = 0
  devRowUnlocked.value = true
  message.value = '开发者模式选项已显示'
}

// 离开设置页就重新藏起来：下次进来要再连点（除非开发者模式本来开着）
watch(
  () => props.active,
  (active) => {
    if (active) return
    devRowUnlocked.value = false
    devTapCount.value = 0
  },
)

/** 开启开发者模式（= 接收内测版更新）要确认一次：内测版可能有未回归的问题 */
function handleDeveloperModeChange(checked: boolean) {
  if (!checked) {
    devRowUnlocked.value = false
    devTapCount.value = 0
    emit('changeDeveloperMode', false)
    return
  }
  Modal.confirm({
    title: '开启开发者模式？',
    content:
      '开启后会优先收到内测版更新（版本号带 -beta）：新功能会先在这里发布，但可能不稳定。' +
      '关闭开发者模式不会降级，当前内测版会保留，等下一个正式版发布后自动回到稳定版。',
    okText: '开启',
    cancelText: '取消',
    onOk: () => emit('changeDeveloperMode', true),
  })
}

const {
  status: updateStatus,
  info: updateInfo,
  errorMessage: updateErrorMessage,
  downloadedBytes,
  totalBytes,
  percentage,
  resumedFrom,
  lastCheckedAt,
  devBuild,
  restarting,
  checkUpdate,
  installUpdate,
  restartApp,
} = useUpdater()

/** 当前运行版本号（tauri 的 getVersion，失败时为空串） */
const currentVersion = ref('')

async function loadCurrentVersion() {
  currentVersion.value = await getAppVersion()
}

/** 检查中 / 下载中 / 安装准备中 / 正在重启：此时不允许再触发检查或安装 */
const updaterBusy = computed(
  () =>
    updateStatus.value === 'checking' ||
    updateStatus.value === 'downloading' ||
    updateStatus.value === 'preparing' ||
    restarting.value,
)

/**
 * 下载 / 安装进行中：此时不能切开发者模式。
 * 切换会 closePending + reset，把 installUpdate 正在用的 rid 清掉，安装会失败。
 * checking 不在其中：那次检查的结果由 useUpdater 的轮次号丢弃。
 */
const updateBusy = computed(() => isUpdateBusy(updateStatus.value))

/** 顶部「重新检测」：刷新环境信息与检查更新都算在忙，防止下载中途重复触发 */
const refreshBusy = computed(
  () => networkLoading.value || updaterBusy.value || resourceBusy.value,
)

const currentVersionLabel = computed(() => (currentVersion.value ? `v${currentVersion.value}` : '—'))

/** 当前安装的是内测版：在「当前版本」后面挂内测徽标 */
const isPrereleaseVersion = computed(() => currentVersion.value.includes('-'))

/** 只有真的查到更高版本才显示「最新版本」；与当前版本相同（已是最新）时整行隐藏 */
const latestVersionLabel = computed(() => {
  if (!updateInfo.value) return ''
  if (updateInfo.value.version === currentVersion.value) return ''
  return `v${updateInfo.value.version}`
})

/**
 * 检查/下载失败都要显示出来。
 * 注意静默补查失败时 status 会回到 idle（不打扰标题栏），所以不能只看 status === 'error'。
 */
const updateFailed = computed(
  () =>
    !!updateErrorMessage.value &&
    (updateStatus.value === 'error' ||
      updateStatus.value === 'idle' ||
      updateStatus.value === 'up-to-date'),
)

/** 断点续传起点占总大小的百分比（后端没给 resumedFrom 或总大小时不显示） */
const resumePercent = computed(() => {
  if (resumedFrom.value <= 0 || totalBytes.value <= 0) return 0
  return Math.min(100, Math.floor((resumedFrom.value / totalBytes.value) * 100))
})

/** 有总大小时用百分比进度条；没有总大小时退化成「已下载 xx」文本 */
const showProgressBar = computed(
  () =>
    updateStatus.value === 'downloading' ||
    updateStatus.value === 'preparing' ||
    updateStatus.value === 'ready' ||
    updateStatus.value === 'installed',
)

const progressPercent = computed(() => {
  if (updateStatus.value === 'installed' || updateStatus.value === 'ready') return 100
  if (totalBytes.value <= 0) return 0
  return Math.min(100, Math.max(0, Math.floor(percentage.value)))
})

/** 进度条下面的一行小字：下载中显示百分比与体积，重试时附上续传起点 */
const progressDetail = computed(() => {
  if (updateStatus.value === 'ready') {
    return totalBytes.value > 0
      ? `更新包已下载（${formatBytes(totalBytes.value)}），等待安装`
      : '更新包已下载，等待安装'
  }
  if (updateStatus.value === 'installed') {
    if (restarting.value) return '安装完成，正在重启应用'
    // 正常情况下安装成功就会自动重启，走到这里说明自动重启失败，需要手动点一次
    return updateErrorMessage.value
      ? `已安装，但自动重启失败：${updateErrorMessage.value}`
      : '已安装，重启应用生效'
  }
  if (updateStatus.value !== 'downloading' && updateStatus.value !== 'preparing') return ''
  const parts: string[] = []
  if (updateStatus.value === 'downloading') {
    parts.push(totalBytes.value > 0 ? `下载中 ${progressPercent.value}%` : '正在后台下载')
  } else {
    parts.push('正在准备安装')
  }
  if (totalBytes.value > 0) {
    parts.push(`${formatBytes(downloadedBytes.value)} / ${formatBytes(totalBytes.value)}`)
  } else if (downloadedBytes.value > 0) {
    parts.push(`已下载 ${formatBytes(downloadedBytes.value)}`)
  }
  if (resumePercent.value > 0) parts.push(`已从 ${resumePercent.value}% 继续`)
  return parts.join(' · ')
})

/** 卡片上的主按钮：没得装就不显示（开发构建一律不显示安装入口） */
const primaryAction = computed<'install' | 'retry' | 'restart' | null>(() => {
  if (updateStatus.value === 'installed') return 'restart'
  if (devBuild.value) return null
  if (updateStatus.value === 'ready' || updateStatus.value === 'available') return 'install'
  if (updateStatus.value === 'error' && updateInfo.value) return 'retry'
  return null
})

const primaryActionLabel = computed(() => {
  switch (primaryAction.value) {
    case 'restart':
      return restarting.value ? '正在重启…' : '重启生效'
    case 'retry':
      return '重试'
    case 'install':
      return updateStatus.value === 'ready' ? '安装并重启' : '立即更新'
    default:
      return ''
  }
})

/** 安装说明：已预下载和仍需下载的文案不同，避免让用户以为还要等一次下载 */
const updateHint = computed(() => {
  if (primaryAction.value === 'install') {
    return updateStatus.value === 'ready'
      ? '更新包已在后台下载完成；安装时会先断开 VPN，然后重启应用生效。'
      : '安装时会先断开 VPN，下载完成后重启应用生效。'
  }
  if (primaryAction.value === 'retry') {
    return '重试会先核对版本，再继续下载或安装；安装时会先断开 VPN，然后重启应用生效。'
  }
  return ''
})

/** 发行说明：清单里的 notes 原文展示，保留换行；没有 notes 时不出现入口 */
function showReleaseNotes() {
  const notes = updateInfo.value?.notes
  if (!notes) return
  Modal.info({
    title: `v${updateInfo.value?.version} 更新说明`,
    content: h(
      'div',
      { style: 'white-space: pre-wrap; line-height: 1.7; max-height: 60vh; overflow: auto;' },
      notes,
    ),
    okText: '知道了',
    width: 560,
  })
}

async function handlePrimaryAction() {
  if (primaryAction.value === 'restart') {
    try {
      await restartApp()
    } catch (err: any) {
      message.value = `重启应用失败：${err}`
    }
    return
  }
  if (updaterBusy.value) return
  // 失败原因由 updateStatus/errorMessage 在卡片里展示，这里不再弹窗
  await installUpdate()
}

/**
 * 设置页每次被打开时的静默补查：从没查过、或上次检查已超过 5 分钟，且当前空闲时补一次，
 * 保证「最新版本」不是空的。silent 模式不会在标题栏留下瞬态文案。
 */
function maybeAutoCheck() {
  if (updaterBusy.value) return
  if (
    updateStatus.value === 'available' ||
    updateStatus.value === 'ready' ||
    updateStatus.value === 'error' ||
    updateStatus.value === 'installed'
  ) {
    return
  }
  const neverChecked = lastCheckedAt.value === 0
  const stale = Date.now() - lastCheckedAt.value > AUTO_CHECK_INTERVAL_MS
  if (!neverChecked && !stale) return
  void checkUpdate({ silent: true })
}

watch(
  () => props.active,
  (active) => {
    if (!active) return
    void loadCurrentVersion()
    maybeAutoCheck()
  },
)

function formatBytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes <= 0) return '0 B'
  const units = ['B', 'KB', 'MB', 'GB', 'TB']
  let value = bytes
  let unit = 0
  while (value >= 1024 && unit < units.length - 1) {
    value /= 1024
    unit += 1
  }
  const text = unit === 0 || value >= 100 ? String(Math.round(value)) : value.toFixed(1)
  return `${text} ${units[unit]}`
}
</script>

<template>
  <div class="settings" :class="{ 'is-collapsed': menuCollapsed }">
    <!-- 左栏：页头 + 分区导航，样式和项目树左栏同一套；收起后右栏自己补 4px -->
    <aside v-show="!menuCollapsed" class="settings-menu">
      <div class="menu-header">
        <span class="head-icon">
          <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
            <path d="M12.22 2h-.44a2 2 0 0 0-2 2v.18a2 2 0 0 1-1 1.73l-.43.25a2 2 0 0 1-2 0l-.15-.08a2 2 0 0 0-2.73.73l-.22.38a2 2 0 0 0 .73 2.73l.15.1a2 2 0 0 1 1 1.72v.51a2 2 0 0 1-1 1.74l-.15.09a2 2 0 0 0-.73 2.73l.22.38a2 2 0 0 0 2.73.73l.15-.08a2 2 0 0 1 2 0l.43.25a2 2 0 0 1 1 1.73V20a2 2 0 0 0 2 2h.44a2 2 0 0 0 2-2v-.18a2 2 0 0 1 1-1.73l.43-.25a2 2 0 0 1 2 0l.15.08a2 2 0 0 0 2.73-.73l.22-.39a2 2 0 0 0-.73-2.73l-.15-.08a2 2 0 0 1-1-1.74v-.5a2 2 0 0 1 1-1.74l.15-.09a2 2 0 0 0 .73-2.73l-.22-.38a2 2 0 0 0-2.73-.73l-.15.08a2 2 0 0 1-2 0l-.43-.25a2 2 0 0 1-1-1.73V4a2 2 0 0 0-2-2z" />
            <circle cx="12" cy="12" r="3" />
          </svg>
        </span>
        <span class="head-title">设置</span>
        <button
          class="menu-action"
          :class="{ 'is-busy': refreshBusy }"
          :disabled="refreshBusy"
          :title="refreshBusy ? '检测中…' : '重新检测'"
          aria-label="重新检测"
          @click="refreshAll"
        >
          <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
            <path d="M20.5 12a8.5 8.5 0 1 1-2.49-6.01" />
            <path d="M20.5 4.5V10H15" />
          </svg>
        </button>
      </div>
      <div class="menu-body">
        <Menu
          class="menu-list"
          mode="inline"
          :items="navItems"
          :selected-keys="[section]"
          @select="(info) => onNavSelect(info.key as string)"
        />
      </div>
    </aside>

    <PaneResizer v-show="!menuCollapsed" />

    <!-- 右栏：一张内容卡，里面是一整列可滚动的设置分区 -->
    <section class="settings-main">
      <div ref="bodyEl" class="settings-body" @scroll="onScroll">
        <p v-if="message" class="toast">{{ message }}</p>
    <div data-section="appearance" class="settings-section">
        <h4>外观</h4>
          <div class="info-grid">
            <div class="info-row">
              <span class="info-label">主题</span>
              <span class="info-value">
                <Segmented
                  :value="themeMode"
                  :options="themeOptions"
                  @change="(value) => setThemeMode(value as ThemeMode)"
                />
              </span>
            </div>
          </div>
    </div>

    <div data-section="update" class="settings-section">
        <h4>检查更新</h4>
          <div class="info-grid">
            <div class="info-row">
              <span class="info-label">当前版本</span>
              <span class="info-value mono version-tap" @click="onVersionTap">{{ currentVersionLabel }}</span>
              <span v-if="isPrereleaseVersion" class="channel-beta-tag">内测版</span>
            </div>
            <div v-if="devRowVisible" class="info-row">
              <span class="info-label">开发者模式</span>
              <span class="info-value channel-value">
                <Switch
                  :checked="developerMode"
                  :disabled="updateBusy"
                  size="small"
                  @change="(checked) => handleDeveloperModeChange(!!checked)"
                />
                <span>{{ developerMode ? '已开启，接收内测版更新' : '已关闭，只接收正式版' }}</span>
              </span>
            </div>
            <div v-if="latestVersionLabel" class="info-row">
              <span class="info-label">最新版本</span>
              <span class="info-value mono update-latest">{{ latestVersionLabel }}</span>
            </div>
          </div>

          <div
            v-if="showProgressBar"
            class="update-progress"
            role="progressbar"
            :aria-valuenow="progressPercent"
            aria-valuemin="0"
            aria-valuemax="100"
          >
            <div class="update-progress-bar" :style="{ width: progressPercent + '%' }"></div>
          </div>
          <p v-if="progressDetail" class="update-progress-detail">{{ progressDetail }}</p>
          <p v-if="updateFailed" class="update-error">
            检查、下载或安装失败：{{ updateErrorMessage || '未知错误' }}
          </p>

          <div v-if="primaryAction || updateInfo?.notes" class="update-actions">
            <button
              v-if="primaryAction"
              class="btn btn-primary btn-xs"
              :disabled="updaterBusy"
              @click="handlePrimaryAction"
            >
              {{ primaryActionLabel }}
            </button>
            <button
              v-if="updateInfo?.notes"
              class="btn btn-secondary btn-xs"
              @click="showReleaseNotes"
            >
              发行说明
            </button>
          </div>
          <p v-if="updateHint" class="update-hint">{{ updateHint }}</p>
    </div>

    <div data-section="env" class="settings-section">
        <h4>运行环境</h4>
          <div class="info-grid">
            <div class="info-row">
              <span class="info-label">操作系统</span>
              <span class="info-value">{{ platform.label }}</span>
            </div>
            <div class="info-row">
              <span class="info-label">架构</span>
              <span class="info-value mono">{{ platform.arch || '—' }}</span>
            </div>
            <div class="info-row">
              <span class="info-label">可执行文件后缀</span>
              <span class="info-value mono">{{ platform.exe_suffix || '（无）' }}</span>
            </div>
            <div class="info-row">
              <span class="info-label">VPN 需要提权</span>
              <span class="info-value">{{ platform.vpn_needs_admin ? '是' : '否' }}</span>
            </div>
          </div>
          <div v-if="devBuild" class="info-row">
            <span class="info-label">数据库</span>
            <span class="info-value mono">{{ storageInfo?.db_path || configPath || '—' }}</span>
          </div>
          <div v-if="devBuild" class="info-row">
            <span class="info-label">设置文件</span>
            <span class="info-value mono">{{ storageInfo?.settings_path || '—' }}</span>
          </div>
          <div v-if="storageInfo && !storageInfo.ok" class="info-row">
            <span class="info-label">存储状态</span>
            <span class="info-value">异常：{{ storageInfo.error }}</span>
          </div>

          <!-- 网络：按网卡列出 MAC 和该网卡的全部 IP，条目直接排在「网络」右侧 -->
          <div class="net-block">
            <span class="net-title">网络</span>
            <div class="net-body">
              <p v-if="networkLoading && !networkInfo" class="net-empty">正在读取网络信息…</p>
              <p v-else-if="networkError" class="net-empty">读取失败：{{ networkError }}</p>
              <p v-else-if="!networkInfo || networkInfo.interfaces.length === 0" class="net-empty">
                未检测到可用的网络接口
              </p>
              <div v-else class="net-list">
                <div v-for="iface in networkInfo.interfaces" :key="iface.name" class="net-item">
                  <span class="net-name mono">{{ iface.name }}</span>
                  <span class="net-mac mono">{{ iface.mac ? `MAC ${iface.mac}` : '无 MAC' }}</span>
                  <span v-for="address in iface.addresses" :key="address.ip" class="net-address">
                    <span class="mono">
                      {{ address.ip }}<template v-if="address.prefix !== null">/{{ address.prefix }}</template>
                    </span>
                    <span class="tag" :class="address.family === 'IPv4' ? 'tag-ok' : 'tag-muted'">
                      {{ address.family }}
                    </span>
                  </span>
                  <span v-if="iface.addresses.length === 0" class="net-empty">暂无 IP</span>
                </div>
              </div>
            </div>
          </div>
    </div>

    <div data-section="upload" class="settings-section">
        <div class="section-head">
          <h4>附件上传</h4>
          <div class="section-actions">
            <button
              class="btn btn-secondary btn-xs"
              :disabled="!resolvedUploadDir"
              title="在文件管理器中打开该目录"
              @click="openUploadDir"
            >
              打开
            </button>
            <button class="btn btn-secondary btn-xs" @click="changeDefaultDir">更改</button>
            <button
              class="btn btn-secondary btn-xs"
              :disabled="!defaultUploadDir"
              @click="resetDefaultDir"
            >
              恢复默认
            </button>
          </div>
        </div>
        <span class="upload-dir-path mono" :title="resolvedUploadDir">
          {{ resolvedUploadDir || '正在解析上传目录…' }}
        </span>
    </div>

      <div data-section="resources" class="settings-section">
        <div class="section-head">
          <h4>资源</h4>
          <button
            class="btn btn-secondary btn-xs"
            :disabled="resourceBusy"
            @click="resourcePanel?.recheck()"
          >
            {{ resourceBusy ? '检测中…' : '重新检测' }}
          </button>
        </div>
        <ResourcePanel
          ref="resourcePanel"
          :oa-vpn-configured="oaVpnConfigured"
          @busy="resourceBusy = $event"
        />
      </div>
      </div>
    </section>
  </div>
</template>

<style scoped>
/* 「设置」模块：左栏是卡片（页头 + 分区导航，和项目树同一套），右栏也是一张内容卡，里面滚动 */
.settings {
  flex: 1;
  min-height: 0;
  display: flex;
  gap: 0;
  overflow: hidden;
}
/* 分区导航收起后不再占位，右栏自己补上和 rail 的 4px 间隙 */
.settings.is-collapsed {
  gap: 0;
}
.settings.is-collapsed .settings-main {
  margin-left: 4px;
}
.settings-menu {
  width: var(--pane-left-width);
  flex-shrink: 0;
  display: flex;
  flex-direction: column;
  margin-bottom: 8px;
  border: 1px solid var(--border-color);
  border-left: 0;
  border-radius: 0 var(--radius-lg) var(--radius-lg) 0;
  background: var(--bg-primary);
  overflow: hidden;
}
.menu-header {
  display: flex;
  align-items: center;
  gap: 8px;
  flex-shrink: 0;
  height: var(--pane-head-height);
  padding: 0 8px 0 20px;
  color: var(--text-primary);
}
.head-icon {
  display: inline-flex;
  width: 20px;
  height: 20px;
  flex-shrink: 0;
  color: var(--primary);
}
.head-icon svg {
  width: 20px;
  height: 20px;
}
.head-title {
  font-size: 14px;
  font-weight: 700;
  letter-spacing: 0.2px;
}
.menu-action {
  margin-left: auto;
  display: inline-flex;
  align-items: center;
  justify-content: center;
  width: 30px;
  height: 30px;
  padding: 0;
  border: none;
  border-radius: var(--radius-md);
  background: transparent;
  color: var(--text-muted);
  cursor: pointer;
  flex-shrink: 0;
  transition: background-color 0.2s ease, color 0.2s ease;
}
.menu-action:hover:not(:disabled) {
  background: var(--bg-hover);
  color: var(--text-primary);
}
.menu-action:disabled {
  cursor: default;
  opacity: 0.6;
}
.menu-action svg {
  width: 16px;
  height: 16px;
}
/* 检测中：图标转起来 */
.menu-action.is-busy svg {
  animation: menu-spin 0.9s linear infinite;
}
@keyframes menu-spin {
  to {
    transform: rotate(360deg);
  }
}
.menu-body {
  flex: 1;
  min-height: 0;
  overflow-y: auto;
  padding: 8px;
}
/* 导航条目对齐项目树的 .list-item：30 高、6 圆角、选中浅底 + 加粗 */
.settings .menu-list {
  border-inline-end: 0;
  background: transparent;
}
.settings .menu-list :deep(.ant-menu-item) {
  height: 30px;
  line-height: 30px;
  margin: 0 0 2px;
  padding-inline: 12px !important;
  border-radius: var(--radius-md);
  font-size: 14px;
  color: var(--text-secondary);
}
.settings .menu-list :deep(.ant-menu-item:hover) {
  background: var(--bg-hover);
  color: var(--text-primary);
}
.settings .menu-list :deep(.ant-menu-item-selected) {
  background: var(--bg-active);
  color: var(--text-active);
  font-weight: 500;
}
.settings .menu-list :deep(.ant-menu-item::after) {
  display: none;
}

/* 右栏：一张内容卡，里面一整列分区滚动 */
.settings-main {
  flex: 1;
  min-width: 0;
  min-height: 0;
  display: flex;
  flex-direction: column;
  margin: 0 4px 8px 0;
  border: 1px solid var(--border-color);
  border-radius: var(--radius-lg);
  background: var(--bg-primary);
  overflow: hidden;
}
.settings-body {
  flex: 1;
  min-height: 0;
  position: relative;
  overflow-y: auto;
  display: flex;
  flex-direction: column;
  padding: 16px 20px 24px;
}
.settings-section {
  flex-shrink: 0;
}
.settings-section + .settings-section {
  margin-top: 24px;
}
.settings-section h4 {
  font-size: 14px;
  color: var(--text-primary);
  margin-bottom: 12px;
}
/* 分区标题行：标题在左、操作按钮在右，按钮统一 btn-xs 尺寸 */
.section-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
  margin-bottom: 12px;
}
.section-head h4 {
  margin-bottom: 0;
}
.section-actions {
  display: flex;
  align-items: center;
  gap: 8px;
  flex-shrink: 0;
}
.toast {
  flex-shrink: 0;
  margin-bottom: 16px;
  font-size: 12px;
  color: var(--primary);
  background: var(--primary-soft);
  border: 1px solid var(--primary-soft);
  border-radius: var(--radius-md);
  padding: 8px 12px;
}
.info-grid {
  display: grid;
  grid-template-columns: 1fr 1fr;
  gap: 4px 16px;
}
.info-row {
  display: flex;
  gap: 8px;
  font-size: 12px;
  padding: 4px 0;
}
.info-label {
  color: var(--text-muted);
  width: 104px;
  flex-shrink: 0;
}
.info-value {
  color: var(--text-secondary);
  word-break: break-all;
}
.tag {
  font-size: 12px;
  border-radius: var(--radius-md);
  padding: 1px 8px;
  white-space: nowrap;
}
.tag-ok {
  color: var(--success);
  background: var(--success-soft);
}
.tag-muted {
  color: var(--text-secondary);
  background: var(--bg-tag);
}
.mono {
  font-family: var(--font-mono);
}
.btn-xs {
  padding: 4px 12px;
  font-size: 12px;
}
.muted {
  font-size: 12px;
  line-height: 1.6;
  color: var(--text-muted);
  margin-bottom: 12px;
}
/* 网络：MAC / 全部 IP，条目直接排在「网络」右侧，不再套灰底块 */
.net-block {
  display: flex;
  gap: 8px;
  margin-top: 20px;
}
.net-title {
  font-size: 12px;
  color: var(--text-muted);
  width: 104px;
  flex-shrink: 0;
  padding: 4px 0;
}
.net-body {
  flex: 1;
  min-width: 0;
}
.net-list {
  display: flex;
  flex-direction: column;
  gap: 4px;
}
.net-item {
  display: flex;
  align-items: center;
  flex-wrap: wrap;
  gap: 8px 12px;
  padding: 4px 0;
  font-size: 12px;
}
.net-name {
  min-width: 48px;
  color: var(--text-primary);
  font-weight: 600;
}
.net-mac {
  color: var(--text-secondary);
}
.net-address {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  color: var(--text-secondary);
}
.net-empty {
  font-size: 12px;
  color: var(--text-muted);
}
.upload-dir-path {
  display: block;
  font-size: 12px;
  color: var(--text-secondary);
  word-break: break-all;
}
/* 检查更新 */
.update-progress {
  margin-top: 8px;
  height: 6px;
  border-radius: var(--radius-sm);
  background: var(--bg-tag);
  overflow: hidden;
}
.update-progress-bar {
  height: 100%;
  border-radius: var(--radius-sm);
  background: var(--primary);
  transition: width 0.2s ease;
}
.update-progress-detail {
  margin-top: 8px;
  font-size: 12px;
  color: var(--text-muted);
}
.update-error {
  margin-top: 8px;
  font-size: 12px;
  line-height: 1.6;
  color: var(--danger);
  word-break: break-word;
}
/* 有新版本时才出现的「最新版本」：用提示色和当前版本区分开 */
/* 隐藏入口：连点版本号 8 下才显示开发者模式开关，光标不提示可点 */
.version-tap {
  cursor: default;
  user-select: none;
}
.update-latest {
  color: var(--warning);
  font-weight: 600;
}
.update-actions {
  display: flex;
  align-items: center;
  flex-wrap: wrap;
  gap: 8px;
  margin-top: 12px;
}
.update-hint {
  margin-top: 8px;
  font-size: 12px;
  line-height: 1.6;
  color: var(--text-muted);
}
/* 开发者模式：开关 + 文字 + beta 小标签 */
.channel-value {
  display: flex;
  align-items: center;
  gap: 8px;
}
.channel-beta-tag {
  display: inline-flex;
  align-items: center;
  height: 16px;
  padding: 0 8px;
  border-radius: var(--radius-md);
  background: var(--bg-tag);
  color: var(--text-tag);
  font-size: 12px;
  font-weight: 600;
  line-height: 1;
}
</style>
