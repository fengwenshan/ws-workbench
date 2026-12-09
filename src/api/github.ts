import { invoke } from '@tauri-apps/api/core'
import type {
  GithubAccelSelection,
  GithubAccelStatus,
  GithubHostsSaveResult,
  GithubTestOutcome,
} from '@/types/github'

/** 「GitHub 加速」的命令入口；命令名与 lib.rs 已注册的一致 */

/** 读加速块状态（系统 hosts 里有没有本功能的标记块） */
export function githubAccelStatus(): Promise<GithubAccelStatus> {
  return invoke<GithubAccelStatus>('github_accel_status')
}

/** 执行测速（只读网络，不写 hosts；耗时约 15~30s） */
export function githubAccelTest(): Promise<GithubTestOutcome> {
  return invoke<GithubTestOutcome>('github_accel_test')
}

/** 把选定的「域名 → IP」写进系统 hosts 加速块（会弹提权授权框） */
export function githubAccelApply(
  selections: GithubAccelSelection[],
): Promise<GithubHostsSaveResult> {
  return invoke<GithubHostsSaveResult>('github_accel_apply', { selections })
}

/** 移除系统 hosts 里的加速块（会弹提权授权框） */
export function githubAccelRemove(): Promise<GithubHostsSaveResult> {
  return invoke<GithubHostsSaveResult>('github_accel_remove')
}
