<script setup lang="ts">
import { computed, onMounted, ref } from 'vue'
import { Modal, message } from 'ant-design-vue'
import {
  githubAccelApply,
  githubAccelRemove,
  githubAccelStatus,
  githubAccelTest,
} from '@/api/github'
import type {
  GithubAccelStatus,
  GithubTestOutcome,
} from '@/types/github'

/**
 * 「GitHub 加速」页签：测速各 GitHub 域名的可用 IP，一键写进系统 hosts
 * 加速块（复用 Hosts 页签的提权写入链路），随时一键移除。
 *
 * 手动触发，无后台任务、无轮询（状态就是系统 hosts 本身，进页签查一次），
 * 所以不像休眠 / Hosts 页签那样需要 `active` prop 控制节拍。
 * 写 hosts 会弹系统授权框（macOS 管理员 / Windows UAC），每次写前自动备份。
 */

// ============================ 状态 ============================

const loading = ref(true)
const testing = ref(false)
const applying = ref(false)
const removing = ref(false)
const error = ref('')
const status = ref<GithubAccelStatus | null>(null)
const outcome = ref<GithubTestOutcome | null>(null)

/** 测速进度提示（测速约 15~30s，给个「在第几个域名」的粗粒度反馈做不到——
 * 后端一次性返回，这里只给整体进行中状态） */
const testHint = '正在对 12 个 GitHub 域名解析并实测候选 IP，约 15~30 秒…'

/** 应用成功后的浏览器 DNS 缓存提醒（仅操作后出现一次，可关闭） */
const showBrowserTip = ref(false)

/** 过期结果守卫：测速开始时递增，响应回来时对不上就丢弃（组件也可能已卸载） */
let testRevision = 0

async function loadStatus(): Promise<void> {
  loading.value = true
  error.value = ''
  try {
    status.value = await githubAccelStatus()
  } catch (err) {
    error.value = String(err)
  } finally {
    loading.value = false
  }
}

onMounted(() => {
  void loadStatus()
})

// ============================ 测速 ============================

async function handleTest(): Promise<void> {
  if (testing.value) return
  testing.value = true
  error.value = ''
  const revision = ++testRevision
  try {
    const result = await githubAccelTest()
    if (revision !== testRevision) return
    outcome.value = result
    if (result.all_blocked) {
      error.value = '所有域名的候选 IP 都测速失败：网络可能不通，或线路对 GitHub 做了域名级封锁'
    }
  } catch (err) {
    if (revision !== testRevision) return
    error.value = String(err)
  } finally {
    if (revision === testRevision) testing.value = false
  }
}

/** 有任何可用的测速结果（至少一个域名有可用 IP） */
const hasResults = computed(
  () => outcome.value !== null && !outcome.value.all_blocked && selectableEntries().length > 0,
)

/** 可应用的域名：测速成功且用户勾选了 IP 的（默认全选 top1） */
function selectableEntries(): { domain: string; ips: string[] }[] {
  if (!outcome.value) return []
  return outcome.value.domains
    .filter((d) => !d.blocked && d.entries.length > 0)
    .map((d) => ({ domain: d.domain, ips: d.entries.map((e) => e.ip) }))
}

// ============================ 应用 / 移除 ============================

async function handleApply(): Promise<void> {
  if (applying.value || !hasResults.value) return
  applying.value = true
  error.value = ''
  try {
    const result = await githubAccelApply(selectableEntries())
    if (result.saved) {
      message.success(result.message)
      showBrowserTip.value = true
    } else {
      message.info(result.message)
    }
    outcome.value = null
    await loadStatus()
  } catch (err) {
    error.value = String(err)
  } finally {
    applying.value = false
  }
}

function confirmRemove(): void {
  if (removing.value) return
  Modal.confirm({
    title: '移除 GitHub 加速条目',
    content: '会从系统 hosts 删除本功能的加速块（移除前自动备份，需要系统授权），域名解析恢复系统默认。继续？',
    okText: '移除',
    okType: 'danger',
    cancelText: '取消',
    async onOk() {
      removing.value = true
      error.value = ''
      try {
        const result = await githubAccelRemove()
        if (result.saved) message.success(result.message)
        else message.info(result.message)
        outcome.value = null
        await loadStatus()
      } catch (err) {
        error.value = String(err)
      } finally {
        removing.value = false
      }
    },
  })
}

// ============================ 展示辅助 ============================

const activeDomainsLabel = computed(() => {
  if (!status.value?.active) return ''
  const count = status.value.entry_count
  const domains = status.value.domains.length
  return `${count} 条映射 · ${domains} 个域名`
})

/** 候选来源标签 */
function sourceLabel(source: string): string {
  return source === 'doh' ? 'DoH 解析' : '内置快照'
}
</script>

<template>
  <div class="github-panel">
    <!-- 操作栏 -->
    <div class="github-toolbar">
      <div class="github-status" :class="{ active: status?.active }">
        <template v-if="loading">读取中…</template>
        <template v-else-if="status?.active">
          加速已启用 · {{ activeDomainsLabel }}
          <template v-if="status.generated_at"> · {{ status.generated_at }} 生成</template>
        </template>
        <template v-else>未启用加速</template>
      </div>
      <div class="github-actions">
        <button
          v-if="status?.active"
          class="btn btn-danger-ghost"
          :disabled="removing || applying"
          @click="confirmRemove"
        >
          {{ removing ? '移除中…' : '移除加速' }}
        </button>
        <button
          class="btn btn-primary"
          :disabled="testing || applying"
          @click="handleTest"
        >
          {{ testing ? '测速中…' : outcome ? '重新测速' : '开始测速' }}
        </button>
        <button
          v-if="hasResults"
          class="btn btn-primary"
          :disabled="applying || testing"
          @click="handleApply"
        >
          {{ applying ? '写入中…' : '应用到 hosts' }}
        </button>
      </div>
    </div>

    <!-- 测速进行中提示 -->
    <div v-if="testing" class="github-hint">{{ testHint }}</div>

    <!-- 错误条 -->
    <div v-if="error" class="github-error">
      <span>{{ error }}</span>
      <button type="button" title="关闭" @click="error = ''">×</button>
    </div>

    <!-- 应用成功的浏览器缓存提醒（仅操作后出现，可关闭） -->
    <div v-if="showBrowserTip" class="github-tip">
      <span>已写入 hosts。浏览器如仍访问缓慢，重启浏览器以清除其内部 DNS 缓存。</span>
      <button type="button" title="知道了" @click="showBrowserTip = false">×</button>
    </div>

    <!-- 测速结果表 -->
    <div v-if="outcome" class="github-results">
      <div class="results-head">
        <span>测速结果 · 每域名保留最快的 3 个 IP</span>
        <span v-if="!outcome.all_blocked" class="results-note">写入前会自动备份 hosts</span>
      </div>
      <table class="results-table">
        <thead>
          <tr>
            <th>域名</th>
            <th>选中 IP</th>
            <th>成功率</th>
            <th>平均耗时</th>
            <th>候选来源</th>
          </tr>
        </thead>
        <tbody>
          <tr v-for="domain in outcome.domains" :key="domain.domain">
            <td class="mono domain-cell">{{ domain.domain }}</td>
            <td v-if="domain.blocked" colspan="4" class="blocked-cell">
              <span class="blocked-tag">不可用</span>
              <span class="blocked-note">全部候选失败，疑似域名级封锁，本次不写入</span>
            </td>
            <template v-else>
              <td class="mono ip-cell">
                <div v-for="entry in domain.entries" :key="entry.ip" class="ip-line">
                  {{ entry.ip }}
                </div>
              </td>
              <td class="mono">{{ domain.entries[0]?.ok_ratio }}</td>
              <td class="mono">{{ domain.entries[0]?.avg_seconds }}s</td>
              <td>{{ sourceLabel(domain.source) }}</td>
            </template>
          </tr>
        </tbody>
      </table>
    </div>

    <!-- 空态：还没测速 -->
    <div v-else-if="!loading" class="github-empty">
      <p>当前网络访问 GitHub 慢或超时时，可以在这里测速并挑出可用 IP 写进系统 hosts。</p>
      <p>点「开始测速」通常需要 15~30 秒；写入需要系统授权，可随时一键移除。</p>
    </div>
  </div>
</template>

<style scoped>
.github-panel {
  display: flex;
  flex-direction: column;
  gap: 12px;
  height: 100%;
  overflow-y: auto;
  padding: 16px;
}

.github-toolbar {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
}

.github-status {
  font-size: 13px;
  color: var(--text-muted);
}
.github-status.active {
  color: var(--success);
}

.github-actions {
  display: flex;
  align-items: center;
  gap: 8px;
  flex-shrink: 0;
}

.github-hint {
  font-size: 12px;
  color: var(--text-muted);
}

.github-error {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
  padding: 8px 12px;
  border: 1px solid var(--danger);
  border-radius: var(--radius-md);
  background: var(--danger-soft);
  color: var(--danger);
  font-size: 12px;
}

.github-tip {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
  padding: 8px 12px;
  border: 1px solid var(--success);
  border-radius: var(--radius-md);
  background: var(--success-soft);
  color: var(--text-primary);
  font-size: 12px;
}

.github-error button,
.github-tip button {
  border: none;
  background: transparent;
  color: inherit;
  font-size: 14px;
  line-height: 1;
  cursor: pointer;
  padding: 2px 4px;
}

/* 结果表：等宽字体 + 发丝线 */
.github-results {
  border: 1px solid var(--border-color);
  border-radius: var(--radius-md);
  overflow: hidden;
}

.results-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
  padding: 10px 12px;
  border-bottom: 1px solid var(--border-color);
  background: var(--bg-secondary);
  font-size: 12px;
  color: var(--text-secondary);
}

.results-note {
  color: var(--text-muted);
}

.results-table {
  width: 100%;
  border-collapse: collapse;
  font-size: 12px;
}

.results-table th {
  padding: 6px 12px;
  text-align: left;
  font-weight: 500;
  color: var(--text-muted);
  border-bottom: 1px solid var(--border-color);
}

.results-table td {
  padding: 6px 12px;
  color: var(--text-primary);
  border-bottom: 1px solid var(--border-color);
  vertical-align: top;
}

.results-table tbody tr:last-child td {
  border-bottom: none;
}

.domain-cell {
  color: var(--text-secondary);
}

.ip-cell {
  white-space: nowrap;
}

.ip-line {
  line-height: 1.6;
}

.blocked-cell {
  color: var(--text-muted);
}

.blocked-tag {
  display: inline-block;
  margin-right: 8px;
  padding: 1px 6px;
  border-radius: var(--radius-sm);
  background: var(--bg-tag);
  color: var(--text-muted);
  font-size: 12px;
}

.blocked-note {
  font-size: 12px;
}

.github-empty {
  padding: 32px 16px;
  text-align: center;
  color: var(--text-muted);
  font-size: 13px;
  line-height: 2;
}
</style>
