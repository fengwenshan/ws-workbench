<script setup lang="ts">
import { computed, ref } from 'vue'
import { NodeViewContent, NodeViewWrapper, nodeViewProps } from '@tiptap/vue-3'
import { DownOutlined } from '@ant-design/icons-vue'
import { CODE_LANGUAGES } from '@/editor/note/extensions'
import { ICONS } from '@/editor/note/icons'

/**
 * 代码块的 NodeView 外壳（对齐飞书）。
 *
 * 顶栏：折叠箭头 + 「代码块」标签 + 语言下拉（带搜索）+ 自动换行 + 复制；
 * 下方是代码区（NodeViewContent 渲染文本，语法高亮由 lowlight 的 inline decoration 完成）。
 *
 * 折叠（collapsed）与自动换行（wrap）都写进 node attribute，随 HTML 持久化。
 */
const props = defineProps(nodeViewProps)

const collapsed = computed(() => props.node.attrs.collapsed === true)
const wrap = computed(() => props.node.attrs.wrap === true)

const currentLanguage = computed(() => {
  const language = (props.node.attrs.language as string) || 'plaintext'
  return CODE_LANGUAGES.find((item) => item.value === language)?.label ?? language
})

function toggleCollapse() {
  props.updateAttributes({ collapsed: !collapsed.value })
}

function toggleWrap() {
  props.updateAttributes({ wrap: !wrap.value })
}

function setLanguage(value: string) {
  props.updateAttributes({ language: value })
  langOpen.value = false
}

// ========== 语言下拉（带搜索） ==========
const langOpen = ref(false)
const langQuery = ref('')
const langBtnRef = ref<HTMLElement | null>(null)
const langPanelRef = ref<HTMLElement | null>(null)

const filteredLanguages = computed(() => {
  const q = langQuery.value.trim().toLowerCase()
  if (!q) return CODE_LANGUAGES
  return CODE_LANGUAGES.filter(
    (item) => item.label.toLowerCase().includes(q) || item.value.toLowerCase().includes(q),
  )
})

/** 面板定位：代码块容器 overflow:hidden 会裁掉 absolute 面板，改用 fixed 按按钮位置贴 */
const langPanelStyle = ref<{ top: string; right: string }>({ top: '0px', right: '0px' })

function openLang() {
  langQuery.value = ''
  const btn = langBtnRef.value
  if (btn) {
    const rect = btn.getBoundingClientRect()
    const edge = window.innerWidth - rect.right
    langPanelStyle.value = { top: `${rect.bottom + 4}px`, right: `${edge}px` }
  }
  langOpen.value = true
}

// ========== 复制 ==========
const copied = ref(false)
let copyTimer: ReturnType<typeof setTimeout> | undefined

async function copyCode() {
  try {
    await navigator.clipboard.writeText(props.node.textContent)
    copied.value = true
    if (copyTimer) clearTimeout(copyTimer)
    copyTimer = setTimeout(() => (copied.value = false), 1500)
  } catch {
    // 剪贴板不可用时静默失败
  }
}
</script>

<template>
  <NodeViewWrapper class="code-block" :class="{ 'is-collapsed': collapsed, 'is-selected': selected }">
    <div class="code-block__bar" contenteditable="false">
      <button
        type="button"
        class="cb-collapse"
        :title="collapsed ? '展开' : '折叠'"
        @mousedown.prevent
        @click="toggleCollapse"
      >
        <span v-html="collapsed ? ICONS.collapseRight : ICONS.collapseDown" />
      </button>
      <span class="cb-label">代码块</span>

      <div class="cb-actions">
        <!-- 语言选择 -->
        <div class="cb-lang" ref="langPanelRef">
          <button
            ref="langBtnRef"
            type="button"
            class="cb-btn cb-btn--lang"
            @mousedown.prevent
            @click="openLang"
          >
            <span>{{ currentLanguage }}</span>
            <DownOutlined class="cb-caret" />
          </button>
        </div>

        <button
          type="button"
          class="cb-btn cb-btn--wrap"
          :class="{ 'is-active': wrap }"
          :title="wrap ? '关闭自动换行' : '自动换行'"
          @mousedown.prevent
          @click="toggleWrap"
        >
          <span v-html="ICONS.wrap" />
          <span class="cb-wrap-text">自动换行</span>
        </button>

        <button
          type="button"
          class="cb-btn"
          :title="copied ? '已复制' : '复制'"
          @mousedown.prevent
          @click="copyCode"
        >
          <span v-if="copied" class="cb-copied">已复制</span>
          <span v-else v-html="ICONS.copy" />
        </button>
      </div>
    </div>

    <div v-show="!collapsed" class="code-block__body">
      <pre :class="{ 'is-wrap': wrap }"><NodeViewContent as="code" /></pre>
    </div>

    <!-- 语言面板：fixed 定位，脱离代码块 overflow 裁剪 -->
    <div v-if="langOpen" class="cb-lang-panel" :style="langPanelStyle">
      <input
        v-model="langQuery"
        class="cb-lang-search"
        type="text"
        placeholder="搜索语言"
        @mousedown.stop
      />
      <ul class="cb-lang-list">
        <li v-for="item in filteredLanguages" :key="item.value">
          <button
            type="button"
            class="cb-lang-item"
            :class="{ 'is-active': item.value === (node.attrs.language || 'plaintext') }"
            @mousedown.prevent
            @click="setLanguage(item.value)"
          >
            {{ item.label }}
          </button>
        </li>
      </ul>
    </div>
  </NodeViewWrapper>
</template>

<style scoped>
.code-block {
  margin: 0.6em 0;
  border: 1px solid var(--border-color);
  border-radius: 8px;
  background: var(--code-bg);
  overflow: hidden;
}
.code-block.is-selected {
  border-color: var(--primary);
  box-shadow: 0 0 0 1px var(--primary);
}

/* ===== 顶栏 ===== */
.code-block__bar {
  display: flex;
  align-items: center;
  gap: 6px;
  height: 32px;
  padding: 0 6px;
  background: var(--bg-secondary);
  border-bottom: 1px solid var(--border-color);
  user-select: none;
}
.code-block.is-collapsed .code-block__bar {
  border-bottom: none;
}
.cb-collapse {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  width: 24px;
  height: 24px;
  padding: 0;
  color: var(--text-secondary);
  background: transparent;
  border: none;
  border-radius: 5px;
  cursor: pointer;
}
.cb-collapse:hover {
  color: var(--text-primary);
  background: var(--bg-hover);
}
.cb-collapse :deep(svg) {
  width: 14px;
  height: 14px;
  display: block;
}
.cb-label {
  font-size: 12px;
  font-weight: 600;
  color: var(--text-secondary);
  line-height: 1;
}

.cb-actions {
  display: flex;
  align-items: center;
  gap: 2px;
  margin-left: auto;
}
.cb-btn {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  gap: 3px;
  height: 24px;
  padding: 0 6px;
  font-size: 12px;
  color: var(--text-secondary);
  background: transparent;
  border: none;
  border-radius: 5px;
  cursor: pointer;
}
.cb-btn:hover {
  color: var(--text-primary);
  background: var(--bg-hover);
}
.cb-btn.is-active {
  color: var(--primary);
  background: var(--primary-soft);
}
.cb-btn :deep(svg) {
  width: 14px;
  height: 14px;
  display: block;
}
.cb-btn--lang {
  max-width: 110px;
}
.cb-btn--lang span {
  overflow: hidden;
  white-space: nowrap;
  text-overflow: ellipsis;
}
/* 自动换行：图标 + 文字，学飞书把「自动换行」直接放上去 */
.cb-btn--wrap {
  padding: 0 8px;
}
.cb-wrap-text {
  font-size: 12px;
  white-space: nowrap;
}
.cb-caret {
  font-size: 10px;
  color: var(--text-muted);
}
.cb-copied {
  color: var(--primary);
  white-space: nowrap;
}

/* ===== 语言下拉面板（fixed 定位，脱离代码块 overflow 裁剪） ===== */
.cb-lang-panel {
  position: fixed;
  z-index: 1300;
  width: 180px;
  background: var(--bg-elevated);
  border: 1px solid var(--border-color);
  border-radius: 8px;
  box-shadow: 0 12px 32px rgba(15, 23, 42, 0.16);
  overflow: hidden;
}
.cb-lang-search {
  width: 100%;
  height: 32px;
  padding: 0 10px;
  font-size: 13px;
  color: var(--text-primary);
  background: var(--bg-secondary);
  border: none;
  border-bottom: 1px solid var(--border-color);
  outline: none;
}
.cb-lang-list {
  max-height: 220px;
  margin: 0;
  padding: 4px;
  list-style: none;
  overflow-y: auto;
}
.cb-lang-item {
  display: block;
  width: 100%;
  height: 30px;
  padding: 0 8px;
  font-size: 13px;
  color: var(--text-primary);
  text-align: left;
  background: transparent;
  border: none;
  border-radius: 5px;
  cursor: pointer;
}
.cb-lang-item:hover {
  background: var(--bg-hover);
}
.cb-lang-item.is-active {
  color: var(--primary);
  background: var(--primary-soft);
}

/* ===== 代码区 ===== */
.code-block__body pre {
  margin: 0;
  padding: 12px 14px;
  overflow-x: auto;
  font-family: var(--font-mono);
  font-size: 12.5px;
  line-height: 1.6;
  color: var(--code-fg);
  background: var(--code-bg);
}
.code-block__body pre.is-wrap {
  white-space: pre-wrap;
  word-break: break-word;
}
.code-block__body code {
  font-family: inherit;
  font-size: inherit;
  color: inherit;
  background: transparent;
}
</style>
