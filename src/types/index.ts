import type { VpnProfile, VpnRuleSet } from './vpn'

export type EntityKind = 'group' | 'project'

export interface Selection {
  kind: EntityKind
  id: string
}

export interface AttachmentMeta {
  /** uuid v4，同时是密文 blob 文件名（不含扩展名） */
  id: string
  /** 原始文件名（含扩展名） */
  name: string
  /** 原始字节数 */
  size: number
  /** 扩展名（小写，不含点） */
  ext: string
  /** 毫秒时间戳 */
  created_at: number
  /** 上传时的绝对目录，blob 路径 = <dir>/<id>.wst */
  dir: string
}

/** 快速搜索（⌘/Ctrl+P）的附件条目：附件本身 + 所属实体，用于展示位置并跳转 */
export interface QuickAttachmentItem extends AttachmentMeta {
  entityKind: EntityKind
  entityId: string
  /** 面包屑：分组名，或「分组 / 项目」 */
  entityPath: string
}

/** 快速搜索里的项目条目：名称 / 所属位置 / 识别到的 Git、SVN 地址都可匹配 */
export interface QuickProjectItem {
  id: string
  name: string
  /** 面包屑：分组名 + 项目名；一级项目只有项目名 */
  path: string
  vcsType: VcsType
  /** 未识别到仓库地址时为空串 */
  vcsUrl: string
}

/** 快速搜索选中的结果：附件走预览，项目直接跳转 */
export type QuickPaletteChoose =
  | { kind: 'attachment'; attachment: QuickAttachmentItem }
  | { kind: 'project'; project: QuickProjectItem }

/** 笔记内联资源的只读元信息（来自密文 WST1 明文头，不触发解密） */
export interface AttachmentStat {
  /** 原始（明文）字节数 */
  size: number
  /** 密文文件最后修改时间（毫秒时间戳），取不到为 0 */
  modified_at: number
}

export interface ProjectConfig {
  id: string
  name: string
  source_dir: string
  output_dir: string
  created_at: string
  updated_at: string
  note: string
  attachments: AttachmentMeta[]
  /**
   * layui 打包排除规则（黑名单）。null / undefined 表示沿用全局默认规则
   * （AppConfig.default_exclude）；数组表示项目自己的规则。
   */
  pack_exclude?: string[] | null
  /** 打包时跳过目录名含空格的路径；缺省 / true = 跳过，false = 照常打包 */
  pack_skip_spaced_dirs?: boolean
  /** 打包时跳过文件名含空格的路径；缺省 / true = 跳过，false = 照常打包 */
  pack_skip_spaced_files?: boolean
  /** 点「打包」时是否生成 ZIP 压缩包；缺省 / true = 生成，false = 复制到输出目录 */
  pack_as_zip?: boolean
  /** 打包成功后打开产物目录并选中产物；缺省 / true = 打开，false = 不打开 */
  pack_reveal_output?: boolean
  /** 钉钉群 openConversationId；空 = 该项目打包完不发消息 */
  dingtalk_chat_id?: string | null
  /** 群名，仅用于展示 */
  dingtalk_chat_name?: string | null
  /** 消息带「AI 发送」角标；缺省 true */
  dingtalk_ai_tag?: boolean
}

export interface ProjectGroup {
  id: string
  name: string
  projects: ProjectConfig[]
  /** 是否为默认分组（默认分组不允许删除，但内部项目可删除） */
  is_default?: boolean
  created_at: string
  note: string
  attachments: AttachmentMeta[]
}

export interface AppConfig {
  groups: ProjectGroup[]
  /** 一级项目（不属于任何分组） */
  projects: ProjectConfig[]
  /** 项目树一级顺序：分组 id 与一级项目 id 的混排顺序 */
  tree_order?: string[]
  default_exclude: string[]
  default_exclude_version?: number
  /** VPN 配置列表 */
  vpn_profiles: VpnProfile[]
  /** @deprecated 老版本全局规则集，只读，仅用于一次性迁移到各配置 */
  vpn_rule_sets?: VpnRuleSet[]
  /** 上次选中的 VPN 配置 */
  vpn_active_profile_id: string
  /** 全局默认附件上传目录 */
  default_upload_dir: string | null
  /** 开发者模式：开启后接收内测版（beta）更新；缺省 / false = 只收正式版 */
  developer_mode?: boolean
}

export interface PackResult {
  success: boolean
  total_files: number
  copied_files: number
  skipped_files: number
  elapsed_ms: number
  errors: string[]
  /** 产物的绝对路径：普通打包是输出目录，ZIP 打包是 zip 文件 */
  output_path: string
  /** 本次打包的钉钉通知结果；没配 webhook 时为 null / undefined */
  notify?: NotifyOutcome | null
}

/** 群搜索结果 */
export interface DingtalkGroup {
  id: string
  name: string
}

/** 本机 dws（钉钉 CLI）的可用状态 */
export interface DingtalkStatus {
  installed: boolean
  version: string | null
  authenticated: boolean
  /** 给用户看的一句话（未安装给安装命令，未登录给登录命令） */
  message: string
}

/** 一次钉钉群通知的结果 */
export interface NotifyOutcome {
  ok: boolean
  message: string
}

export interface PackProgress {
  phase: string
  current: number
  total: number
  current_file: string
  percentage: number
}

export type LogLevel = 'info' | 'warn' | 'error' | 'success'

export interface LogEntry {
  id: number
  timestamp: string
  level: LogLevel
  message: string
}

export interface ProjectValidation {
  valid: boolean
  source_exists: boolean
  file_count: number
  warnings: string[]
}

export type ProjectType =
  | 'vue2'
  | 'vue3'
  | 'react'
  | 'layui'
  | 'springboot'
  | 'spring'
  | 'struts2'
  | 'java'
  | 'unknown'

export type VcsType = 'git' | 'svn' | 'none'

export interface VcsInfo {
  vcs_type: VcsType
  /** 远程仓库地址，未检测到为空字符串 */
  url: string
}

export * from './vpn'
