import { invoke } from '@tauri-apps/api/core'
import type { BrowserInfo } from './system'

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
