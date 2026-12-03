import { invoke } from '@tauri-apps/api/core'

/**
 * 往群机器人发一条测试消息。
 *
 * 失败时 reject 的是后端已经脱敏的文案（不含 webhook / access_token），
 * 可以直接显示给用户。
 */
export function testDingtalkWebhook(
  webhook: string,
  secret?: string | null,
): Promise<void> {
  return invoke<void>('dingtalk_test_webhook', {
    webhook,
    secret: secret?.trim() ? secret.trim() : null,
  })
}
