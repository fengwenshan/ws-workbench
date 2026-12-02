<script setup lang="ts">
/**
 * 浏览器插件加载引导。
 *
 * 解压加载必须由用户在浏览器扩展页点「加载已解压的扩展程序」，应用只能把目录和
 * 扩展页准备好；装没装上看 ResourcePanel 的轮询结果。
 */
import { computed } from 'vue'
import { Button, Modal, Spin, message } from 'ant-design-vue'
import { openBrowserExtensions, openDir, type BrowserInfo } from '@/api/system'

const props = defineProps<{
  open: boolean
  browser: BrowserInfo | null
  path: string
  waiting: boolean
  loaded: boolean
}>()

const emit = defineEmits<{ close: [] }>()

const title = computed(() =>
  props.browser ? `在 ${props.browser.name} 中安装` : '安装到浏览器',
)

const steps = computed(() => {
  if (props.browser?.id === 'chrome') {
    return [
      '打开扩展管理页：地址栏输入 chrome://extensions，或点右上角 ⋮ → 扩展程序 → 管理扩展程序。',
      '打开右上角「开发者模式」。',
      '点「加载已解压的扩展程序」，选择下面的目录。',
      '首次会提示「开发者模式扩展程序」，点「保留」。',
    ]
  }
  if (props.browser?.id === '360se') {
    return [
      '打开扩展管理页：地址栏输入 se://extensions/。',
      '打开「开发者模式」。',
      '点「加载已解压的扩展程序」，选择下面的目录。',
      '首次会提示「开发者模式扩展程序」，点「保留」。',
    ]
  }
  if (props.browser?.id === 'edge') {
    return [
      '打开扩展管理页：地址栏输入 edge://extensions/，或点右上角 … → 扩展 → 管理扩展。',
      '打开「开发人员模式」。',
      '点「加载解压缩的扩展」，选择下面的目录。',
      '首次会提示「关闭开发人员模式扩展」，点「保留」。',
    ]
  }
  return [
    '打开浏览器的扩展管理页。',
    '打开「开发者模式」。',
    '点「加载已解压的扩展程序」，选择下面的目录。',
  ]
})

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

async function openPage() {
  if (!props.browser) return
  try {
    await openBrowserExtensions(props.browser.id)
  } catch (err) {
    message.error(`打开扩展页失败: ${err}`)
  }
}
</script>

<template>
  <Modal
    :open="open"
    :title="title"
    :footer="null"
    :width="560"
    @cancel="emit('close')"
  >
    <ol class="guide-steps">
      <li v-for="(step, index) in steps" :key="index">{{ step }}</li>
    </ol>

    <div class="guide-path">
      <code class="mono">{{ path }}</code>
      <Button size="small" @click="copyPath">复制路径</Button>
    </div>

    <div class="guide-foot">
      <div class="guide-actions">
        <Button size="small" @click="openFolder">打开插件目录</Button>
        <Button size="small" @click="openPage">打开扩展页</Button>
      </div>
      <span v-if="loaded" class="guide-state is-ok">已加载</span>
      <span v-else-if="waiting" class="guide-state">
        <Spin size="small" />
        等待检测到插件加载…
      </span>
      <Button type="primary" size="small" @click="emit('close')">完成</Button>
    </div>
  </Modal>
</template>

<style scoped>
.guide-steps {
  margin: 0;
  padding-left: 20px;
  display: flex;
  flex-direction: column;
  gap: 8px;
  font-size: 12px;
  line-height: 1.6;
  color: var(--text-secondary);
}

.guide-path {
  margin-top: 16px;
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

.guide-actions {
  display: flex;
  align-items: center;
  gap: 8px;
}

.guide-state {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  font-size: 12px;
  color: var(--text-muted);
  white-space: nowrap;
}

.guide-state.is-ok {
  color: var(--success-text);
}
</style>
