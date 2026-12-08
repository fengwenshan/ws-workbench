/**
 * 「GitHub 加速」的前后端契约。
 *
 * 字段名与后端 serde 一致，全部 snake_case（与 `src/types/hosts.ts` 同一约定）；
 * invoke 参数按 Tauri 习惯用 camelCase，见 `src/api/github.ts`。
 *
 * 语义：测速（github_accel_test）只读网络；应用 / 移除走 hosts 提权写入链路
 * （返回 HostsSaveResult，同 Hosts 页签的保存 / 还原）。
 */

/** 测速结果里的单个 IP 条目（后端 `github::ProbeEntry`） */
export interface GithubProbeEntry {
  ip: string
  /** 成功次数 / 总尝试次数，如 `2/2` */
  ok_ratio: string
  /** 成功请求平均耗时（秒，两位小数字符串） */
  avg_seconds: string
}

/** 单域名测速结果（后端 `github::DomainResult`） */
export interface GithubDomainResult {
  domain: string
  /** 候选来源：`doh` = DoH 解析，`fallback` = 内置快照 */
  source: 'doh' | 'fallback'
  /** 实测通过并排序后的 top IP（每域名最多 3 个；blocked 时为空） */
  entries: GithubProbeEntry[]
  /** 该域名全部候选 IP 都失败（SNI 疑似封锁或网络不通） */
  blocked: boolean
}

/** 整体测速结果（后端 `github::TestOutcome`） */
export interface GithubTestOutcome {
  domains: GithubDomainResult[]
  /** 所有域名的所有候选都失败——基本是网络不通或全部 SNI 封锁 */
  all_blocked: boolean
}

/** 加速块当前状态（后端 `GithubAccelStatus`） */
export interface GithubAccelStatus {
  /** 系统 hosts 里存在完整的加速块 */
  active: boolean
  /** 块的生成时间（`YYYY-MM-DD HH:MM:SS`，无块时为空） */
  generated_at: string
  /** 块内映射条数 */
  entry_count: number
  /** 块内域名 */
  domains: string[]
  /** 系统 hosts 路径（展示用） */
  hosts_path: string
}

/** 应用时选定的「域名 → IP 列表」（后端 `AccelSelection`） */
export interface GithubAccelSelection {
  domain: string
  ips: string[]
}

/** 与 Hosts 页签共用的写回结果（后端 `HostsSaveResult`） */
export interface GithubHostsSaveResult {
  saved: boolean
  path: string
  backup_id: string
  line_count: number
  size: number
  flushed_dns: boolean
  message: string
}
