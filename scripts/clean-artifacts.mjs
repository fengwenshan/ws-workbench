/**
 * beta 发布成功后的本地产物清理。
 *
 * 只删一次性构建产物：
 * - `release/` 下的 dmg 与 `.app.tar.gz`（连它们的 `.sig` 边车一起删）；
 * - `src-tauri/target` 下的所有顶层目录（`debug`、`release`、
 *   `aarch64-apple-darwin` / `x86_64-apple-darwin` 这类目标三元组目录、`test-tmp` 等）；
 *   `CACHEDIR.TAG`、`.rustc_info.json` 这类文件留着，target 目录本身也留着。
 * `release/` 里的清单（`latest.json` / `beta-latest.json`）和 Windows 的 exe / msi 不动：
 * 清单是下次发版的参考，exe / msi 在 Windows 上就是安装包本身，多留一会儿不占多少地方。
 *
 * 清理是「发布成功之后」的收尾，任何一步失败都只记日志，不让一次成功的发布变红。
 */
import { existsSync, lstatSync, readdirSync, rmSync } from 'node:fs'
import { join } from 'node:path'

/** 本机能构建的 beta 平台键：macOS 两个架构都能出（Intel 版交叉编），Windows 只有自己 */
export function hostBuildableKeys(platformKey) {
  return platformKey.startsWith('darwin-')
    ? ['darwin-aarch64', 'darwin-x86_64']
    : [platformKey]
}

/**
 * 这次发布成功后要不要清本地产物。
 *
 * 默认等「这台机器能出的平台都发完了」再清：macOS 上先发 Apple Silicon 再发 Intel，
 * 第二次跑完才清；否则第一次发完就把 target 清掉，下一个架构要从头重编一遍。
 * `cleanNow` 对应 `--clean`（这一批不再由本机构建，本次就清），
 * `clean` 对应 `--no-clean`（完全不清）。
 */
export function shouldClean({ platformKey, missing, cleanNow = false, clean = true }) {
  if (!clean) return { clean: false, reason: 'no-clean', pending: [] }
  const pending = hostBuildableKeys(platformKey).filter((key) => missing.includes(key))
  if (pending.length > 0 && !cleanNow) return { clean: false, reason: 'pending', pending }
  return { clean: true, reason: cleanNow ? 'forced' : 'batch-done', pending }
}

/** `release/` 里哪些文件属于一次性构建产物（dmg / app.tar.gz 及其 .sig） */
export function isRemovableArtifact(name) {
  return /\.dmg(\.sig)?$/i.test(name) || /\.app\.tar\.gz(\.sig)?$/i.test(name)
}

/** 列出 `release/` 下要删的构建产物（排序，日志稳定） */
export function listRemovableArtifacts(dir) {
  if (!existsSync(dir)) return []
  return readdirSync(dir)
    .filter((name) => isRemovableArtifact(name))
    .filter((name) => {
      try {
        return lstatSync(join(dir, name)).isFile()
      } catch {
        return false
      }
    })
    .sort()
}

/** 删 `release/` 下的 dmg 与 app.tar.gz；返回删掉 / 没删掉的文件名 */
export function cleanReleaseArtifacts(dir, log = () => {}) {
  const removed = []
  const failed = []
  for (const name of listRemovableArtifacts(dir)) {
    try {
      rmSync(join(dir, name), { force: true, maxRetries: 3, retryDelay: 100 })
      removed.push(name)
    } catch (err) {
      failed.push(name)
      log(`删除 release/${name} 失败（跳过）：${err.message}`)
    }
  }
  return { removed, failed }
}

/**
 * 删掉 `src-tauri/target` 下的所有顶层目录（debug、release、各目标三元组目录、
 * test-tmp 等构建 / 测试产物），target 目录本身和 `CACHEDIR.TAG`、`.rustc_info.json`
 * 这类文件留着。返回删掉 / 保留 / 没删掉的目录名和清掉的体积。
 */
export function cleanTargetBuildOutputs(dir, log = () => {}) {
  if (!existsSync(dir)) return { removed: [], failed: [], kept: [], bytes: 0 }
  let entries = []
  try {
    entries = readdirSync(dir, { withFileTypes: true })
  } catch (err) {
    log(`读取 ${dir} 失败（跳过清理）：${err.message}`)
    return { removed: [], failed: [], kept: [], bytes: 0 }
  }

  const outputs = entries.filter((entry) => entry.isDirectory())
  const kept = entries.filter((entry) => !entry.isDirectory()).map((entry) => entry.name)

  let bytes = 0
  for (const entry of outputs) bytes += sizeOf(join(dir, entry.name))

  const removed = []
  const failed = []
  for (const entry of outputs) {
    try {
      rmSync(join(dir, entry.name), { recursive: true, force: true, maxRetries: 3, retryDelay: 100 })
      removed.push(entry.name)
    } catch (err) {
      failed.push(entry.name)
      log(`删除 src-tauri/target/${entry.name} 失败（跳过）：${err.message}`)
    }
  }
  return { removed, failed, kept, bytes }
}

/** 目录体量，只用于日志里报「清掉了多少」；读不到的部分按 0 算 */
function sizeOf(path) {
  try {
    const st = lstatSync(path)
    if (!st.isDirectory()) return st.size
    return readdirSync(path).reduce((sum, name) => sum + sizeOf(join(path, name)), 0)
  } catch {
    return 0
  }
}

/** 人类可读的体积（日志用） */
export function formatBytes(bytes) {
  if (!Number.isFinite(bytes) || bytes <= 0) return '0 B'
  const units = ['B', 'KB', 'MB', 'GB', 'TB']
  const i = Math.min(units.length - 1, Math.floor(Math.log(bytes) / Math.log(1024)))
  const value = bytes / 1024 ** i
  return `${value >= 10 || i === 0 ? Math.round(value) : value.toFixed(1)} ${units[i]}`
}

/**
 * beta 发布成功后的收尾：先按 shouldClean 判断，再删 `release/` 的安装包和
 * `src-tauri/target` 下的构建输出目录。返回做了哪些事，方便调用方或测试断言。
 */
export function cleanAfterPublish({
  platformKey,
  missing,
  releaseDir,
  targetDir,
  clean = true,
  cleanNow = false,
  log = () => {},
}) {
  const decision = shouldClean({ platformKey, missing, clean, cleanNow })
  if (!decision.clean) {
    if (decision.reason === 'no-clean') {
      log('已指定 --no-clean，保留 release/ 的安装包与 src-tauri/target')
    } else {
      log(`本机还缺平台 ${decision.pending.join(', ')}，保留安装包与 src-tauri/target（下一个平台复用）`)
      log('如果这一批不再由本机构建，加 --clean 立即清理')
    }
    return { cleaned: false, decision }
  }

  const release = cleanReleaseArtifacts(releaseDir, log)
  if (release.removed.length > 0) {
    log(`已删除 release/ 下的安装包: ${release.removed.join(', ')}`)
  } else {
    log('release/ 里没有要删的安装包')
  }

  const target = cleanTargetBuildOutputs(targetDir, log)
  if (target.failed.length > 0) {
    log(`src-tauri/target 有 ${target.failed.length} 个目录没删掉（可能被进程占用）: ${target.failed.join(', ')}`)
  }
  if (target.removed.length > 0) {
    log(`已删除 src-tauri/target 下的目录: ${target.removed.join(', ')}（${formatBytes(target.bytes)}）`)
  } else if (target.failed.length === 0) {
    log('src-tauri/target 下没有目录，跳过')
  }
  if (target.kept.length > 0) {
    log(`保留 src-tauri/target 下的文件: ${target.kept.join(', ')}`)
  }

  return { cleaned: true, decision, release, target }
}
