import { ref, computed, onMounted, onUnmounted, reactive, watch, type Ref } from 'vue'
import { invoke } from '@tauri-apps/api/core'
import { listen, type UnlistenFn } from '@tauri-apps/api/event'
import type { AppConfig, LogEntry, LogLevel } from '@/types'
import { isDevBuild } from '@/api/app'
import { pickDirectory } from '@/utils/dialog'
import { nowIso, timeLabel } from '@/utils/time'
import type {
  ConnectorInfo,
  ConnectResult,
  ElevationInfo,
  InstallGuide,
  NetworkCheck,
  NewVpnProfileInput,
  SessionDirInfo,
  VpnPolicy,
  VpnProfile,
  VpnProxyMode,
  VpnRule,
  VpnRuleKind,
  VpnSnapshotPayload,
  VpnStatus,
} from '@/types/vpn'
import type { SessionOwnerView } from '@/types/vpn'
import { BUSY_PHASES, RETIRED_RULE_KINDS } from '@/types/vpn'

const RETIRED_KINDS: readonly string[] = RETIRED_RULE_KINDS

/** 开发构建：日志不清空（调试时经常要回看上一次连接的输出） */
const devBuildReady: Promise<boolean> = isDevBuild().catch(() => false)

/**
 * 已下线的规则类型不参与数据面（路由注入模式没有对应的匹配能力），
 * 留着只会让后端整体校验失败。从配置里读出来时就剔掉；
 * 界面仍能看到它们并手动删除。
 */
function usableRules(rules: VpnRule[]): VpnRule[] {
  return rules.filter((rule) => !RETIRED_KINDS.includes(rule.kind))
}

/**
 * 规则模式的兜底走向：没命中任何规则就走直连（规则弹窗里也不再提供选项）。
 *
 * 连接、同通道切换、规则热推送三处下发规则表时都必须用它。若跟着 `proxy_mode`
 * 或历史字段 `rules_default_policy` 走，运行期从全局切回规则模式时兜底会一起
 * 变成 VPN，和界面上「未命中的一律直连」的说明相反。
 */
const RULE_FALLBACK: VpnPolicy = 'DIRECT'

/** 后端事件名，与 Rust 侧 vpn/commands.rs 保持一致 */
const EVENT_STATUS = 'vpn-status'
const EVENT_LOG = 'vpn-log'

function emptyStatus(): VpnStatus {
  return {
    phase: 'disconnected',
    message: '',
    profile_id: '',
    profile_name: '',
    conn_identity: '',
    connector: '',
    connector_name: '',
    tun_dev: '',
    tun_index: 0,
    vpn_ip: '',
    vpn_gateway: '',
    dns: [],
    mtu: 0,
    routes: [],
    snapshot: null,
    error: '',
    pid: 0,
    started_at: '',
    updated_at: '',
  }
}

/** 从日志文本里猜一个级别，让日志面板有颜色层次 */
function guessLevel(line: string): LogLevel {
  const lower = line.toLowerCase()
  if (lower.includes('失败') || lower.includes('错误') || lower.includes('failed') || lower.includes('error')) {
    return 'error'
  }
  if (lower.includes('超时') || lower.includes('警告') || lower.includes('warn')) return 'warn'
  if (lower.includes('已连接') || lower.includes('done') || lower.includes('完成')) return 'success'
  return 'info'
}

export function useVpn(config: Ref<AppConfig>, saveConfig: () => Promise<void>) {
  const connectors = ref<ConnectorInfo[]>([])
  const status = ref<VpnStatus>(emptyStatus())
  const elevation = ref<ElevationInfo | null>(null)
  /** 注册/移除计划任务期间的忙碌态：按钮要立刻变成 loading，不能点完没反馈 */
  const elevationBusy = ref(false)
  const guide = ref<InstallGuide | null>(null)
  const logs = ref<LogEntry[]>([])
  /** 会话目录实际落在哪儿（Roaming 不可写时会回退） */
  const sessionDir = ref<SessionDirInfo | null>(null)
  const selectedProfileId = ref<string>('')
  const detecting = ref(false)
  /** 「检查网络」的比对阶段（含探活） */
  const networkChecking = ref(false)
  /** 已经判定要重拨、正在断开重连 */
  const networkDialing = ref(false)
  const connecting = ref(false)
  /** 正在等 worker 收尾断开；按钮要有可见的 loading，不能点完没反应 */
  const disconnecting = ref(false)
  /** 正在切换代理模式并等 worker 回写 applied_mode */
  const modeSwitching = ref(false)
  /** 规则写盘并热推给 worker 的过程 */
  const rulesApplying = ref(false)

  let logId = 0
  const unlisteners: UnlistenFn[] = []

  // ============================ 派生状态 ============================

  const profiles = computed(() => config.value.vpn_profiles ?? [])

  const selectedProfile = computed<VpnProfile | null>(() => {
    if (!selectedProfileId.value) return null
    return profiles.value.find((p) => p.id === selectedProfileId.value) ?? null
  })

  const proxyMode = computed<VpnProxyMode>(
    () => selectedProfile.value?.proxy_mode ?? 'rule',
  )

  /** 运行期「当前生效配置」；同通道切换后指向切过去的那份 */
  const policyProfileId = ref('')
  /** 当前这条连接归谁：另一个窗口连的时候本窗口只能看 */
  const owner = ref<SessionOwnerView | null>(null)
  /** 能不能操作（连接 / 断开 / 改规则）：不是自己连的就只能看 */
  const canControl = computed(() => !owner.value || owner.value.mine)
  /** 配置 id -> 通道身份哈希，用于渲染「共用通道」 */
  const identities = ref<Record<string, string>>({})

  /** 与当前通道参数相同、但不是当前生效的配置 */
  function sharesTunnel(profileId?: string | null): boolean {
    if (!profileId) return false
    const active = status.value.conn_identity
    if (!active || profiles.value.length === 0) return false
    if (profileId === policyProfileId.value) return false
    return identities.value[profileId] === active
  }

  async function refreshIdentities() {
    const list = profiles.value
    if (list.length === 0) {
      identities.value = {}
      return
    }
    try {
      const hashes = await invoke<string[]>('vpn_conn_identities', { profiles: list })
      identities.value = Object.fromEntries(list.map((profile, index) => [profile.id, hashes[index]]))
    } catch {
      // 旧后端没有这个命令时忽略，界面退化成不显示「共用通道」
    }
  }

  // 配置内容（服务器、账号、连接器参数等）一变，通道身份就跟着变
  watch(profiles, () => { void refreshIdentities() }, { deep: true, immediate: true })

  const activeConnectors = computed(() => connectors.value.filter((c) => c.available))
  const bestConnector = computed<ConnectorInfo | null>(
    () => activeConnectors.value.find((c) => c.kind === 'openconnect') ?? null,
  )
  const noConnector = computed(() => activeConnectors.value.length === 0)
  /**
   * 手动指定的 openconnect（配置里的专用路径，或「指定位置」登记的那份）。
   *
   * 只有 Linux 还会出现：macOS / Windows 都固定用安装包内置副本，`source` 是 `bundled`，
   * 内置副本是安装好就有的，显示出来只是噪音；Linux 的自定义前缀叫什么名字都可能，
   * 不显示就不知道程序认的是哪个文件。
   */
  const manualConnector = computed<ConnectorInfo | null>(() => {
    const connector = bestConnector.value
    if (!connector) return null
    return connector.source === 'custom' || connector.source === 'managed' ? connector : null
  })
  const phaseBusy = computed(() => BUSY_PHASES.includes(status.value.phase))
  const isConnected = computed(() => status.value.phase === 'connected')

  /**
   * 状态机落到终态就立刻收掉本地 loading。
   *
   * 为什么不能只靠 `connect()` / `disconnect()` 的 `finally`：那两个标记要等命令
   * 返回或 waitForConnectOutcome 退出才清，而「界面已经是已连接 / 已断开」由状态机
   * 决定（系统通知也是按它发的）。两者一旦错开，就会出现「通知说已连接、按钮还在
   * 处理中」「通知说已断开、按钮还在断开中」——现场两次都碰到了。
   */
  watch(
    () => status.value.phase,
    (phase) => {
      if (phase === 'connected' || phase === 'failed' || phase === 'disconnected') {
        connecting.value = false
        disconnecting.value = false
      }
    },
  )

  /**
   * 「检查网络」的两段 loading：检查中 → 重拨中。
   * 按钮只在连接成功后出现，但这两个阶段要让它继续可见（用户点了要有进度）。
   */
  const networkBusy = computed<'checking' | 'dialing' | null>(() => {
    if (networkDialing.value) return 'dialing'
    if (networkChecking.value) return 'checking'
    return null
  })

  // ============================ 数据加载 ============================

  async function refreshConnectors() {
    detecting.value = true
    try {
      const profile = selectedProfile.value
      connectors.value = await invoke<ConnectorInfo[]>('vpn_detect_connectors', {
        customOpenconnect: profile?.connector_path || null,
      })
      guide.value = await invoke<InstallGuide>('vpn_install_guide', {
        candidates: connectors.value,
      })
    } finally {
      detecting.value = false
    }
  }

  async function refreshElevation() {
    try {
      elevation.value = await invoke<ElevationInfo>('vpn_elevation_info')
    } catch {
      elevation.value = null
    }
  }

  async function setupElevation() {
    if (elevationBusy.value) return
    elevationBusy.value = true
    pushLog('info', '正在注册免 UAC 计划任务…')
    try {
      const message = await invoke<string>('vpn_setup_elevation')
      await refreshElevation()
      // 后端返回成功只代表 schtasks 执行完了；任务是否指向当前程序必须以
      // vpn_elevation_info 的 task_ready 为准。否则会出现“日志成功、按钮不变”。
      if (!elevation.value?.task_ready) {
        pushLog(
          'error',
          '计划任务已创建，但没有指向当前程序/会话目录；请先移除任务再重试（或查看 worker.log 里的任务定义）',
        )
        return
      }
      pushLog('success', message)
    } catch (err: any) {
      await refreshElevation()
      pushLog('error', `注册免 UAC 计划任务失败: ${err}`)
    } finally {
      elevationBusy.value = false
    }
  }

  async function removeElevation() {
    if (elevationBusy.value) return
    elevationBusy.value = true
    pushLog('info', '正在移除免 UAC 计划任务…')
    try {
      const message = await invoke<string>('vpn_remove_elevation')
      await refreshElevation()
      pushLog('success', message)
    } catch (err: any) {
      // 以前这里没有 catch：后端拒绝访问时 Promise 直接 reject，
      // 界面既不改状态也不写日志，用户看到的就是“点了没反应”。
      await refreshElevation()
      pushLog('error', `移除免 UAC 计划任务失败: ${err}`)
    } finally {
      elevationBusy.value = false
    }
  }

  /**
   * 指定已有的 openconnect 安装目录（只在 Linux 上可用：macOS / Windows 固定用内置副本）。
   *
   * 只让用户选目录：发行版的 `/usr/bin`、`/usr/local/bin`，或源码安装的
   * `<前缀>/bin` 都行 —— 可执行文件一定在目录里（`openconnect` 或
   * `bin/openconnect`），后端自己解析，不用用户再精确到文件。
   *
   * 返回值是后端给的提示文案（里面带登记到的绝对路径），用户取消选择时返回空串。
   */
  async function importOpenconnect(): Promise<string> {
    const picked = await pickDirectory({ title: '选择 openconnect 所在目录' })
    if (!picked) return ''
    const message = await invoke<string>('vpn_import_openconnect', {
      sourceDir: picked,
    })
    pushLog('success', message)
    await refreshConnectors()
    return message
  }

  async function removeManagedOpenconnect() {
    const message = await invoke<string>('vpn_remove_managed_openconnect')
    pushLog('info', message)
    await refreshConnectors()
  }

  /** 拉取已有日志（切回 VPN 页时用），避免刷新后日志空白 */
  async function loadExistingLogs() {
    try {
      const lines = await invoke<string[]>('vpn_read_logs', { maxLines: 500 })
      lines.forEach((line) => pushLog(guessLevel(line), line, false))
    } catch {
      // 会话还没建立时读不到日志是正常的
    }
  }

  async function refreshSnapshot() {
    try {
      const payload = await invoke<VpnSnapshotPayload>('vpn_get_snapshot')
      status.value = payload.status
      policyProfileId.value = payload.policy_profile_id || payload.status.profile_id || ''
      owner.value = payload.owner ?? null
      if (payload.elevation) {
        elevation.value = { ...(elevation.value ?? ({} as ElevationInfo)), hint: payload.elevation } as ElevationInfo
      }
    } catch {
      // 忽略
    }
  }

  function pushLog(level: LogLevel, message: string, withTime = true) {
    logs.value.push({
      id: logId++,
      timestamp: withTime ? timeLabel() : '',
      level,
      message,
    })
    // 防止长时间连接把内存撑爆
    if (logs.value.length > 3000) {
      logs.value.splice(0, logs.value.length - 3000)
    }
  }

  function clearLogs() {
    logs.value = []
    invoke('vpn_clear_logs').catch(() => {})
  }

  // ============================ 连接 / 断开 ============================

  async function connect(profile?: VpnProfile | null): Promise<boolean> {
    const target = profile ?? selectedProfile.value
    if (!target) {
      pushLog('warn', '请先选择一个 VPN 配置')
      return false
    }
    if (connecting.value || disconnecting.value || phaseBusy.value) return false
    // 每次点连接都从空日志开始：上一次连接的输出只对上一次有意义，
    // 留着会让人以为这次连接也跑了那些步骤（后端 prepare() 已经删了 worker.log）。
    // 开发构建例外：调试时经常要对比上一次连接的输出，别把它清掉。
    if (!(await devBuildReady)) {
      logs.value = []
      logId = 0
    }

    connecting.value = true
    try {
      const mode = target.proxy_mode ?? 'rule'
      // 规则始终全量下发：worker 在全局/直连模式下不参与判定，但用户运行期切回
      // 规则模式时要能立刻用上。曾经只发规则模式的规则，切模式后 worker 的规则表
      // 是空的，于是「切到规则模式」反而什么都不分流（现场踩过）。
      const rules = usableRules(target.rules ?? [])
      // 规则模式没命中一律直连；全局/直连模式不使用兜底走向
      const defaultPolicy = RULE_FALLBACK
      if (mode === 'rule' && !rules.some((rule) => rule.enabled)) {
        pushLog('warn', '这个配置还没有启用的规则，所有流量都会直连')
      }
      const result = await invoke<ConnectResult>('vpn_connect', {
        profile: target,
        rules,
        defaultPolicy,
        customOpenconnect: target.connector_path || null,
      })
      pushLog(
        'info',
        `开始连接：连接器 ${result.connector_name}，提权方式 ${result.elevation}`,
      )
      // 记下「点连接之前」的状态时间戳：判断这一趟的结果有没有真正落盘，
      // 不能只看阶段名（见 waitForConnectOutcome）。
      const baselineUpdatedAt = status.value.updated_at
      await refreshSnapshot()
      // invoke 返回只代表「请求已写进会话目录」；提权 + 建隧道还有几秒。
      // 这里一直转圈到状态机真的落点，否则按钮会「亮一下 → 灭 → 再亮」。
      await waitForConnectOutcome(baselineUpdatedAt)
      // 终态可能是 connected / failed / disconnected，只有第一种算成功
      return isConnected.value
    } catch (err: any) {
      pushLog('error', `连接失败: ${err}`)
      await refreshSnapshot()
      return false
    } finally {
      connecting.value = false
    }
  }

  /**
   * 等这一次连接有结果：连上、失败、或回到未连接。
   *
   * 判定分两种，缺一不可：
   * - 「离开过静止态」：先见到 elevating/connecting 之类，才算这次连接真的起步了；
   * - 「这一趟的状态已落盘」：`updated_at` 相对点连接前变了，且是 connected/failed。
   *
   * 第二条是为「失败得比轮询还快」准备的：断网时 openconnect 几十毫秒就返回
   * `getaddrinfo failed`，界面一次中间态都看不到，只按第一条会干等满 60 秒
   * （现场：一直显示处理中）。一直没起步（用户在 UAC 框上还没点、或 worker 没拉起来）
   * 仍然最多等 60 秒，别把按钮永久锁死。
   */
  async function waitForConnectOutcome(baselineUpdatedAt: string) {
    const start = Date.now()
    let progressed = false
    for (;;) {
      const phase = status.value.phase
      // 已连接是这一趟唯一无歧义的终点：点连接时一定不在已连接态，
      // 所以见到它就可以直接收尾，不再依赖时间戳或中间态。
      if (phase === 'connected') return
      // 走到这里 phase 一定不是 connected
      const terminal = phase === 'failed' || phase === 'disconnected'
      // 这一趟的新结果已经写进状态文件：快速失败也能立刻收尾
      if (status.value.updated_at !== baselineUpdatedAt && phase === 'failed') {
        return
      }
      if (!terminal) progressed = true
      if (progressed && terminal) return
      const waited = Date.now() - start
      if (!progressed && waited > 60_000) return
      if (waited > 180_000) return
      await new Promise((resolve) => window.setTimeout(resolve, 150))
    }
  }

  async function disconnect() {
    if (disconnecting.value) return
    disconnecting.value = true
    try {
      const message = await invoke<string>('vpn_disconnect')
      pushLog('info', message)
    } catch (err: any) {
      pushLog('error', `断开失败: ${err}`)
    } finally {
      await refreshSnapshot()
      disconnecting.value = false
    }
  }

  /**
   * 检查网络：与连接时的基线比对出口，没变化时再探活隧道。
   * 需要重拨就直接走现有的断开 + 连接，返回判定结果给界面挑提示文案。
   *
   * 失败时抛错（界面负责提示），不在这里吞掉：按钮的 loading 由 finally 收尾。
   * 重拨没连上也算失败 —— `connect` 自己吞掉了错误，不回抛的话界面只会一直
   * 停在「正在重新拨号」。
   */
  async function checkNetwork(): Promise<NetworkCheck> {
    if (!isConnected.value) throw new Error('VPN 未连接，没有可比对的基线')
    if (networkBusy.value || connecting.value || disconnecting.value) {
      throw new Error('正在切换连接状态，请稍后再试')
    }
    networkChecking.value = true
    try {
      const result = await invoke<NetworkCheck>('vpn_check_network')
      pushLog('info', `[检查网络] ${result.reason}`)
      if (!result.should_redial) return result
      // 检查期间用户可能已经自己点了断开：用户的动作优先，别把刚断开的隧道又连回去
      if (!isConnected.value || disconnecting.value) {
        pushLog('info', '连接已断开，跳过重拨')
        return result
      }
      // 交给 worker 在同一个提权进程里重连：不需要重新授权（macOS 不会再弹密码框），
      // 也避免「断开 + 连接」把状态闪成断开、或拨到用户刚切换的另一个配置。
      networkDialing.value = true
      // 重拨同样要记下起点时间戳：重拨失败也可能很快落盘
      const baselineUpdatedAt = status.value.updated_at
      await invoke('vpn_request_reconnect')
      await waitForConnectOutcome(baselineUpdatedAt)
      if (!isConnected.value) throw new Error('重拨失败，请查看日志后手动重试')
      return result
    } finally {
      networkDialing.value = false
      networkChecking.value = false
    }
  }

  /**
   * 同通道切换：隧道不动，只把运行期策略换成这份配置的规则与模式。
   * 返回 'shared' 表示已切换；'reconnect' 表示通道参数不同，需要断开重连。
   */
  async function switchToProfile(
    profile: VpnProfile,
  ): Promise<'shared' | 'reconnect' | 'none'> {
    if (!isConnected.value) return 'none'
    const shared = await invoke<boolean>('vpn_switch_profile', {
      profile,
      // 同样全量下发：切换后可能马上再切模式，worker 只认这一份规则表
      rules: usableRules(profile.rules ?? []),
      defaultPolicy: RULE_FALLBACK,
    })
    if (!shared) return 'reconnect'
    policyProfileId.value = profile.id
    config.value.vpn_active_profile_id = profile.id
    selectedProfileId.value = profile.id
    await saveConfig()
    pushLog('info', `已切换到配置「${profile.name}」：通道复用，规则已生效`)
    return 'shared'
  }

  async function toggleConnection() {
    if (connecting.value || disconnecting.value) return
    if (isConnected.value || phaseBusy.value) {
      await disconnect()
    } else {
      await connect()
    }
  }

  // ============================ 配置增删改 ============================

  async function addProfile(input: NewVpnProfileInput) {
    const name = input.name.trim() || '新建 VPN 配置'
    const server = input.server.trim()
    // 不预置任何厂商/开发环境规则：默认规则属于用户配置，不能把某套
    // 内网域名写死进生产包。新配置从空规则开始，用户显式添加后才参与分流。

    const now = nowIso()
    const profile: VpnProfile = {
      id: crypto.randomUUID(),
      name,
      server,
      username: input.username?.trim() ?? '',
      password: input.password ?? '',
      password_encrypted: false,
      protocol: input.protocol?.trim() || 'anyconnect',
      connector: 'auto',
      proxy_mode: 'rule',
      rules: [],
      rules_default_policy: 'DIRECT',
      extra_args: input.extra_args ?? [],
      connector_path: '',
      created_at: now,
      updated_at: now,
    }
    // 先乐观显示、再落盘；写盘失败必须整体退回去 —— 否则列表里会留下一条
    // 根本没存下的配置，重启后凭空消失，用户只看到「创建成功但弹窗不关」。
    const previousProfiles = config.value.vpn_profiles
    const previousActive = config.value.vpn_active_profile_id
    const previousSelected = selectedProfileId.value
    config.value.vpn_profiles = [...previousProfiles, profile]
    config.value.vpn_active_profile_id = profile.id
    selectedProfileId.value = profile.id
    try {
      await saveConfig()
    } catch (err) {
      config.value.vpn_profiles = previousProfiles
      config.value.vpn_active_profile_id = previousActive
      selectedProfileId.value = previousSelected
      throw err
    }
    return profile
  }

  async function updateProfile(id: string, patch: Partial<VpnProfile>) {
    const profile = profiles.value.find((p) => p.id === id)
    if (!profile) return
    const previous = { ...profile }
    Object.assign(profile, patch, { updated_at: nowIso() })
    try {
      await saveConfig()
    } catch (err) {
      // 同 addProfile：存不下就把界面上的改动退回去
      Object.assign(profile, previous)
      throw err
    }
  }

  async function deleteProfile(id: string) {
    const profile = profiles.value.find((p) => p.id === id)
    if (!profile) return
    // 只有「正在用这份配置连接」时才拦：连着 A 想删 B 是正常操作，
    // 删掉之后 A 的隧道不受影响（worker 用的参数已经拿到手了）
    if (isConnected.value && status.value.profile_id === id) {
      throw new Error('这份配置正在连接中，先断开再删除')
    }
    const previousProfiles = config.value.vpn_profiles
    const previousActive = config.value.vpn_active_profile_id
    const previousSelected = selectedProfileId.value
    const remaining = profiles.value.filter((p) => p.id !== id)
    config.value.vpn_profiles = remaining
    if (config.value.vpn_active_profile_id === id) {
      config.value.vpn_active_profile_id = remaining[0]?.id ?? ''
    }
    if (selectedProfileId.value === id) {
      selectedProfileId.value = remaining[0]?.id ?? ''
    }
    try {
      await saveConfig()
    } catch (err) {
      config.value.vpn_profiles = previousProfiles
      config.value.vpn_active_profile_id = previousActive
      selectedProfileId.value = previousSelected
      throw err
    }
  }

  /**
   * 切换代理模式。返回是否切换成功 —— 界面先乐观高亮，失败时据此回选上一个。
   *
   * 已连接时走 worker 的运行期切换（规则/全局/直连都是本地布线，立即生效）。
   */
  async function setProxyMode(mode: VpnProxyMode): Promise<boolean> {
    const profile = selectedProfile.value
    if (!profile) return true
    if (modeSwitching.value) return false
    // 配置里已经是这个模式、但 worker 里跑的是另一个：允许再点一次把 worker 纠过来
    const appliedRaw = String(status.value?.applied_mode ?? '').trim().toLowerCase()
    const drifted = isConnected.value && !!appliedRaw && appliedRaw !== mode
    if (profile.proxy_mode === mode && !drifted) return true
    const previous = profile.proxy_mode
    const label = mode === 'rule' ? '规则' : mode === 'global' ? '全局' : '直连'
    modeSwitching.value = true
    try {
      await updateProfile(profile.id, { proxy_mode: mode })
      if (isConnected.value) {
        pushLog('info', `正在把代理模式切换为${label}，等待 worker 确认…`)
        await invoke('vpn_set_proxy_mode', { mode })
        // worker 约 200ms 轮询 mode 文件；全局/直连要撤换 /1 路由和 DNS，
        // 现场可能 2~4 秒。这里等真实 applied_mode，而不是 invoke 返回就收工，
        // 否则 loading 只闪一下、界面又会看起来没反应。
        const reached = await waitForAppliedMode(mode, 10_000)
        if (reached) {
          pushLog('info', `代理模式已切换为${label}：worker 已确认生效`)
        } else {
          pushLog(
            'warn',
            `代理模式已下发为${label}，但 10 秒内没有等到 worker 确认；请查看日志里的 [模式] 行`,
          )
        }
        return true
      }
      pushLog('info', `代理模式已切换为${label}，下次连接生效`)
      return true
    } catch (err: any) {
      pushLog('error', `切换代理模式失败: ${err}`)
      // 配置也要跟着回滚，否则下次连接会用一个根本没切成功的模式
      try {
        await updateProfile(profile.id, { proxy_mode: previous })
      } catch {
        /* 回滚失败就保持原样，至少日志里已经说明 */
      }
      return false
    } finally {
      modeSwitching.value = false
    }
  }

  /** 轮询状态直到 worker 回写目标模式；只用于给 UI 的 loading 定终点。 */
  async function waitForAppliedMode(mode: VpnProxyMode, timeoutMs: number): Promise<boolean> {
    const deadline = Date.now() + timeoutMs
    while (Date.now() < deadline) {
      await new Promise((resolve) => window.setTimeout(resolve, 250))
      await refreshSnapshot()
      const raw = String(status.value?.applied_mode ?? '').trim().toLowerCase()
      if (raw === mode) return true
      if (!isConnected.value) return false
    }
    return false
  }

  /**
   * 规则变更后推给正在运行的 worker。
   *
   * 只推「当前连接中的那个配置」的规则：运行时只有一份规则表，
   * 连着 A 却在编辑 B 时推送，会把 A 的运行期规则覆盖成 B 的。
   *
   * 这里不再用 setTimeout 防抖后立刻返回：规则弹窗的「完成」要等这次
   * invoke 返回，loading 才有真实的终点；弹窗一次只保存一次，不需要防抖。
   */
  async function pushRulesIfConnected() {
    const profile = selectedProfile.value
    if (!profile) return
    // 运行期的规则表属于「当前生效配置」，不是隧道拥有者。
    // 同通道切换后两者会不同，推错对象会把别人的规则顶上去。
    if (!isConnected.value || policyProfileId.value !== profile.id) return
    await invoke('vpn_push_rules', {
      rules: usableRules(profile.rules ?? []),
      defaultPolicy: RULE_FALLBACK,
    })
    // 后端写完后 worker 约 200ms 轮询到；给界面一个能看见的落点，
    // 再刷新一次状态，避免弹窗关掉后日志还没出现。
    await new Promise((resolve) => window.setTimeout(resolve, 300))
    await refreshSnapshot()
    pushLog('info', '规则已热更新，分流布线已按新规则重新下发')
  }

  /**
   * 一次性保存整份规则表与兜底走向（规则弹窗关闭时调用）。
   *
   * 弹窗里所有改动都只在草稿上，关掉时才会走到这里：
   * 写配置一次，已连接且是当前生效配置时再热推送一次。
   */
  async function saveRules(rules: VpnRule[], defaultPolicy: VpnPolicy) {
    const profile = selectedProfile.value
    if (!profile) return
    if (rulesApplying.value) return
    rulesApplying.value = true
    try {
      profile.rules = rules.map((rule) => ({ ...rule }))
      profile.rules_default_policy = defaultPolicy
      await saveConfig()
      await pushRulesIfConnected()
    } finally {
      rulesApplying.value = false
    }
  }

  async function selectProfile(id: string) {
    selectedProfileId.value = id
    config.value.vpn_active_profile_id = id
    await saveConfig()
    // 不同配置可能指定了不同的连接器路径，切换后重新探测
    await refreshConnectors()
  }

  /** 校验单条规则，返回规范化后的匹配值；失败时 reject，交由调用方展示 */
  async function validateRule(kind: VpnRuleKind, value: string): Promise<string> {
    return await invoke<string>('vpn_validate_rule', { kind, value })
  }

  /**
   * 预览一条输入会走哪。
   *
   * 输入可以是域名，也可以是 IPv4 / CIDR 网段；路由注入模式下没有按连接分流，
   * 端口、进程都不参与判定。
   */
  async function previewRule(
    rules: VpnRule[],
    defaultPolicy: VpnPolicy,
    target: string,
  ): Promise<VpnPolicy> {
    const verdict = await invoke<string>('vpn_preview_rules', {
      rules: usableRules(rules),
      defaultPolicy,
      target: target || null,
    })
    return verdict as VpnPolicy
  }

  async function openSessionDir() {
    try {
      await invoke('vpn_open_session_dir')
    } catch (err: any) {
      pushLog('error', `打开目录失败: ${err}`)
    }
  }

  /**
   * 读回会话目录的实际位置。
   *
   * 会话目录首选 Roaming，但那里可能因受控文件夹访问或企业策略不可写，
   * 此时会回退到本地数据目录或临时目录。回退后用户按默认路径是找不到日志的，
   * 所以要把实际位置显示出来，而不是让他去猜。
   */
  async function loadSessionDir() {
    try {
      sessionDir.value = await invoke<SessionDirInfo>('vpn_session_dir_info')
    } catch (err: any) {
      sessionDir.value = null
    }
  }

  // ============================ 生命周期 ============================

  // 配置是异步从后端读回来的，useVpn 初始化时列表可能还是空的。
  // 这里用 watch 兜住：等列表到了再选中「上次用的」那条，否则首次进入会一个都选不中。
  watch(
    () => profiles.value.map((p) => p.id).join(','),
    () => {
      const current = selectedProfileId.value
      if (current && profiles.value.some((p) => p.id === current)) return
      const remembered = config.value.vpn_active_profile_id
      selectedProfileId.value = profiles.value.some((p) => p.id === remembered)
        ? remembered
        : (profiles.value[0]?.id ?? '')
    },
    { immediate: true },
  )

  // 连接器路径是配置级的，换配置或改了路径都要重新探测
  watch(
    () => selectedProfile.value?.connector_path ?? '',
    () => {
      refreshConnectors()
    },
  )

  onMounted(async () => {
    await refreshSnapshot()
    await refreshElevation()
    await refreshConnectors()
    await loadExistingLogs()
    await loadSessionDir()

    unlisteners.push(
      await listen<VpnSnapshotPayload>(EVENT_STATUS, (event) => {
        status.value = event.payload.status
        policyProfileId.value =
          event.payload.policy_profile_id || event.payload.status.profile_id || ''
        owner.value = event.payload.owner ?? null
        if (event.payload.elevation) {
          elevation.value = { ...(elevation.value ?? ({} as ElevationInfo)), hint: event.payload.elevation }
        }
      }),
    )
    unlisteners.push(
      await listen<string[]>(EVENT_LOG, (event) => {
        event.payload.forEach((line) => pushLog(guessLevel(line), line))
      }),
    )
  })

  onUnmounted(() => {
    unlisteners.forEach((unlisten) => unlisten())
    unlisteners.length = 0
  })

  // 用 reactive 包一层：这样在模板里写 vpn.status.phase 就能直接拿到值，
  // 不需要到处写 .value（ref 在 reactive 对象里会被自动解包）。
  return reactive({
    // 状态
    connectors,
    activeConnectors,
    bestConnector,
    manualConnector,
    noConnector,
    status,
    elevation,
    elevationBusy,
    guide,
    logs,
    detecting,
    networkBusy,
    connecting,
    disconnecting,
    modeSwitching,
    rulesApplying,
    phaseBusy,
    isConnected,
    selectedProfileId,
    selectedProfile,
    proxyMode,
    policyProfileId,
    owner,
    canControl,
    identities,
    sharesTunnel,
    switchToProfile,
    profiles,
    // 行为
    refreshConnectors,
    checkNetwork,
    refreshElevation,
    refreshSnapshot,
    setupElevation,
    removeElevation,
    importOpenconnect,
    removeManagedOpenconnect,
    connect,
    disconnect,
    toggleConnection,
    clearLogs,
    openSessionDir,
    sessionDir,
    addProfile,
    updateProfile,
    deleteProfile,
    setProxyMode,
    saveRules,
    selectProfile,
    validateRule,
    previewRule,
    pushLog,
  })
}

/** VPN 面板与 App 之间共享的接口类型 */
export type VpnApi = ReturnType<typeof useVpn>
