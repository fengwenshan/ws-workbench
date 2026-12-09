<script setup lang="ts">
/**
 * 「安装到浏览器」弹窗。
 *
 * 插件包是同一个解压目录，各浏览器都在自己的扩展页里「加载已解压的扩展程序」；
 * 这里按本机探测到的浏览器逐个给出扩展页地址与打开按钮，已经加载过的浏览器
 * 只显示「已安装」，不再给地址。装没装上由 ResourcePanel 轮询 profile 判断。
 */
import { computed } from 'vue'
import { Button, Modal, Spin, message } from 'ant-design-vue'
import { openBrowserExtensions, openDir, type BrowserInfo } from '@/api/system'
import { platform } from '@/platform'

const props = defineProps<{
  open: boolean
  /** 本机支持扩展的浏览器（顺序即检测顺序） */
  browsers: BrowserInfo[]
  /** 已经加载了插件的浏览器 id */
  loadedIds: string[]
  /** 插件包解压目录 */
  path: string
  /** 有浏览器刚点过「打开扩展页」，正在等 profile 里出现插件 */
  waiting: boolean
}>()

const emit = defineEmits<{
  close: []
  /** 点过「打开扩展页」：父组件据此开始轮询加载状态 */
  'open-page': [browser: BrowserInfo]
}>()

const title = '安装到浏览器'

const loadedCount = computed(
  () => props.browsers.filter((browser) => props.loadedIds.includes(browser.id)).length,
)

function isLoaded(browser: BrowserInfo): boolean {
  return props.loadedIds.includes(browser.id)
}

async function copyPath() {
  try {
    await navigator.clipboard.writeText(props.path)
    message.success('路径已复制')
  } catch (err) {
    message.error(`复制失败: ${err}`)
  }
}

async function openFolder() {
  try {
    await openDir(props.path)
  } catch (err) {
    message.error(`打开目录失败: ${err}`)
  }
}

async function openPage(browser: BrowserInfo) {
  // 扩展页的「加载已解压」会弹文件选择器；先把目录复制好，macOS 可直接
  // Command + Shift + G 粘贴路径跳到目录，Windows 也能在地址栏粘贴。
  if (props.path) await copyPath()
  try {
    await openBrowserExtensions(browser.id)
    emit('open-page', browser)
  } catch (err) {
    message.error(`打开扩展页失败: ${err}`)
  }
}
</script>

<template>
  <Modal :open="open" :title="title" :footer="null" :width="620" @cancel="emit('close')">
    <p class="guide-hint">
      在扩展页打开「开发者模式」，点「加载已解压的扩展程序」，选择下面的目录。
    </p>
    <p v-if="platform.is_macos" class="guide-hint">
      macOS：在访达中按 Command + Shift + G，粘贴插件目录路径可直达对应文件夹。
    </p>

    <div class="guide-list">
      <div v-for="browser in browsers" :key="browser.id" class="guide-row">
        <img v-if="browser.icon" :src="browser.icon" alt="" class="guide-icon" />
        <span v-else class="guide-icon guide-icon-text">{{ browser.name.slice(0, 1) }}</span>
        <span class="guide-name">{{ browser.name }}</span>
        <template v-if="isLoaded(browser)">
          <span class="guide-state is-ok">已安装</span>
        </template>
        <template v-else>
          <code class="guide-url mono">{{ browser.extension_url }}</code>
          <Button size="small" @click="openPage(browser)">打开扩展页</Button>
        </template>
      </div>
    </div>

    <div class="guide-path">
      <code class="mono">{{ path }}</code>
      <Button size="small" @click="copyPath">复制路径</Button>
      <Button size="small" @click="openFolder">打开目录</Button>
    </div>

    <div class="guide-foot">
      <span v-if="waiting" class="guide-wait">
        <Spin size="small" />
        等待检测到插件加载…
      </span>
      <span v-else-if="loadedCount > 0" class="guide-state is-ok">
        已在 {{ loadedCount }} 个浏览器启用
      </span>
      <span v-else></span>
      <Button type="primary" size="small" @click="emit('close')">完成</Button>
    </div>
  </Modal>
</template>

<style scoped>
.guide-hint {
  margin: 0 0 12px;
  font-size: 12px;
  line-height: 1.6;
  color: var(--text-secondary);
}

.guide-list {
  display: flex;
  flex-direction: column;
  gap: 8px;
}

.guide-row {
  display: flex;
  align-items: center;
  gap: 12px;
  min-height: 40px;
  padding: 8px 12px;
  border: 1px solid var(--border-color);
  border-radius: var(--radius-md);
  background: var(--bg-secondary);
}

.guide-icon {
  width: 20px;
  height: 20px;
  flex: none;
  object-fit: contain;
}

.guide-icon-text {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  border-radius: var(--radius-sm);
  background: var(--bg-hover);
  font-size: 12px;
  font-weight: 600;
  color: var(--text-secondary);
}

.guide-name {
  flex: none;
  width: 132px;
  font-size: 13px;
  color: var(--text-primary);
}

.guide-url {
  flex: 1;
  min-width: 0;
  font-size: 12px;
  color: var(--text-muted);
  word-break: break-all;
}

.guide-state {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  margin-left: auto;
  font-size: 12px;
  color: var(--text-muted);
  white-space: nowrap;
}

.guide-state.is-ok {
  color: var(--success-text);
}

.guide-path {
  margin-top: 12px;
  display: flex;
  align-items: center;
  gap: 8px;
  padding: 8px 12px;
  border: 1px solid var(--border-color);
  border-radius: var(--radius-md);
  background: var(--bg-secondary);
}

.guide-path code {
  flex: 1;
  min-width: 0;
  font-size: 12px;
  color: var(--text-primary);
  word-break: break-all;
}

.guide-foot {
  margin-top: 16px;
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
}

.guide-wait {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  font-size: 12px;
  color: var(--text-muted);
}
</style>
