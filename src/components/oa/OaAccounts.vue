<script setup lang="ts">
import { onMounted, ref } from 'vue'
import { Button, Dropdown, Menu, Modal, Spin, message } from 'ant-design-vue'
import { listBrowsers, type BrowserInfo } from '@/api/system'
import {
  deleteOaAccount,
  listOaAccounts,
  loginOa,
  type OaAccount,
} from '@/api/oa'
import OaAccountModal from './OaAccountModal.vue'

defineProps<{ compact?: boolean }>()

const accounts = ref<OaAccount[]>([])
const browsers = ref<BrowserInfo[]>([])
const loading = ref(true)
const loadError = ref('')
const modalOpen = ref(false)
const editing = ref<OaAccount | null>(null)
const loggingId = ref('')

async function load() {
  loading.value = true
  loadError.value = ''
  try {
    accounts.value = await listOaAccounts()
  } catch (err) {
    accounts.value = []
    loadError.value = `${err}`
  } finally {
    loading.value = false
  }
}

async function loadBrowsers() {
  try {
    browsers.value = await listBrowsers()
  } catch {
    browsers.value = []
  }
}

onMounted(() => {
  void load()
  void loadBrowsers()
})

function openAdd() {
  editing.value = null
  modalOpen.value = true
}

function openEdit(account: OaAccount) {
  editing.value = account
  modalOpen.value = true
}

function onSaved(list: OaAccount[]) {
  accounts.value = list
}

function initial(account: OaAccount) {
  return (account.label || account.username).trim().slice(0, 1).toUpperCase()
}

function formatLastLogin(value: string | null) {
  if (!value) return '还未登录过'
  const date = new Date(value)
  if (Number.isNaN(date.getTime())) return value
  return `上次登录 ${date.toLocaleString('zh-CN', { hour12: false })}`
}

function remove(account: OaAccount) {
  Modal.confirm({
    title: `删除账号 ${account.username}？`,
    content: '只删除本机保存的账号，不影响 OA 里的账号。',
    okText: '删除',
    okButtonProps: { danger: true },
    cancelText: '取消',
    onOk: async () => {
      try {
        accounts.value = await deleteOaAccount(account.id)
        message.success('账号已删除')
      } catch (err) {
        message.error(`删除失败: ${err}`)
      }
    },
  })
}

function onLoginMenuClick(account: OaAccount, info: { key: string | number }) {
  void doLogin(account, String(info.key))
}

async function doLogin(account: OaAccount, browserId: string) {
  if (loggingId.value) return
  loggingId.value = account.id
  try {
    const result = await loginOa(account.id, browserId)
    if (result.opened) {
      message.success(`已在 ${result.browser.name} 打开 Risen OA`)
    } else {
      message.warning(result.open_error || '登录完成，但浏览器没有打开')
    }
    await load()
  } catch (err) {
    message.error(`登录失败: ${err}`)
  } finally {
    loggingId.value = ''
  }
}
</script>

<template>
  <div class="oa-accounts" :class="{ 'is-compact': compact }">
    <header class="oa-head">
      <h4>Risen OA</h4>
      <Button
        v-if="accounts.length > 0 || loadError"
        @click="openAdd"
      >添加账号</Button>
    </header>

    <div v-if="loading && accounts.length === 0" class="oa-empty">
      <Spin size="small" />
      <p>正在读取账号…</p>
    </div>

    <div v-else-if="loadError" class="oa-empty">
      <p class="oa-error">读取账号失败: {{ loadError }}</p>
      <Button size="small" @click="load">重试</Button>
    </div>

    <div v-else-if="accounts.length === 0" class="oa-empty">
      <p>还没有保存的 OA 账号</p>
      <Button @click="openAdd">添加账号</Button>
    </div>

    <div v-else class="oa-grid">
      <article v-for="account in accounts" :key="account.id" class="oa-card">
        <div class="oa-card-head">
          <span class="oa-avatar">{{ initial(account) }}</span>
          <div class="oa-title">
            <span class="oa-username" :title="account.username">{{ account.username }}</span>
            <span v-if="account.label" class="oa-label">{{ account.label }}</span>
          </div>
        </div>

        <p class="oa-meta">{{ formatLastLogin(account.last_login_at) }}</p>

        <div class="oa-actions">
          <Dropdown.Button
            size="small"
            :trigger="['click']"
            :loading="loggingId === account.id"
            :disabled="!!loggingId && loggingId !== account.id"
            @click="doLogin(account, 'default')"
          >
            登录
            <template #overlay>
              <Menu @click="onLoginMenuClick(account, $event)">
                <Menu.Item key="default">默认浏览器（默认）</Menu.Item>
                <Menu.Item v-for="browser in browsers" :key="browser.id">
                  <span class="oa-menu-item">
                    <img
                      v-if="browser.icon"
                      :src="browser.icon"
                      alt=""
                      class="oa-menu-icon"
                    />
                    {{ browser.name }}
                  </span>
                </Menu.Item>
              </Menu>
            </template>
          </Dropdown.Button>
          <Button size="small" @click="openEdit(account)">编辑</Button>
          <Button size="small" danger @click="remove(account)">删除</Button>
        </div>
      </article>
    </div>

    <OaAccountModal
      :open="modalOpen"
      :account="editing"
      @close="modalOpen = false"
      @saved="onSaved"
    />
  </div>
</template>

<style scoped>
.oa-accounts {
  display: flex;
  flex-direction: column;
  gap: 12px;
}

.oa-accounts.is-compact .oa-empty {
  min-height: 140px;
}

.oa-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
}

.oa-head h4 {
  margin: 0;
  font-size: 14px;
  font-weight: 600;
  color: var(--text-primary);
}

.oa-grid {
  display: grid;
  grid-template-columns: repeat(auto-fill, minmax(260px, 1fr));
  gap: 12px;
}

.oa-card {
  display: flex;
  flex-direction: column;
  gap: 12px;
  min-height: 148px;
  padding: 16px;
  border: 1px solid var(--border-color);
  border-radius: var(--radius-md);
  background: var(--bg-secondary);
}

.oa-card-head {
  display: flex;
  align-items: center;
  gap: 12px;
  min-width: 0;
}

.oa-avatar {
  flex-shrink: 0;
  width: 40px;
  height: 40px;
  border-radius: var(--radius-md);
  display: flex;
  align-items: center;
  justify-content: center;
  background: var(--primary-soft);
  color: var(--on-primary);
  font-size: 16px;
  font-weight: 600;
}

.oa-title {
  display: flex;
  flex-direction: column;
  gap: 4px;
  min-width: 0;
}

.oa-username {
  font-size: 14px;
  font-weight: 600;
  color: var(--text-primary);
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}

.oa-label {
  font-size: 12px;
  color: var(--text-muted);
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}

.oa-meta {
  margin: 0;
  font-size: 12px;
  color: var(--text-muted);
}

.oa-menu-item {
  display: inline-flex;
  align-items: center;
  gap: 8px;
}

.oa-menu-icon {
  width: 16px;
  height: 16px;
  border-radius: 4px;
  object-fit: cover;
}

.oa-actions {
  margin-top: auto;
  display: flex;
  align-items: center;
  justify-content: flex-end;
  flex-wrap: wrap;
  gap: 8px;
}

.oa-empty {
  min-height: 160px;
  display: flex;
  flex-direction: column;
  align-items: center;
  justify-content: center;
  gap: 12px;
  border: 1px dashed var(--border-color);
  border-radius: var(--radius-lg);
  color: var(--text-muted);
  font-size: 12px;
}

.oa-empty p {
  margin: 0;
}

.oa-error {
  color: var(--danger-text);
  max-width: 480px;
  text-align: center;
  word-break: break-word;
}
</style>
