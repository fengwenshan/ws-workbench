#!/usr/bin/env node
/**
 * 发布日志的生成与落盘。
 *
 * - beta：上一个 tag（含 beta / 正式版）到 HEAD；
 * - 正式版：上一个正式版 tag（vX.Y.Z）到 HEAD，把整段 beta 周期汇总成一条；
 * - 发布脚本自己的提交（更新日志、清单）不写进正文。
 */
import { execFileSync } from 'node:child_process'
import { existsSync, readFileSync, writeFileSync } from 'node:fs'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'

export const ROOT = join(dirname(fileURLToPath(import.meta.url)), '..')
export const CHANGELOG_FILE = 'CHANGELOG.md'
export const CHANGELOG_HEADER = `# 更新日志

> 由发布脚本自动维护：beta 发布按上一个 tag 生成，正式版按上一个正式版 tag 汇总。不要手改已生成的内容。
`

function git(args) {
  return execFileSync('git', args, { cwd: ROOT, encoding: 'utf8' })
}

/** 按创建时间倒序的 tag 列表；取不到时返回空数组 */
function listTags() {
  try {
    return git(['tag', '--sort=-creatordate'])
      .trim()
      .split('\n')
      .filter(Boolean)
  } catch {
    return []
  }
}

/** 上一个 tag；stable=true 时只看 vX.Y.Z 正式版 tag */
export function previousTag(tag, { stable = false } = {}) {
  const releaseTag = stable
    ? /^v\d+\.\d+\.\d+$/
    : /^v\d+\.\d+\.\d+(?:-beta\.\d+)?$/
  const tags = listTags().filter((item) => item !== tag && releaseTag.test(item))
  return tags[0] || ''
}

/** 生成自上一个 tag 以来的提交列表，过滤发布脚本自身的提交 */
function commitLines(prev) {
  const range = prev ? `${prev}..HEAD` : 'HEAD'
  let raw = ''
  try {
    raw = git(['log', '--no-merges', '--pretty=format:* %s (%h)', range]).trim()
  } catch {
    raw = git(['log', '--no-merges', '-10', '--pretty=format:* %s (%h)']).trim()
  }
  return raw
    .split('\n')
    .filter(
      (line) =>
        line &&
        !/^\* (docs\(release\): 更新|release: v.*\[skip ci\])/.test(line),
    )
    .join('\n')
}

/**
 * 与旧 buildChangelog 兼容的正文。
 *
 * @param {string} tag 当前版本 tag（v1.0.28 / v1.0.28-beta.1）
 * @param {{stable?: boolean}} options stable=true 时只按正式版 tag 取区间
 */
export function buildChangelog(tag, { stable = false } = {}) {
  const prev = previousTag(tag, { stable })
  const head = prev ? `自 ${prev} 以来的变更：` : '首次发布，包含以下提交：'
  return `${head}\n\n${commitLines(prev) || '（无提交记录）'}`
}

function today() {
  const d = new Date()
  const pad = (n) => String(n).padStart(2, '0')
  return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}`
}

function normalizeVersion(version) {
  return String(version || '').trim().replace(/^v/, '')
}

/**
 * 插入或替换一个版本段落；同一版本重复执行是幂等的。
 *
 * @returns {{changed: boolean, path: string, text: string}}
 */
export function upsertChangelog(
  version,
  content,
  date = today(),
  filePath = join(ROOT, CHANGELOG_FILE),
) {
  const tag = `v${normalizeVersion(version)}`
  const section = `## ${tag} — ${date}\n\n${String(content || '').trim()}\n`
  const original = existsSync(filePath) ? readFileSync(filePath, 'utf8') : ''
  let text = original.replace(/^\uFEFF/, '')

  if (!text.trim()) {
    text = `${CHANGELOG_HEADER}\n${section}`
  } else {
    const marker = `## ${tag} — `
    const start = text.indexOf(marker)
    if (start >= 0) {
      const next = text.indexOf('\n## ', start + marker.length)
      const end = next === -1 ? text.length : next + 1
      text =
        text.slice(0, start) +
        section +
        (end < text.length ? `\n${text.slice(end)}` : '')
    } else {
      const first = text.indexOf('\n## ')
      text =
        first === -1
          ? `${text.trimEnd()}\n\n${section}`
          : `${text.slice(0, first + 1)}${section}\n${text.slice(first + 1)}`
    }
  }

  text = text.replace(/\r\n/g, '\n').replace(/\n{3,}/g, '\n\n').replace(/\s+$/, '\n')
  const changed = text !== original
  if (changed) writeFileSync(filePath, text)
  return { changed, path: filePath, text }
}

/** CHANGELOG.md 是否已有该版本段落 */
export function hasChangelogEntry(version, filePath = join(ROOT, CHANGELOG_FILE)) {
  if (!existsSync(filePath)) return false
  const tag = `v${normalizeVersion(version)}`.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')
  const text = readFileSync(filePath, 'utf8').replace(/^\uFEFF/, '')
  return new RegExp(`^## ${tag}(?:\\s|$)`, 'm').test(text)
}
