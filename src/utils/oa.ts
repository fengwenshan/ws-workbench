import { errorText } from './error'

/**
 * OA 登录失败文案：网络类错误不把接口地址 / uuid / reqwest 细节带到界面。
 *
 * `compact` 给托盘快捷面板用：去掉「登录失败：」前缀，VPN 提示也只留一句，
 * 避免在窄面板里占两三行。主窗口仍用完整提示。
 */
export function oaLoginErrorMessage(
  error: unknown,
  vpnConnected: boolean,
  compact = false,
): string {
  const raw = errorText(error).replace(/\s+/g, ' ').trim()
  const networkLike =
    !raw ||
    raw === '无法连接 OA' ||
    /error sending request|https?:\/\/|uuid=/i.test(raw)
  if (networkLike) {
    if (compact) {
      return vpnConnected ? '暂时无法访问 OA' : '未连接 VPN，无法访问 OA'
    }
    return vpnConnected
      ? '登录失败：暂时无法访问 OA，请稍后重试'
      : '登录失败：当前未连接 VPN，无法访问 OA。请先连接 VPN，或确认当前在公司内网'
  }
  const text = raw.startsWith('登录失败') ? raw : `登录失败：${raw}`
  return compact ? text.replace(/^登录失败：/, '') : text
}
