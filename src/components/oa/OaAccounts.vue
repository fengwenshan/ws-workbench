<script setup lang="ts">
import { onMounted, ref } from 'vue'
import { Button, Dropdown, Menu, Modal, message } from 'ant-design-vue'
import { listBrowsers, type BrowserInfo } from '@/api/system'
import {
  deleteOaAccount,
  listOaAccounts,
  loginOa,
  type OaAccount,
} from '@/api/oa'
import OaAccountModal from './OaAccountModal.vue'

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

function lastLogin(account: OaAccount) {
  if (!account.last_login_at) return '还未登录过'
  const date = new Date(account.last_login_at)
  return Number.isNaN(date.getTime())
    ? account.last_login_at
    : `上次登录 ${date.toLocaleString('zh-CN', { hour12: false })}`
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

function onAccountMenuClick(account: OaAccount, info: { key: string | number }) {
  const key = String(info.key)
  if (key === 'edit') {
    openEdit(account)
  } else if (key === 'delete') {
    remove(account)
  } else if (key.startsWith('browser:')) {
    void doLogin(account, key.slice('browser:'.length))
  }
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
  <div class="oa-sublist">
    <div class="oa-sub-head">
      <span class="oa-sub-title">OA 账号</span>
      <Button
        size="small"
        type="text"
        class="oa-add"
        aria-label="添加 OA 账号"
        @click="openAdd"
      >+</Button>
    </div>

    <p v-if="loading && accounts.length === 0" class="oa-hint">读取中…</p>
    <p v-else-if="loadError" class="oa-hint is-error">
      读取失败：{{ loadError }}
      <button class="oa-link" @click="load">重试</button>
    </p>
    <p v-else-if="accounts.length === 0" class="oa-hint">
      还没有账号
      <button class="oa-link" @click="openAdd">添加</button>
    </p>

    <div v-else class="oa-rows">
      <div v-for="account in accounts" :key="account.id" class="oa-row">
        <span class="oa-avatar">{{ initial(account) }}</span>
        <span
          class="oa-name"
          :title="`${account.username} · ${lastLogin(account)}`"
        >{{ account.username }}</span>
        <Button
          size="small"
          type="text"
          class="oa-login"
          :loading="loggingId === account.id"
          :disabled="!!loggingId && loggingId !== account.id"
          @click="doLogin(account, 'default')"
        >登录</Button>
        <Dropdown :trigger="['click']" placement="bottomRight">
          <Button
            size="small"
            type="text"
            class="oa-more"
            aria-label="更多操作"
          >⋯</Button>
          <template #overlay>
            <Menu @click="onAccountMenuClick(account, $event)">
              <Menu.Item
                v-for="browser in browsers"
                :key="`browser:${browser.id}`"
              >
                <span class="oa-menu-item">
                  <img
                    v-if="browser.icon"
                    :src="browser.icon"
                    alt=""
                    class="oa-menu-icon"
                  />
                  用 {{ browser.name }} 登录
                </span>
              </Menu.Item>
              <Menu.Divider v-if="browsers.length > 0" />
              <Menu.Item key="edit">编辑账号</Menu.Item>
              <Menu.Item key="delete" danger>删除账号</Menu.Item>
            </Menu>
          </template>
        </Dropdown>
      </div>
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
.oa-sublist {
  margin: 4px 4px 8px 16px;
  padding: 8px;
  border: 1px solid var(--border-color);
  border-radius: var(--radius-md);
  background: var(--bg-secondary);
  display: flex;
  flex-direction: column;
  gap: 4px;
}

.oa-sub-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
  padding: 0 0 4px;
}

.oa-sub-title {
  font-size: 12px;
  color: var(--text-muted);
}

.oa-add {
  width: 20px;
  min-width: 20px;
  height: 20px;
  padding: 0;
  font-size: 16px;
  line-height: 1;
  color: var(--text-muted);
}

.oa-hint {
  margin: 0;
  padding: 2px 0 2px 4px;
  font-size: 12px;
  line-height: 1.5;
  color: var(--text-muted);
}

.oa-hint.is-error {
  color: var(--danger-text);
  word-break: break-word;
}

.oa-link {
  border: 0;
  background: none;
  padding: 0;
  font-size: 12px;
  color: var(--primary);
  cursor: pointer;
}

.oa-rows {
  display: flex;
  flex-direction: column;
  gap: 2px;
}

.oa-row {
  display: flex;
  align-items: center;
  gap: 6px;
  min-height: 30px;
  padding: 2px 4px;
  border-radius: var(--radius-sm);
}

.oa-row:hover {
  background: var(--bg-hover);
}

.oa-avatar {
  flex-shrink: 0;
  width: 20px;
  height: 20px;
  border-radius: var(--radius-sm);
  display: flex;
  align-items: center;
  justify-content: center;
  background: var(--primary-soft);
  color: var(--primary);
  font-size: 10px;
  font-weight: 600;
}

.oa-name {
  flex: 1;
  min-width: 0;
  font-size: 12px;
  color: var(--text-primary);
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}

.oa-login {
  flex-shrink: 0;
  height: 22px;
  padding: 0 4px;
  font-size: 12px;
  color: var(--primary);
}

.oa-more {
  flex-shrink: 0;
  width: 20px;
  min-width: 20px;
  height: 22px;
  padding: 0;
  font-size: 14px;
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
</style>
