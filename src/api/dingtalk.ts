import { invoke } from '@tauri-apps/api/core'
import type { DingtalkGroup, DingtalkStatus } from '@/types'

/** 探测本机 dws 是否安装、是否已登录（只读本地快照，不触发刷新） */
export function getDingtalkStatus(): Promise<DingtalkStatus> {
  return invoke<DingtalkStatus>('dingtalk_status')
}

/**
 * 往指定群发一条测试消息。
 *
 * 失败时 reject 的是后端整理过的一句话（未安装 / 未登录 / dws 自己的错误文案），
 * 可以直接显示给用户。
 */
export function dingtalkTestSend(chatId: string): Promise<void> {
  return invoke<void>('dingtalk_test_send', { chatId })
}

/** 按关键词搜群（只读）。返回空数组表示没搜到。 */
export function searchDingtalkGroups(query: string): Promise<DingtalkGroup[]> {
  return invoke<DingtalkGroup[]>('dingtalk_search_groups', { query })
}
