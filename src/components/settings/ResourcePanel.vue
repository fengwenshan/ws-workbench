<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref } from "vue";
import { Button, Dropdown, Menu, Modal, message } from "ant-design-vue";
import {
  browserExtensionInstall,
  browserExtensionLoaded,
  browserExtensionUpdate,
  listBrowsers,
  listOpenWithApps,
  resourceInstall,
  resourceList,
  resourceUninstall,
  type BrowserInfo,
  type ResourceStatus,
} from "@/api/system";
import ChromeExtensionGuide from "./ChromeExtensionGuide.vue";

const props = defineProps<{
  /** 本机有 vpn.risencn.com:1218 配置时才显示 Risen OA 插件卡 */
  oaVpnConfigured: boolean;
}>();

const emit = defineEmits<{
  /** 检查/安装在忙，设置页顶部「重新检测」按钮据此显示检测中 */
  busy: [value: boolean];
}>();

const resources = ref<ResourceStatus[]>([]);
const visibleResources = computed(() =>
  resources.value.filter((resource) => {
    if (resource.kind !== "chrome-extension") return true;
    // 没有 OA VPN 配置时默认隐藏；已经装过 / 正在装的插件保留，别让人找不到卸载入口
    return props.oaVpnConfigured || resource.installed;
  }),
);
const browsers = ref<BrowserInfo[]>([]);
const loading = ref(false);
const busyId = ref("");
const root = ref<HTMLElement | null>(null);
const deepseekIcon = ref<string | null>(null);
let loaded = false;

const guideOpen = ref(false);
const guideBrowser = ref<BrowserInfo | null>(null);
const guidePath = ref("");
const guideWaiting = ref(false);
const guideLoaded = ref(false);
let pollTimer: ReturnType<typeof setTimeout> | null = null;
let pollToken = 0;

const POLL_INTERVAL = 2000;
const POLL_TIMEOUT = 3 * 60 * 1000;

/** DeepSeek 方块图标：复用「打开方式」里取到的应用图标 */
async function loadDeepseekIcon() {
  try {
    const apps = await listOpenWithApps();
    deepseekIcon.value = apps.find((app) => app.id === "deepseek")?.icon ?? null;
  } catch {
    deepseekIcon.value = null;
  }
}

async function loadBrowsers(force = false) {
  try {
    browsers.value = await listBrowsers(force);
  } catch {
    browsers.value = [];
  }
}

async function load(force: boolean) {
  loading.value = true;
  emit("busy", true);
  try {
    resources.value = await resourceList(force);
    loaded = true;
  } catch (err) {
    message.error(`资源检查失败: ${err}`);
  } finally {
    loading.value = false;
    emit("busy", false);
  }
}

/** 设置页顶部「重新检测」调用：强制忽略 5 分钟缓存再查一遍 */
async function recheck() {
  await loadBrowsers(true);
  await load(true);
}

function isExtension(resource: ResourceStatus) {
  return resource.kind === "chrome-extension";
}

/** 还没加载这个扩展的浏览器；用于「安装到浏览器」 */
function installCandidates(resource: ResourceStatus) {
  return browsers.value.filter(
    (browser) => browser.supports_extensions && !resource.loaded_in.includes(browser.id),
  );
}

async function install(resource: ResourceStatus) {
  busyId.value = resource.id;
  emit("busy", true);
  try {
    await resourceInstall(resource.id);
    message.success(resource.installed ? "插件已更新" : "插件已安装");
    await load(false);
  } catch (err) {
    message.error(`安装失败: ${err}`);
  } finally {
    busyId.value = "";
    emit("busy", false);
  }
}

function onBrowserMenuClick(
  resource: ResourceStatus,
  info: { key: string | number },
) {
  const browser = browsers.value.find((item) => item.id === String(info.key));
  if (browser) void installToBrowser(resource, browser);
}

function loadedNames(resource: ResourceStatus) {
  return resource.loaded_in
    .map((id) => browsers.value.find((browser) => browser.id === id)?.name ?? id)
    .join("、");
}

function replaceResource(status: ResourceStatus) {
  const index = resources.value.findIndex((item) => item.id === status.id);
  if (index >= 0) resources.value[index] = status;
  else resources.value.push(status);
}

async function installToBrowser(resource: ResourceStatus, browser: BrowserInfo) {
  if (busyId.value) return;
  busyId.value = resource.id;
  emit("busy", true);
  try {
    const result = await browserExtensionInstall(browser.id);
    replaceResource(result.status);
    guideBrowser.value = result.browser;
    guidePath.value = result.install_path;
    guideLoaded.value = false;
    guideWaiting.value = true;
    guideOpen.value = true;
    startPolling(result.browser);
  } catch (err) {
    message.error(`安装失败: ${err}`);
  } finally {
    busyId.value = "";
    emit("busy", false);
  }
}

function stopPolling() {
  pollToken += 1;
  if (pollTimer) {
    clearTimeout(pollTimer);
    pollTimer = null;
  }
  guideWaiting.value = false;
}

function startPolling(browser: BrowserInfo) {
  stopPolling();
  const token = ++pollToken;
  const deadline = Date.now() + POLL_TIMEOUT;
  guideWaiting.value = true;

  const tick = async () => {
    if (token !== pollToken) return;
    try {
      if (await browserExtensionLoaded(browser.id)) {
        if (token !== pollToken) return;
        guideLoaded.value = true;
        guideWaiting.value = false;
        message.success(`已安装到 ${browser.name}`);
        await load(false);
        return;
      }
    } catch {
      // 读不到配置就继续等，超时后自然停下
    }
    if (Date.now() > deadline) {
      guideWaiting.value = false;
      return;
    }
    if (token === pollToken) {
      pollTimer = setTimeout(tick, POLL_INTERVAL);
    }
  };
  pollTimer = setTimeout(tick, POLL_INTERVAL);
}

function closeGuide() {
  guideOpen.value = false;
  stopPolling();
}

async function updateExtension(resource: ResourceStatus) {
  busyId.value = resource.id;
  emit("busy", true);
  try {
    const status = await browserExtensionUpdate();
    replaceResource(status);
    message.success("已更新，请在浏览器扩展页点「重新加载」生效");
    await load(false);
  } catch (err) {
    message.error(`更新失败: ${err}`);
  } finally {
    busyId.value = "";
    emit("busy", false);
  }
}

function uninstall(resource: ResourceStatus) {
  const extension = isExtension(resource);
  Modal.confirm({
    title: `卸载 ${resource.name}？`,
    content: extension
      ? "先在浏览器扩展页移除插件，再删除本地文件；否则浏览器里会留下损坏的条目。"
      : "会从 DeepSeek 配置里移除插件，重启 DeepSeek 后生效。",
    okText: extension ? "删除本地文件" : "卸载",
    okButtonProps: { danger: true },
    cancelText: "取消",
    onOk: async () => {
      busyId.value = resource.id;
      emit("busy", true);
      try {
        await resourceUninstall(resource.id);
        message.success(
          extension ? "已删除，记得在浏览器扩展页移除插件" : "已卸载，重启 DeepSeek 后生效",
        );
        await load(false);
      } catch (err) {
        message.error(`卸载失败: ${err}`);
      } finally {
        busyId.value = "";
        emit("busy", false);
      }
    },
  });
}

function iconFor(resource: ResourceStatus) {
  if (resource.icon) return resource.icon;
  return resource.kind === "dsh-plugin" ? deepseekIcon.value : null;
}

function fallbackText(resource: ResourceStatus) {
  return resource.kind === "dsh-plugin" ? "DS" : "OA";
}

function statusText(resource: ResourceStatus) {
  if (!resource.available) return "暂未开放";
  if (resource.error) return "检查失败";
  if (resource.update_available) return "有更新";
  if (isExtension(resource)) {
    if (resource.loaded_in.length > 0) return "已安装";
    if (resource.installed) return "已下载";
    return "未安装";
  }
  if (resource.installed) return "已安装";
  return "未安装";
}

function statusClass(resource: ResourceStatus) {
  if (!resource.available) return "is-muted";
  if (resource.error) return "is-error";
  if (resource.update_available) return "is-update";
  if (isExtension(resource) && resource.installed && resource.loaded_in.length === 0) {
    return "is-muted";
  }
  if (resource.installed) return "is-ok";
  return "is-muted";
}

function versionLine(resource: ResourceStatus) {
  if (!resource.available) return resource.note || "规划中";
  const local = resource.installed_version || "—";
  const latest = resource.latest_version || "—";
  return resource.update_available
    ? `本地 ${local} → 最新 ${latest}`
    : `本地 ${local} · 最新 ${latest}`;
}

function focus() {
  root.value?.scrollIntoView({ behavior: "smooth", block: "center" });
}

onMounted(() => {
  // 设置页只挂载一次（v-show 常驻），进来约 0.6s 后静默检查一次，别和首屏抢网络
  if (!loaded) setTimeout(() => void load(false), 600);
  void loadDeepseekIcon();
  void loadBrowsers();
  window.addEventListener("ws-focus-resources", focus);
});
onUnmounted(() => {
  window.removeEventListener("ws-focus-resources", focus);
  stopPolling();
});

defineExpose({ recheck, rechecking: loading });
</script>

<template>
  <section ref="root" class="card">
    <p v-if="loading && visibleResources.length === 0" class="res-empty">正在检查资源版本…</p>

    <div class="res-grid">
      <article
        v-for="resource in visibleResources"
        :key="resource.id"
        class="res-tile"
        :class="{ 'is-unavailable': !resource.available }"
      >
        <div class="res-tile-head">
          <div class="res-icon" :class="`res-icon-${resource.kind}`">
            <img v-if="iconFor(resource)" :src="iconFor(resource)!" alt="" />
            <span v-else class="res-icon-text">{{ fallbackText(resource) }}</span>
          </div>
          <div class="res-title">
            <span class="res-name" :title="resource.name">{{ resource.name }}</span>
            <span class="res-version">{{ versionLine(resource) }}</span>
          </div>
        </div>

        <p class="res-desc">{{ resource.description }}</p>

        <div class="res-foot">
          <span class="res-badge" :class="statusClass(resource)">
            <span class="res-dot"></span>
            {{ statusText(resource) }}
          </span>
          <div class="res-actions">
            <template v-if="!isExtension(resource)">
              <Button
                v-if="resource.available && (!resource.installed || resource.update_available)"
                type="primary"
                size="small"
                :loading="busyId === resource.id"
                @click="install(resource)"
              >{{ resource.installed ? "更新" : "下载安装" }}</Button>
              <Button
                v-if="resource.available && resource.installed"
                size="small"
                danger
                :loading="busyId === resource.id"
                @click="uninstall(resource)"
              >卸载</Button>
              <Button v-if="!resource.available" size="small" disabled>敬请期待</Button>
            </template>

            <template v-else>
              <Button
                v-if="resource.update_available"
                type="primary"
                size="small"
                :loading="busyId === resource.id"
                @click="updateExtension(resource)"
              >更新</Button>

              <template v-if="!resource.update_available && installCandidates(resource).length > 0">
                <Dropdown
                  v-if="installCandidates(resource).length > 1"
                  :trigger="['click']"
                >
                  <Button
                    :type="resource.update_available ? 'default' : 'primary'"
                    size="small"
                    :loading="busyId === resource.id"
                  >{{ resource.installed ? "安装到浏览器" : "安装" }}</Button>
                  <template #overlay>
                    <Menu @click="onBrowserMenuClick(resource, $event)">
                      <Menu.Item
                        v-for="browser in installCandidates(resource)"
                        :key="browser.id"
                      >
                        <span class="browser-menu-item">
                          <img
                            v-if="browser.icon"
                            :src="browser.icon"
                            alt=""
                            class="browser-menu-icon"
                          />
                          {{ browser.name }}
                        </span>
                      </Menu.Item>
                    </Menu>
                  </template>
                </Dropdown>
                <Button
                  v-else
                  :type="resource.update_available ? 'default' : 'primary'"
                  size="small"
                  :loading="busyId === resource.id"
                  @click="installToBrowser(resource, installCandidates(resource)[0])"
                >{{ resource.installed ? "安装到浏览器" : "安装" }}</Button>
              </template>

              <Button
                v-if="resource.installed"
                size="small"
                danger
                :loading="busyId === resource.id"
                @click="uninstall(resource)"
              >卸载</Button>
            </template>
          </div>
        </div>

        <p v-if="resource.error" class="res-error">{{ resource.error }}</p>
        <p
          v-else-if="isExtension(resource) && resource.loaded_in.length > 0"
          class="res-note is-ok"
        >已在 {{ loadedNames(resource) }} 启用</p>
        <p v-else-if="resource.note && resource.available" class="res-note">{{ resource.note }}</p>
      </article>
    </div>

    <ChromeExtensionGuide
      :open="guideOpen"
      :browser="guideBrowser"
      :path="guidePath"
      :waiting="guideWaiting"
      :loaded="guideLoaded"
      @close="closeGuide"
    />
  </section>
</template>

<style scoped>
/* 标题行和「重新检测」由设置页的分区头提供；这里只管列表本身 */
.res-empty {
  margin: 0;
  font-size: 12px;
  color: var(--text-muted);
}

/* 应用方块：自适应网格，窄了自动换行 */
.res-grid {
  display: grid;
  grid-template-columns: repeat(auto-fill, minmax(240px, 1fr));
  gap: 12px;
}

.res-tile {
  display: flex;
  flex-direction: column;
  gap: 12px;
  min-height: 140px;
  padding: 16px;
  border: 1px solid var(--border-color);
  border-radius: var(--radius-md);
  background: var(--bg-secondary);
  transition:
    border-color 0.15s ease,
    box-shadow 0.15s ease,
    transform 0.15s ease;
}
.res-tile:hover {
  border-color: var(--primary);
}
.res-tile.is-unavailable {
  opacity: 0.72;
}

.res-tile-head {
  display: flex;
  align-items: center;
  gap: 12px;
  min-width: 0;
}

/* 方块图标，像启动器里的应用图标 */
.res-icon {
  flex-shrink: 0;
  width: 44px;
  height: 44px;
  border-radius: var(--radius-md);
  display: flex;
  align-items: center;
  justify-content: center;
  overflow: hidden;
  background: var(--bg-tag);
  box-shadow: inset 0 0 0 1px rgba(15, 23, 42, 0.05);
}
.res-icon img {
  width: 100%;
  height: 100%;
  object-fit: cover;
}
.res-icon-text {
  font-size: 15px;
  font-weight: 600;
  letter-spacing: 0.5px;
  color: var(--text-secondary);
}
.res-icon-dsh-plugin {
  background: var(--primary-soft);
}
.res-icon-dsh-plugin .res-icon-text {
  color: var(--on-primary);
}
.res-icon-chrome-extension {
  background: var(--warning-soft);
}
.res-icon-chrome-extension .res-icon-text {
  color: var(--warning-text);
}

.res-title {
  display: flex;
  flex-direction: column;
  gap: 4px;
  min-width: 0;
}
.res-name {
  font-size: 13px;
  font-weight: 600;
  color: var(--text-primary);
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}
.res-version {
  font-size: 12px;
  color: var(--text-muted);
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}

.res-desc {
  margin: 0;
  font-size: 12px;
  line-height: 1.5;
  color: var(--text-secondary);
  display: -webkit-box;
  -webkit-line-clamp: 2;
  -webkit-box-orient: vertical;
  overflow: hidden;
}

/* 状态 + 操作固定在方块底部 */
.res-foot {
  margin-top: auto;
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
}
.res-badge {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  height: 22px;
  padding: 0 8px;
  border-radius: var(--radius-md);
  font-size: 12px;
  white-space: nowrap;
  background: var(--bg-hover);
  color: var(--text-secondary);
}
.res-dot {
  width: 5px;
  height: 5px;
  border-radius: 50%;
  background: currentColor;
  opacity: 0.9;
}
.res-badge.is-ok {
  color: var(--success-text);
  background: rgba(16, 185, 129, 0.12);
}
.res-badge.is-update {
  color: var(--warning-text);
  background: rgba(245, 158, 11, 0.16);
}
.res-badge.is-error {
  color: var(--danger-text);
  background: rgba(239, 68, 68, 0.12);
}
.res-badge.is-muted {
  color: var(--text-muted);
}

.browser-menu-item {
  display: inline-flex;
  align-items: center;
  gap: 8px;
}

.browser-menu-icon {
  width: 16px;
  height: 16px;
  border-radius: 4px;
  object-fit: cover;
}

.res-actions {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  justify-content: flex-end;
  gap: 8px;
}

.res-error,
.res-note {
  margin: 0;
  font-size: 12px;
  line-height: 1.5;
}
.res-error {
  color: var(--danger-text);
}
.res-note {
  color: var(--warning-text);
}
.res-note.is-ok {
  color: var(--success-text);
}
</style>
