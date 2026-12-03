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

const props = withDefaults(defineProps<{ vpnConnected?: boolean }>(), {
  vpnConnected: false,
})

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

defineExpose({ openAdd })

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

/**
 * 网络类错误统一成一句人话：不把接口地址、uuid、reqwest 细节带到界面上。
 * 具体错误只写控制台 / 后端日志，方便排查。
 */
function loginErrorMessage(err: unknown): string {
  const raw = String(err ?? '').replace(/\s+/g, ' ').trim()
  const networkLike =
    !raw ||
    raw === '无法连接 OA' ||
    /error sending request|https?:\/\/|uuid=/i.test(raw)
  if (networkLike) {
    return props.vpnConnected
      ? '登录失败：暂时无法访问 OA，请稍后重试'
      : '登录失败：当前未连接 VPN，无法访问 OA。请先连接 VPN，或确认当前在公司内网'
  }
  return raw.startsWith('登录失败') ? raw : `登录失败：${raw}`
}

async function doLogin(account: OaAccount, browserId: string) {
  if (loggingId.value) return
  loggingId.value = account.id
  try {
    const result = await loginOa(account.id, browserId)
    if (!result.opened) {
      message.warning(result.open_error || '登录完成，但浏览器没有打开')
    } else if (result.mode === 'cookies' && result.synced) {
      message.success(`已在 ${result.browser.name} 登录并同步 OA 登录状态`)
    } else if (result.mode === 'cookies') {
      message.warning(
        result.sync_error
          ? `插件写入登录状态失败: ${result.sync_error}`
          : '已打开 OA，但没等到插件同步登录状态；请确认插件已更新并加载',
      )
    } else {
      message.warning(
        `已用 ${result.browser.name} 打开 OA；完整登录需要 Chrome + Risen OA 插件，项目管理系统可能需要重新登录`,
      )
    }
    await load()
  } catch (err) {
    console.error('[oa] 登录失败', err)
    message.error(loginErrorMessage(err))
  } finally {
    loggingId.value = ''
  }
}
</script>

<template>
  <div v-if="accounts.length > 0 || loadError" class="oa-sublist">
    <p v-if="loadError" class="oa-hint is-error">
      读取失败：{{ loadError }}
      <button class="oa-link" @click="load">重试</button>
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

  </div>

  <OaAccountModal
    :open="modalOpen"
    :account="editing"
    @close="modalOpen = false"
    @saved="onSaved"
  />
</template>

<style scoped>
.oa-sublist {
  margin: 0 8px 8px 20px;
  padding: 4px 0 0 12px;
  border-left: 1px solid var(--border-color);
  display: flex;
  flex-direction: column;
  gap: 4px;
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
