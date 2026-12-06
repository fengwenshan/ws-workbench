<script setup lang="ts">
import { computed, nextTick, ref, watch } from 'vue'
import { DoubleLeftOutlined } from '@ant-design/icons-vue'
import { parseNoteHeadings } from '@/utils/note-text'

/**
 * 左侧大纲列（飞书式）。
 *
 * 由 NoteWorkspace 放在布局里作为常驻一列：展开时占 232px 把正文推右。
 * 头部只留一个收起按钮，位置与收起态的 ☰ 完全重合 —— 展开/收起是同一个动作，
 * 按钮也留在同一个点上。
 *
 * 条目是「一条文字」而不是按钮块：没有底色、没有左右内边距，文字直接顶到
 * 页签那条竖线上；当前读到的标题、以及鼠标悬停的标题都是品牌蓝。
 * 滚动条平时隐藏，鼠标进到列表里才出现。
 *
 * 纯展示组件：只解析 props.markdown，跳转与收起都通过 emit 交给父级。
 */
const props = defineProps<{
  markdown: string
  /** 正文当前读到的标题下标（0 起，-1 表示没有标题） */
  activeIndex?: number
}>()

const emit = defineEmits<{
  /** 点击条目：跳转到第 index 个标题（0 起） */
  scrollToHeading: [index: number]
  close: []
}>()

const headings = computed(() => parseNoteHeadings(props.markdown ?? ''))
const listRef = ref<HTMLElement | null>(null)
/** 鼠标是否在列表里：滚动条只在这是 true 时才着色（平时透明占位） */
const listHover = ref(false)

/** 缩进：一级顶到最左，每深一级缩 10px，只靠缩进体现层级，不再画块 */
function indent(level: number): string {
  return `${Math.max(0, Math.min(level, 4) - 1) * 10}px`
}

/**
 * 高亮项跟着正文走时，把它滚进列表可视区。
 * 手算 scrollTop 而不是 scrollIntoView：后者会连带把外层容器一起滚。
 */
watch(
  () => props.activeIndex,
  (index) => {
    if (index === undefined || index < 0) return
    void nextTick(() => {
      const list = listRef.value
      const item = list?.querySelectorAll<HTMLElement>('.outline-item')[index]
      if (!list || !item) return
      const top = item.offsetTop
      const bottom = top + item.offsetHeight
      const viewTop = list.scrollTop
      const viewBottom = viewTop + list.clientHeight
      if (top < viewTop) list.scrollTop = Math.max(0, top - 4)
      else if (bottom > viewBottom) list.scrollTop = bottom - list.clientHeight + 4
    })
  },
)
</script>

<template>
  <div class="note-outline">
    <div class="note-outline__head">
      <button
        type="button"
        class="note-outline__collapse"
        aria-label="收起大纲"
        @click="emit('close')"
      >
        <DoubleLeftOutlined :style="{ fontSize: '18px' }" />
      </button>
    </div>

    <div v-if="headings.length === 0" class="outline-empty">
      <p class="outline-empty-title">笔记里还没有标题</p>
      <p class="outline-empty-hint">用标题块给笔记分节，就能在这里快速跳转</p>
    </div>
    <div
      v-else
      ref="listRef"
      class="outline-list"
      :class="{ 'is-hover': listHover }"
      @mouseenter="listHover = true"
      @mouseleave="listHover = false"
    >
      <button
        v-for="(heading, index) in headings"
        :key="`${heading.index}-${heading.line}`"
        type="button"
        class="outline-item"
        :class="[
          `outline-level-${Math.min(heading.level, 3)}`,
          { 'is-active': index === activeIndex },
        ]"
        :style="{ paddingLeft: indent(heading.level) }"
        @click="emit('scrollToHeading', heading.index)"
      >
        <span class="outline-text">{{ heading.text }}</span>
      </button>
    </div>
  </div>
</template>

<style scoped>
.note-outline {
  display: flex;
  flex-direction: column;
  flex: 1;
  min-height: 0;
  max-height: 100%;
  overflow: hidden;
  /* 左侧不留内边距：列头按钮和条目文字都要落在页签「笔记」那条竖线上 */
  padding: 6px 6px 8px 0;
}
.note-outline__head {
  display: flex;
  align-items: center;
  flex-shrink: 0;
  /* 高度与按钮同高；按钮左移 1px，图标左沿与页签「笔记」同一条线 */
  height: 28px;
  padding: 0;
}
/* 收起按钮：与收起态的 ☰ 完全重合（同尺寸、同 left、同靠左排），只换图标。
   不要背景色：平时透明，hover 只把图标变蓝（和设置页导航同一套交互）。 */
.note-outline__collapse {
  display: inline-flex;
  align-items: center;
  justify-content: flex-start;
  width: 28px;
  height: 28px;
  margin-left: -1px;
  padding: 0;
  font-size: 16px;
  color: var(--text-muted);
  background: transparent;
  border: none;
  border-radius: var(--radius-md);
  cursor: pointer;
  transition: color 0.15s;
}
.note-outline__collapse:hover {
  color: var(--primary);
  background: transparent;
}
.note-outline__collapse:focus-visible {
  outline: none;
  color: var(--primary);
  background: transparent;
  box-shadow: 0 0 0 2px var(--primary-soft);
}

/* ===== 列表：一条条文字，没有块状背景 ===== */
.outline-list {
  flex: 1;
  min-height: 0;
  overflow-y: auto;
  display: flex;
  flex-direction: column;
  padding: 2px 0 4px;
  /* 滚动条常驻占位（6px），但平时 thumb 是透明的：鼠标不在标题区域时看不到，
     进到列表里才浮出颜色。只用 ::-webkit-scrollbar，不混 scrollbar-width ——
     Chromium 里两者同时写时标准属性会盖掉伪元素，thumb 就变回系统色一直显示了。 */
  scrollbar-gutter: stable;
}
.outline-list::-webkit-scrollbar {
  width: 6px;
  height: 0;
}
.outline-list::-webkit-scrollbar-track {
  background: transparent;
}
.outline-list::-webkit-scrollbar-thumb {
  background: transparent;
  border-radius: 3px;
}
.outline-list.is-hover::-webkit-scrollbar-thumb {
  background: var(--border-strong);
}
.outline-item {
  display: flex;
  align-items: center;
  width: 100%;
  min-width: 0;
  /* 上下留行距即可，左右不留内边距 —— 文字顶到前面去 */
  padding: 3px 0;
  border: none;
  border-radius: 0;
  background: transparent;
  font-family: inherit;
  text-align: left;
  cursor: pointer;
}
.outline-text {
  flex: 1;
  min-width: 0;
  overflow: hidden;
  white-space: nowrap;
  text-overflow: ellipsis;
  font-size: 13px;
  line-height: 1.55;
  color: var(--text-secondary);
}
/* 当前读到的标题 + 鼠标悬停：都是品牌蓝，不加底色 */
.outline-item.is-active .outline-text {
  color: var(--primary);
  font-weight: 600;
}
.outline-item:hover .outline-text {
  color: var(--primary);
}
.outline-level-1 .outline-text {
  font-weight: 600;
  color: var(--text-primary);
}
.outline-level-1.is-active .outline-text,
.outline-level-1:hover .outline-text {
  color: var(--primary);
}
.outline-level-2 .outline-text,
.outline-level-3 .outline-text {
  font-weight: 500;
}

/* ===== 空状态 ===== */
.outline-empty {
  flex: 1;
  min-height: 0;
  display: flex;
  flex-direction: column;
  align-items: center;
  justify-content: center;
  gap: 4px;
  padding: 18px 16px 24px;
  text-align: center;
}
.outline-empty-title {
  font-size: 13px;
  font-weight: 600;
  color: var(--text-secondary);
}
.outline-empty-hint {
  font-size: 12px;
  line-height: 1.6;
  color: var(--text-muted);
}
</style>
