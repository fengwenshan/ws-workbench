import { invoke } from '@tauri-apps/api/core'
import type { PlatformInfo } from '@/platform'

/** 系统集成相关命令：打开目录/文件、打开方式、目录校验、平台信息 */

export function openDir(path: string): Promise<string> {
  return invoke<string>('open_dir', { path })
}

/** 用系统默认程序打开文件（附件解密后的预览等） */
export function openFile(path: string): Promise<void> {
  return invoke('open_file', { path })
}

/**
 * 在系统文件管理器中定位并选中路径：macOS 是 Finder，Windows 是资源管理器。
 *
 * 打包产物的「在 Finder 中显示」和 LANLink 文件卡的「打开文件夹」都走这里；
 * 目标已不存在时后端退到最近存在的上级目录打开。
 */
export function revealPath(path: string): Promise<void> {
  return invoke('reveal_path', { path })
}

/** 本机是否还有这个文件：聊天的「重发」按钮只在源文件还在时显示 */
export function fileExists(path: string): Promise<boolean> {
  return invoke<boolean>('file_exists', { path })
}

/** 打开方式菜单里的一项：后端按平台探测到的、真正装了的外部应用 */
export interface OpenWithApp {
  id: string
  name: string
  /** `data:image/png;base64,...`，取不到图标时为 null */
  icon: string | null
  /** 平台默认应用（访达 / 资源管理器） */
  is_default: boolean
}

/** 列出本机可用的打开方式（后端带缓存） */
export function listOpenWithApps(): Promise<OpenWithApp[]> {
  return invoke<OpenWithApp[]>('list_open_with_apps')
}

/** 重新探测（刚装完软件时用） */
export function refreshOpenWithApps(): Promise<OpenWithApp[]> {
  return invoke<OpenWithApp[]>('refresh_open_with_apps')
}

/** 用指定应用打开目录；目录不存在时后端自动退到最近存在的上级 */
export function openWith(path: string, appId: string): Promise<void> {
  return invoke('open_with', { path, appId })
}

/** DeepSeek 工作区插件状态（后端探测本机 DSH desktop profile） */
export interface DeepseekPluginStatus {
  dsh_home: string
  /** DeepSeek Harness 桌面版是否安装（未安装时先提示去装） */
  app_installed: boolean
  profile_ready: boolean
  plugin_installed: boolean
  installed_version: string
  dsh_running: boolean
}

/** 查插件状态：缺插件/版本旧时前端弹确认再装 */
export function deepseekPluginStatus(): Promise<DeepseekPluginStatus> {
  return invoke<DeepseekPluginStatus>('deepseek_plugin_status')
}

/** 设置 → 资源：可下载资源的安装状态与远端版本 */
export interface ResourceStatus {
  id: string
  name: string
  kind: string
  description: string
  available: boolean
  installed: boolean
  installed_version: string | null
  latest_version: string | null
  update_available: boolean
  error: string | null
  note: string | null
  /** 浏览器插件的托管目录；其它资源为 null */
  install_path: string | null
  /** 浏览器插件的包图标（data URL） */
  icon: string | null
  /** 已确认加载该扩展的浏览器 id */
  loaded_in: string[]
}

/** 本机探测到的浏览器（Chrome / Edge / 360 安全浏览器支持加载插件，其余只用于打开地址） */
export interface BrowserInfo {
  id: string
  name: string
  icon: string | null
  /** 能否加载解压扩展（Chromium 内核的 Chrome / Edge / 360 安全浏览器）；Safari / Firefox 只用于登录打开 */
  supports_extensions: boolean
  /** 该浏览器的扩展管理页地址（chrome://extensions、se://extensions/、edge://extensions/） */
  extension_url: string
}

/** 「安装到浏览器」的结果 */
export interface BrowserInstallResult {
  browser: BrowserInfo
  install_path: string
  status: ResourceStatus
}

export function resourceList(force = false): Promise<ResourceStatus[]> {
  return invoke<ResourceStatus[]>('resource_list', { force })
}

export function resourceInstall(id: string): Promise<ResourceStatus> {
  return invoke<ResourceStatus>('resource_install', { id })
}

export function resourceUninstall(id: string): Promise<ResourceStatus> {
  return invoke<ResourceStatus>('resource_uninstall', { id })
}

export function listBrowsers(force = false): Promise<BrowserInfo[]> {
  return invoke<BrowserInfo[]>('list_browsers', { force })
}

/** 下载 / 更新插件包，并打开该浏览器的扩展页与插件目录 */
export function browserExtensionInstall(browserId: string): Promise<BrowserInstallResult> {
  return invoke<BrowserInstallResult>('browser_extension_install', { browserId })
}

/** 只更新包，不打开浏览器 */
export function browserExtensionUpdate(): Promise<ResourceStatus> {
  return invoke<ResourceStatus>('browser_extension_update')
}

/** 重新读一遍「哪些浏览器已加载」，不联网、不下载 */
export function browserExtensionStatus(): Promise<ResourceStatus> {
  return invoke<ResourceStatus>('browser_extension_status')
}

/** 该浏览器是否已加载托管目录里的插件 */
export function browserExtensionLoaded(browserId: string): Promise<boolean> {
  return invoke<boolean>('browser_extension_loaded', { browserId })
}

export function openBrowserExtensions(browserId: string): Promise<void> {
  return invoke<void>('open_browser_extensions', { browserId })
}

/** 点 DeepSeek 时查插件是否有更新（远端检查，失败不阻塞） */
export interface DeepseekPluginUpdate {
  latest_version: string | null
  update_available: boolean
  error: string | null
}

export function deepseekPluginUpdate(): Promise<DeepseekPluginUpdate> {
  return invoke<DeepseekPluginUpdate>('deepseek_plugin_update')
}

/** 写打开请求并唤起 DeepSeek（插件消费后新建/选中左侧工作区） */
export function openDeepseekWorkspace(path: string): Promise<DeepseekPluginStatus> {
  return invoke<DeepseekPluginStatus>('open_deepseek_workspace', { path })
}
/** 直接打开 DeepSeek（不写工作区请求；用户拒绝安装插件时用） */
export function openDeepseekApp(): Promise<void> {
  return invoke<void>('open_deepseek_app')
}

/** 校验并创建目录，返回规范化后的路径 */
export function ensureDir(path: string): Promise<string> {
  return invoke<string>('ensure_dir', { path })
}

/** 目录检测结果（只读，不创建目录） */
export interface DirCheck {
  exists: boolean
  is_dir: boolean
}

/** 检测记录里保存的目录是否还存在，用于「目录失效」提示 */
export function checkDir(path: string): Promise<DirCheck> {
  return invoke<DirCheck>('check_dir', { path })
}

export function getPlatformInfo(): Promise<PlatformInfo> {
  return invoke<PlatformInfo>('get_platform_info')
}

/** 一个 IP 地址（前缀长度取不到时为 null） */
export interface NetworkAddressInfo {
  ip: string
  /** IPv4 / IPv6 */
  family: string
  prefix: number | null
}

/** 一块网卡及其全部 IP；mac 为 null 表示 utun 这类没有 MAC 的虚拟网卡 */
export interface NetworkInterfaceInfo {
  name: string
  mac: string | null
  addresses: NetworkAddressInfo[]
}

/** 本机网络接口信息（设置页「运行环境」展示用） */
export interface NetworkInfo {
  interfaces: NetworkInterfaceInfo[]
}

export function getNetworkInfo(): Promise<NetworkInfo> {
  return invoke<NetworkInfo>('get_network_info')
}
