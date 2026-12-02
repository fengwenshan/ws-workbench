import { invoke } from '@tauri-apps/api/core'
import type { BrowserInfo } from './system'

/** Risen OA 只在这份 VPN 配置下开放（不需要已连接） */
export const OA_VPN_SERVER = 'vpn.risencn.com:1218'

export function isOaVpnServer(server: string | null | undefined) {
  return (server ?? '').trim().toLowerCase() === OA_VPN_SERVER
}

/** 前端可见的 OA 账号（不含密码） */
export interface OaAccount {
  id: string
  username: string
  label: string
  last_login_at: string | null
}

export interface OaAccountInput {
  id?: string
  username: string
  /** 编辑时留空表示不修改 */
  password?: string
  label?: string
}

export interface OaLoginResult {
  browser: BrowserInfo
  opened: boolean
  open_error: string | null
  /** cookies：完整登录 + 插件写入；ticket：旧方式，只把 ticket 交给浏览器 */
  mode: 'cookies' | 'ticket'
  /** 插件是否真的确认写入了 cookie（仅 cookies 模式有意义） */
  synced: boolean
  /** 同步失败原因；成功或 ticket 模式为 null */
  sync_error: string | null
}

export function listOaAccounts(): Promise<OaAccount[]> {
  return invoke<OaAccount[]>('oa_accounts')
}

export function saveOaAccount(input: OaAccountInput): Promise<OaAccount[]> {
  return invoke<OaAccount[]>('oa_account_save', { input })
}

export function deleteOaAccount(id: string): Promise<OaAccount[]> {
  return invoke<OaAccount[]>('oa_account_delete', { id })
}

export function loginOa(accountId: string, browserId: string): Promise<OaLoginResult> {
  return invoke<OaLoginResult>('oa_login', { accountId, browserId })
}
