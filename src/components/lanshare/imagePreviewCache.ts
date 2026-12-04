import { getLanShareImagePreview } from '@/api/lanshare'

/**
 * 聊天图片预览的读取缓存。
 *
 * 文件卡会随消息列表重建（切换会话、重连后重拉消息）重新挂载，同一张图没必要
 * 每次都走一遍 IPC + base64；但文件随时可能被删掉，所以缓存只在短时间内有效：
 * 过期后重读一次，删掉的文件就退回普通文件卡，不会一直挂着旧缩略图。
 *
 * 淘汰用最朴素的 FIFO：一张预览图通常几百 KB，留住最近 60 张足够覆盖来回切换。
 */
const CACHE_LIMIT = 60
const CACHE_TTL_MS = 15_000

interface CacheEntry {
  task: Promise<string | null>
  at: number
}

const cache = new Map<string, CacheEntry>()

export function loadLanShareImagePreview(path: string): Promise<string | null> {
  const cached = cache.get(path)
  if (cached && Date.now() - cached.at < CACHE_TTL_MS) return cached.task

  const task = getLanShareImagePreview(path).catch(() => null)
  cache.set(path, { task, at: Date.now() })
  if (cache.size > CACHE_LIMIT) {
    const oldest = cache.keys().next().value
    if (oldest) cache.delete(oldest)
  }
  return task
}
