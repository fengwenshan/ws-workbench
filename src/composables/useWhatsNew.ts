import { ref } from 'vue'
import { getAppVersion } from '@/api/app'
import { safeSet, safeTake } from './safeStorage'

/** 更新安装前写入、重启后读取一次的一次性标记 */
const WHATS_NEW_KEY = 'ws-workbench:update:whats-new'

export interface WhatsNewEntry {
  version: string
  notes: string
  date: string
}

/**
 * 记下「刚安装的版本」与它的更新说明。
 *
 * 写在安装命令之前：Windows 安装完会立刻退出进程，等命令返回再写来不及；
 * 如果安装失败，下次启动的版本号仍是旧的，`takeWhatsNew` 会因版本不匹配丢弃。
 */
export async function markWhatsNew(entry: WhatsNewEntry): Promise<void> {
  try {
    await safeSet(WHATS_NEW_KEY, JSON.stringify(entry))
  } catch (err) {
    // 标记失败不能影响安装本身
    console.error('[whats-new] 写入更新标记失败', err)
  }
}

/**
 * 读取并清除标记，只有版本号与当前运行版本一致时才返回。
 *
 * 返回 null 的常见情况：没有更新过、安装失败后回到旧版本、标记损坏/解密失败。
 */
export async function takeWhatsNew(): Promise<WhatsNewEntry | null> {
  // 先取版本：取不到时不消费标记，留给下一次启动
  const current = await getAppVersion()
  if (!current) return null

  // 读取时立刻删除，避免展示过一次后又被下一次启动读到
  const raw = await safeTake(WHATS_NEW_KEY)
  if (!raw) return null

  let parsed: Partial<WhatsNewEntry>
  try {
    parsed = JSON.parse(raw) as Partial<WhatsNewEntry>
  } catch (err) {
    console.error('[whats-new] 解析更新标记失败', err)
    return null
  }
  if (typeof parsed.version !== 'string' || !parsed.version) return null

  // 版本与标记不一致（安装失败后仍运行旧版本）时不展示；
  // 标记已经删除，避免旧版本的更新内容在后续启动里再次出现。
  if (parsed.version !== current) return null

  return {
    version: parsed.version,
    notes: typeof parsed.notes === 'string' ? parsed.notes : '',
    date: typeof parsed.date === 'string' ? parsed.date : '',
  }
}

/** 启动时加载一次；最多读一次，避免 loading 的多次变化重复弹页 */
export function useWhatsNew() {
  const entry = ref<WhatsNewEntry | null>(null)
  let loaded = false

  async function load() {
    if (loaded) return
    loaded = true
    entry.value = await takeWhatsNew()
  }

  function dismiss() {
    entry.value = null
  }

  return { entry, load, dismiss }
}
