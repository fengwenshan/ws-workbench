<script setup lang="ts">
import { ref, reactive, watch, computed, nextTick, onMounted, onUnmounted } from 'vue'
import { Checkbox, Select, message } from 'ant-design-vue'
import type { DingtalkGroup, DingtalkStatus, LogLevel, ProjectConfig, ProjectType, VcsInfo } from '@/types'
import {
  detectProjectType as detectProjectTypeCommand,
  detectVcs as detectVcsCommand,
} from '@/api/project'
import { dingtalkTestSend, getDingtalkStatus, searchDingtalkGroups } from '@/api/dingtalk'
import { checkDir } from '@/api/system'
import { pickDirectory } from '@/utils/dialog'
import { basename, joinPath } from '@/utils/path'
import { platform } from '@/platform'
import RulesEditor from '@/components/RulesEditor.vue'

const sourceTextarea = ref<HTMLTextAreaElement | null>(null)
const outputTextarea = ref<HTMLTextAreaElement | null>(null)

// 自动调整 textarea 高度
function autoResize(el: HTMLTextAreaElement | null) {
  if (!el) return
  el.style.height = 'auto'
  el.style.height = el.scrollHeight + 'px'
}

const props = withDefaults(
  defineProps<{
    project: ProjectConfig | null
    /** 全局默认排除规则：项目未单独配置时沿用，也是「恢复默认」的目标 */
    defaultExclude?: string[]
  }>(),
  { defaultExclude: () => [] },
)

const emit = defineEmits<{
  update: [id: string, data: Partial<ProjectConfig>]
  pack: [project: ProjectConfig, asZip: boolean]
  log: [level: LogLevel, message: string]
}>()

const localProject = ref<ProjectConfig | null>(null)
const projectType = ref<ProjectType>('unknown')
// 仓库地址复制反馈（需要在项目切换的 watch 之前声明）
const copied = ref(false)
let copiedTimer: ReturnType<typeof setTimeout> | null = null
let saveTimer: any = null

watch(() => props.project, (newVal) => {
  // 切换/删除项目时，先把还没落盘的修改立即提交：debounce 只有 500ms，
  // 改完名字/规则马上点另一个项目，原来的实现会直接丢掉这次编辑
  if (saveTimer) {
    clearTimeout(saveTimer)
    saveTimer = null
    saveProjectNow()
  }
  copied.value = false
  if (newVal) {
    localProject.value = { ...newVal }
  } else {
    // 项目被删除时，清空所有本地状态
    localProject.value = null
  }
}, { immediate: true })

// 源目录和输出目录变化时自动调整 textarea 高度
watch(
  () => [localProject.value?.source_dir, localProject.value?.output_dir],
  async () => {
    await nextTick()
    autoResize(sourceTextarea.value)
    autoResize(outputTextarea.value)
  }
)

// 源目录变化时检测项目类型与版本控制信息
let detectTimer: any = null
let pendingDetect = 0
const detecting = ref(false)
const vcsInfo = ref<VcsInfo | null>(null)
// 源目录是否已不存在（只影响提示与「识别」按钮，不改任何数据）
const sourceMissing = ref(false)
let sourceCheckSeq = 0

watch(
  () => localProject.value?.source_dir,
  (dir) => {
    if (detectTimer) clearTimeout(detectTimer)
    // 先重置为未知，避免旧类型残留导致误操作
    projectType.value = 'unknown'
    vcsInfo.value = null
    sourceMissing.value = false
    if (!dir) return
    detectTimer = setTimeout(() => {
      detectProjectType(dir)
      detectVcs(dir)
      checkSourceDir(dir)
    }, 250)
  },
  { immediate: true }
)

// 目录失效时给出提示：记录还在，重新选目录即可恢复，笔记/附件/排除规则都不受影响
async function checkSourceDir(dir: string) {
  const seq = ++sourceCheckSeq
  try {
    const status = await checkDir(dir)
    if (seq === sourceCheckSeq && localProject.value?.source_dir === dir) {
      sourceMissing.value = !status.is_dir
    }
  } catch {
    if (seq === sourceCheckSeq) sourceMissing.value = false
  }
}

async function detectProjectType(dir: string) {
  if (!dir) {
    projectType.value = 'unknown'
    return
  }
  pendingDetect++
  detecting.value = true
  try {
    const type = await detectProjectTypeCommand(dir)
    // 防止异步返回时目录已变化
    if (localProject.value?.source_dir === dir) {
      projectType.value = type
    }
  } catch (err) {
    if (localProject.value?.source_dir === dir) {
      projectType.value = 'unknown'
    }
  } finally {
    pendingDetect--
    if (pendingDetect <= 0) {
      pendingDetect = 0
      detecting.value = false
    }
  }
}

// 检测源目录的版本控制类型与远程仓库地址
async function detectVcs(dir: string) {
  if (!dir) {
    vcsInfo.value = null
    return
  }
  try {
    const info = await detectVcsCommand(dir)
    // 防止异步返回时目录已变化
    if (localProject.value?.source_dir === dir) {
      vcsInfo.value = info && info.vcs_type !== 'none' ? info : null
    }
  } catch (err) {
    if (localProject.value?.source_dir === dir) {
      vcsInfo.value = null
    }
  }
}

// 手动触发识别（跳过防抖，立即执行）
function refreshProjectType() {
  if (detectTimer) {
    clearTimeout(detectTimer)
    detectTimer = null
  }
  const dir = localProject.value?.source_dir || ''
  if (!dir) {
    projectType.value = 'unknown'
    vcsInfo.value = null
    return
  }
  projectType.value = 'unknown'
  vcsInfo.value = null
  detectProjectType(dir)
  detectVcs(dir)
  checkSourceDir(dir)
}

// 是否可手动识别（源目录存在时可用；目录失效只影响识别，不影响记录）
const canDetect = computed(
  () => !!localProject.value?.source_dir && !sourceMissing.value,
)

// 是否为 Layui 项目（只有 Layui 项目支持打包）
const canPack = computed(() => projectType.value === 'layui' && !sourceMissing.value)

const typeLabel = computed(() => {
  switch (projectType.value) {
    case 'layui': return 'Layui 项目'
    case 'vue2': return 'Vue2 项目'
    case 'vue3': return 'Vue3 项目'
    case 'react': return 'React 项目'
    case 'springboot': return 'Spring Boot 项目'
    case 'spring': return 'Spring 项目'
    case 'struts2': return 'Struts2 项目'
    case 'java': return 'Java 项目'
    default: return '未知类型项目'
  }
})

// 版本控制类型展示名（仅在检测到 git/svn 时展示）
const vcsTypeLabel = computed(() => {
  switch (vcsInfo.value?.vcs_type) {
    case 'git': return 'Git'
    case 'svn': return 'SVN'
    default: return ''
  }
})

// 点击 Git / SVN 标签或地址复制远程仓库地址，短暂显示「已复制」反馈
async function copyText(text: string) {
  try {
    await navigator.clipboard.writeText(text)
    return true
  } catch {
    // 某些 WebView 下 Clipboard API 不可用，退回文本框复制
  }
  try {
    const textarea = document.createElement('textarea')
    textarea.value = text
    textarea.style.position = 'fixed'
    textarea.style.opacity = '0'
    document.body.appendChild(textarea)
    textarea.select()
    const ok = document.execCommand('copy')
    document.body.removeChild(textarea)
    return ok
  } catch {
    return false
  }
}

async function copyVcsUrl() {
  const url = vcsInfo.value?.url
  if (!url) return
  const ok = await copyText(url)
  if (!ok) {
    emit('log', 'error', '复制仓库地址失败，请手动选中地址复制')
    return
  }
  copied.value = true
  emit('log', 'success', `已复制仓库地址: ${url}`)
  if (copiedTimer) clearTimeout(copiedTimer)
  copiedTimer = setTimeout(() => {
    copied.value = false
  }, 1500)
}

onUnmounted(() => {
  if (copiedTimer) clearTimeout(copiedTimer)
  // 切项目时父组件用 :key 重建本组件，卸载前把没落盘的编辑先提交，
  // 否则改完名字/打包规则 500ms 内点走就会丢
  if (saveTimer) {
    clearTimeout(saveTimer)
    saveTimer = null
    saveProjectNow()
  }
})

const selectedProject = computed(() => localProject.value)

// ============================ 打包排除规则 ============================

/**
 * 只有 layui 项目需要打包规则；已经配置过规则的项目即使类型暂时识别失败
 * （源目录失效等）也继续显示，避免规则「消失」后没法改回来。
 */
const showPackRules = computed(
  () => projectType.value === 'layui' || !!localProject.value?.pack_exclude?.length,
)

/** 规则按 .gitignore 语法原样保存，只去掉首尾空白并去重 */
function normalizePackRules(rules: string[]): string[] {
  const out: string[] = []
  for (const rule of rules) {
    const value = rule.trim()
    if (value && !out.includes(value)) out.push(value)
  }
  return out
}

/** 编辑器的值：项目没配置时展示全局默认规则（继承），改一下就落成项目自己的规则 */
const packRules = computed<string[]>({
  get: () => localProject.value?.pack_exclude ?? props.defaultExclude ?? [],
  set: (rules) => {
    if (!localProject.value) return
    const normalized = normalizePackRules(rules)
    // 空数组在打包器里等于「不排除」，会把 .git、node_modules 一起打进去；
    // 清空时回到继承默认规则
    localProject.value.pack_exclude = normalized.length ? normalized : null
    debouncedSave()
  },
})

/** 规则来源：项目自己配过就是「项目自定义」，否则沿用全局默认 */
const packRulesInherited = computed(() => !localProject.value?.pack_exclude)

/** 含空格的目录 / 文件是否跳过；老项目没有字段时默认跳过 */
const skipSpacedDirs = computed({
  get: () => localProject.value?.pack_skip_spaced_dirs ?? true,
  set: (value: boolean) => {
    if (!localProject.value) return
    localProject.value.pack_skip_spaced_dirs = value
    debouncedSave()
  },
})
const skipSpacedFiles = computed({
  get: () => localProject.value?.pack_skip_spaced_files ?? true,
  set: (value: boolean) => {
    if (!localProject.value) return
    localProject.value.pack_skip_spaced_files = value
    debouncedSave()
  },
})
/** 点「打包」时生成 ZIP 压缩包；老项目没有字段时默认生成 */
const packAsZip = computed({
  get: () => localProject.value?.pack_as_zip ?? true,
  set: (value: boolean) => {
    if (!localProject.value) return
    localProject.value.pack_as_zip = value
    debouncedSave()
  },
})
/** 打包成功后打开产物所在目录并选中产物；老项目没有字段时默认打开 */
const revealOutput = computed({
  get: () => localProject.value?.pack_reveal_output ?? true,
  set: (value: boolean) => {
    if (!localProject.value) return
    localProject.value.pack_reveal_output = value
    debouncedSave()
  },
})
/** 系统文件管理器的说法不同：Finder / 资源管理器 */
const revealLabel = computed(() => {
  if (platform.is_windows) return '打包后在文件资源管理器中显示'
  if (platform.is_macos) return '打包后在 Finder 中显示'
  return '打包后在文件管理器中显示'
})

// ============================ 钉钉通知 ============================

/** 打包结束后把 zip 发到哪个群（openConversationId）；空 = 不发 */
const dingtalkChatId = computed({
  get: () => localProject.value?.dingtalk_chat_id ?? '',
  set: (value: string) => {
    if (!localProject.value) return
    localProject.value.dingtalk_chat_id = value === '' ? null : value
    debouncedSave()
  },
})

/** 本机 dws 的安装 / 登录状态。异步状态必须显示，否则发送失败时用户不知道原因 */
const dingtalkStatus = ref<DingtalkStatus | null>(null)
const testingNotify = ref(false)

async function refreshDingtalkStatus() {
  try {
    dingtalkStatus.value = await getDingtalkStatus()
  } catch (err) {
    dingtalkStatus.value = {
      installed: false,
      version: null,
      authenticated: false,
      message: `检测 dws 失败：${err}`,
    }
  }
}

onMounted(refreshDingtalkStatus)

/** 状态行文案：未安装给安装命令，未登录给登录命令，已登录给版本 */
const dingtalkStatusText = computed(() => {
  const status = dingtalkStatus.value
  if (!status) return '检测中…'
  if (!status.installed || !status.authenticated) return status.message
  return status.version ? `dws ${status.version} 已登录` : 'dws 已登录'
})

const dingtalkStatusBroken = computed(() => {
  const status = dingtalkStatus.value
  return !!status && (!status.installed || !status.authenticated)
})

/** 消息是否带「AI 发送」角标；钉钉默认带，默认勾选 */
const dingtalkAiTag = computed({
  get: () => localProject.value?.dingtalk_ai_tag ?? true,
  set: (value: boolean) => {
    if (!localProject.value) return
    localProject.value.dingtalk_ai_tag = value
    debouncedSave()
  },
})

/** 按群名搜索，选中的群回填 ID 与群名 */
const groupQuery = ref('')
const searchingGroups = ref(false)
const groupOptions = ref<{ label: string; value: string }[]>([])

async function searchGroups() {
  const query = groupQuery.value.trim()
  if (!query) {
    message.warning('请先输入群名关键词')
    return
  }
  searchingGroups.value = true
  try {
    const groups: DingtalkGroup[] = await searchDingtalkGroups(query)
    groupOptions.value = groups.map((group) => ({ label: group.name, value: group.id }))
    if (!groups.length) message.info('没有搜到匹配的群')
  } catch (err) {
    message.error(`搜索群失败：${err}`)
  } finally {
    searchingGroups.value = false
    await refreshDingtalkStatus()
  }
}

function selectGroup(value: unknown) {
  const id = String(value ?? '')
  const picked = groupOptions.value.find((option) => option.value === id)
  if (!localProject.value || !picked) return
  localProject.value.dingtalk_chat_id = picked.value
  localProject.value.dingtalk_chat_name = picked.label
  debouncedSave()
}

/** 发一条测试消息：验证群 ID 与登录态，不用真打一次包 */
async function sendTestNotification() {
  const chatId = dingtalkChatId.value.trim()
  if (!chatId) {
    message.warning('请先填写群 ID')
    return
  }
  testingNotify.value = true
  try {
    await dingtalkTestSend(chatId)
    message.success('测试消息已发送，请到群里确认')
  } catch (err) {
    message.error(`钉钉发送失败：${err}`)
  } finally {
    testingNotify.value = false
    await refreshDingtalkStatus()
  }
}

/** 恢复默认 = 取消项目自己的规则，重新继承全局默认 */
function resetPackRules() {
  if (!localProject.value) return
  localProject.value.pack_exclude = null
  debouncedSave()
}

function saveProjectNow() {
  if (!localProject.value) return
  emit('update', localProject.value.id, {
    name: localProject.value.name,
    source_dir: localProject.value.source_dir,
    output_dir: localProject.value.output_dir,
    pack_exclude: localProject.value.pack_exclude ?? null,
    pack_skip_spaced_dirs: localProject.value.pack_skip_spaced_dirs ?? true,
    pack_skip_spaced_files: localProject.value.pack_skip_spaced_files ?? true,
    pack_as_zip: localProject.value.pack_as_zip ?? true,
    pack_reveal_output: localProject.value.pack_reveal_output ?? true,
    dingtalk_chat_id: localProject.value.dingtalk_chat_id ?? null,
    dingtalk_chat_name: localProject.value.dingtalk_chat_name ?? null,
    dingtalk_ai_tag: localProject.value.dingtalk_ai_tag ?? true,
  })
}

function debouncedSave() {
  if (!localProject.value) return
  if (saveTimer) clearTimeout(saveTimer)
  saveTimer = setTimeout(() => {
    saveTimer = null
    saveProjectNow()
  }, 500)
}

function onNameChange() { debouncedSave() }
function onSourceChange(e: Event) {
  autoResize(e.target as HTMLTextAreaElement)
  debouncedSave()
}
function onOutputChange(e: Event) {
  autoResize(e.target as HTMLTextAreaElement)
  debouncedSave()
}

async function selectSourceDir() {
  const current = localProject.value?.source_dir || ''
  const selected = await pickDirectory({ defaultPath: current || undefined })
  if (selected && localProject.value) {
    const sourceDir = selected
    localProject.value.source_dir = sourceDir
    // 源目录改变时，强制更新项目名称和输出目录
    localProject.value.name = basename(sourceDir)
    localProject.value.output_dir = joinPath(sourceDir, 'dist')
    debouncedSave()
  }
}

async function selectOutputDir() {
  const current = localProject.value?.output_dir || ''
  const selected = await pickDirectory({ defaultPath: current || undefined })
  if (selected && localProject.value) {
    localProject.value.output_dir = selected
    debouncedSave()
  }
}

function packFiles() {
  if (selectedProject.value) emit('pack', selectedProject.value!, packAsZip.value)
}

// 暴露头部操作区所需的状态与方法，供父组件在 Tabs 右侧渲染
const headerState = reactive({
  projectType,
  detecting,
  canDetect,
  canPack,
  typeLabel,
  sourceMissing,
  /** 标题栏「用其它应用打开」要用：源目录（取本地编辑值，不等防抖保存） */
  sourceDir: computed(() => localProject.value?.source_dir || ''),
})

defineExpose({
  headerState,
  refreshProjectType,
  packFiles,
})
</script>

<template>
  <div class="project-config" v-if="selectedProject">
    <div class="config-body">
      <div class="form-row">
        <label>项目名称</label>
        <input
          v-model="localProject!.name"
          class="form-input"
          placeholder="项目名称"
          @input="onNameChange"
        />
        <div v-if="vcsInfo" class="vcs-info">
          <button
            type="button"
            class="vcs-badge"
            :class="['vcs-' + vcsInfo.vcs_type, { 'vcs-badge-copy': !!vcsInfo.url }]"
            :title="vcsInfo.url ? `点击复制仓库地址：${vcsInfo.url}` : '未检测到仓库地址'"
            @click="copyVcsUrl"
          >
            {{ vcsTypeLabel }}
          </button>
          <span
            v-if="vcsInfo.url"
            class="vcs-url"
            :title="`点击复制：${vcsInfo.url}`"
            @click="copyVcsUrl"
          >{{ vcsInfo.url }}</span>
          <span v-else class="vcs-empty">未检测到仓库地址</span>
          <span v-if="copied" class="vcs-copied">已复制</span>
        </div>
      </div>

      <div class="form-row">
        <label>源目录</label>
        <div class="dir-row">
          <textarea
            ref="sourceTextarea"
            v-model="localProject!.source_dir"
            class="form-textarea"
            placeholder="选择源目录"
            rows="1"
            @input="onSourceChange"
          ></textarea>
          <button class="btn btn-pick" @click="selectSourceDir">选择</button>
        </div>
        <p v-if="sourceMissing" class="dir-missing-hint">
          ⚠ 源目录已不存在，打包与类型识别暂不可用。重新选择一个目录即可恢复，项目笔记、附件和排除规则都不会丢。
        </p>
      </div>

      <div class="form-row">
        <label>输出目录</label>
        <div class="dir-row">
          <textarea
            ref="outputTextarea"
            v-model="localProject!.output_dir"
            class="form-textarea"
            placeholder="选择输出目录"
            rows="1"
            @input="onOutputChange"
          ></textarea>
          <button class="btn btn-pick" @click="selectOutputDir">选择</button>
        </div>
      </div>

      <!-- layui 打包规则：每个项目单独配置，迁移自「设置 → layui 项目打包规则」 -->
      <div v-if="showPackRules" class="form-row pack-rules">
        <div class="form-row-head">
          <div class="pack-rules-title">
            <label>打包排除规则</label>
          </div>
          <button
            class="btn btn-secondary btn-xs"
            :disabled="packRulesInherited"
            @click="resetPackRules"
          >
            恢复默认
          </button>
        </div>
        <RulesEditor
          v-model="packRules"
          placeholder="输入 .gitignore 规则后回车，如 *.md、.*、node_modules/、!README.md"
        />
        <div class="pack-options">
          <Checkbox v-model:checked="skipSpacedDirs">文件夹含空格始终跳过</Checkbox>
          <Checkbox v-model:checked="skipSpacedFiles">文件含空格始终跳过</Checkbox>
          <Checkbox v-model:checked="packAsZip">打包 ZIP 压缩包</Checkbox>
          <Checkbox v-model:checked="revealOutput">{{ revealLabel }}</Checkbox>
        </div>
      </div>

      <!-- 钉钉通知：打包 ZIP 结束后把产物文件发到这个群；留空就不发 -->
      <div v-if="showPackRules" class="form-row dingtalk-notify">
        <div class="form-row-head">
          <div class="pack-rules-title">
            <label>钉钉通知</label>
          </div>
          <button
            class="btn btn-secondary btn-xs"
            :disabled="testingNotify"
            @click="sendTestNotification"
          >
            {{ testingNotify ? '发送中…' : '发送测试' }}
          </button>
        </div>
        <div class="dingtalk-fields">
          <div class="dingtalk-search">
            <input
              v-model="groupQuery"
              class="form-input"
              placeholder="输入群名关键词搜索"
              @keyup.enter="searchGroups"
            />
            <button
              class="btn btn-secondary btn-xs"
              :disabled="searchingGroups"
              @click="searchGroups"
            >
              {{ searchingGroups ? '搜索中…' : '搜索' }}
            </button>
          </div>
          <Select
            v-if="groupOptions.length"
            :value="dingtalkChatId || undefined"
            :options="groupOptions"
            placeholder="选择群"
            size="middle"
            class="dingtalk-select"
            @change="selectGroup"
          />
          <input
            v-model="dingtalkChatId"
            class="form-input mono"
            placeholder="群 ID（openConversationId）"
            title="也可以直接粘贴群 ID；搜索到群后会自动填这里"
          />
          <Checkbox v-model:checked="dingtalkAiTag">消息带「AI 发送」角标</Checkbox>
          <div
            class="dingtalk-status"
            :class="{ 'dingtalk-status-error': dingtalkStatusBroken }"
          >
            {{ dingtalkStatusText }}
          </div>
        </div>
      </div>

      <div v-if="projectType === 'unknown'" class="type-tip type-tip-unknown">
        未识别到 Layui 项目特征，打包功能不可用。请确认源目录选择正确。
      </div>
    </div>
  </div>

  <div v-else class="no-project">
    <p>请选择或添加一个项目</p>
  </div>
</template>

<style scoped>
.project-config {
  display: flex;
  flex-direction: column;
  height: 100%;
}
.config-body {
  flex: 1;
  overflow-y: auto;
  /* 和其它页签（笔记 / 上传）对齐：内容区不加内边距，只留底部 12px，避免比别的页多缩进 */
  padding: 0 0 12px;
}
.type-tip {
  margin-top: 12px;
  padding: 12px 12px;
  border-radius: 6px;
  font-size: 14px;
  line-height: 1.5;
}
.type-tip-unknown {
  color: var(--text-secondary);
  background: var(--bg-input);
  border: 1px solid var(--border-color);
}
.form-row {
  margin-bottom: 16px;
}
.form-row > label {
  display: block;
  margin-bottom: 8px;
  font-size: 14px;
  color: var(--text-secondary);
}
/* 带右侧按钮的行头：标题和「恢复默认」同一行，label 自身不再占下边距 */
.form-row-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
  margin-bottom: 8px;
}
.form-row-head label {
  display: block;
  margin-bottom: 0;
  font-size: 14px;
  color: var(--text-secondary);
}
.pack-rules-title {
  display: flex;
  align-items: center;
  gap: 8px;
}
.pack-options {
  display: flex;
  flex-direction: column;
  align-items: flex-start;
  gap: 8px;
  margin-top: 8px;
}
/* 钉钉通知：群 ID 和状态行上下排，和打包选项同一档间距 */
.dingtalk-fields {
  display: flex;
  flex-direction: column;
  gap: 8px;
}
.dingtalk-search {
  display: flex;
  gap: 8px;
  align-items: center;
}
.dingtalk-search .form-input {
  flex: 1;
  min-width: 0;
}
.dingtalk-select {
  width: 100%;
}
.dingtalk-status {
  font-size: 14px;
  line-height: 1.5;
  color: var(--text-secondary);
}
.dingtalk-status-error {
  color: var(--danger-text);
}
.form-input {
  width: 100%;
  padding: 8px 12px;
  border: 1px solid var(--border-color);
  border-radius: 6px;
  font-size: 14px;
  background: var(--bg-input);
  color: var(--text-primary);
  outline: none;
}
.form-input:focus {
  border-color: var(--primary);
}
.dir-row {
  display: flex;
  gap: 8px;
  align-items: flex-start;
}
.dir-row .form-textarea {
  flex: 1;
  resize: none;
  overflow: hidden;
  line-height: 1.4;
  padding: 8px 12px;
  border: 1px solid var(--border-color);
  border-radius: 6px;
  font-size: 14px;
  background: var(--bg-input);
  color: var(--text-primary);
  outline: none;
  font-family: inherit;
  min-height: 36px;
  box-sizing: border-box;
}
.dir-row .form-textarea:focus {
  border-color: var(--primary);
}
/* 源目录失效提示：记录还在，重新选目录即可恢复 */
.dir-missing-hint {
  margin: 8px 0 0;
  font-size: 12px;
  line-height: 1.5;
  color: var(--danger);
}
.vcs-info {
  display: flex;
  align-items: center;
  gap: 8px;
  min-width: 0;
  margin-top: 8px;
  font-size: 12px;
}
.vcs-badge {
  flex: none;
  padding: 4px 8px;
  border: 1px solid var(--border-color);
  border-radius: 4px;
  background: transparent;
  color: var(--text-secondary);
  font: inherit;
  line-height: 1.2;
}
.vcs-badge-copy {
  cursor: pointer;
  transition: border-color 0.12s, box-shadow 0.12s, filter 0.12s;
}
.vcs-badge-copy:hover {
  filter: brightness(0.96);
  box-shadow: 0 0 0 2px rgba(59, 130, 246, 0.12);
}
.vcs-badge-copy:focus-visible {
  outline: 1px solid var(--primary);
  outline-offset: 1px;
}
.vcs-copied {
  flex: none;
  color: var(--success);
}
.vcs-badge.vcs-git,
.vcs-badge.vcs-svn {
  color: var(--text-secondary);
  border-color: var(--border-color);
  background: var(--bg-readonly);
}
.vcs-url {
  flex: 1;
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  color: var(--text-secondary);
  font-family: var(--font-mono);
  user-select: text;
  cursor: pointer;
  transition: color 0.12s;
}
.vcs-url:hover {
  color: var(--primary);
  text-decoration: underline;
  text-underline-offset: 2px;
}
.vcs-empty {
  color: var(--text-muted);
}
.no-project {
  display: flex;
  align-items: center;
  justify-content: center;
  height: 100%;
  color: var(--text-muted);
}
</style>
