<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, ref, watch } from 'vue'
import { runSlashItem } from '@/editor/note/slash-extension'
import { closeSlashMenu, slashMenu } from '@/editor/note/slash-state'

/**
 * `/` 命令菜单浮层。
 *
 * 位置来自 ProseMirror 的 caretRect（视口坐标），这里只负责：
 * 渲染分组列表、跟随键盘高亮、鼠标点选、贴边时收进视口。
 * 状态由 slash-state 提供，插件与组件共享同一份 reactive 对象。
 */

const MENU_WIDTH = 264
const MENU_MAX_HEIGHT = 340
/** 菜单实际渲染高度:翻转定位用它,选项少时(如 /ta 只剩一项)按 340 翻会把
    菜单推到视口顶部,远离光标;实测高度让菜单底边贴住视口底缘 */
const menuHeight = ref(MENU_MAX_HEIGHT)

const style = computed(() => {
  const viewportWidth = window.innerWidth
  const viewportHeight = window.innerHeight
  const x = Math.max(8, Math.min(slashMenu.x, viewportWidth - MENU_WIDTH - 12))
  // 光标下方放不下时翻到上方,避免菜单被窗口底边裁掉。
  // 翻转后菜单【底边贴光标行顶部】(不是按 maxHeight 上推,也不贴视口底):
  // 贴视口底会把 /ta 所在的当前输入行遮住;贴光标行顶,菜单随选项增减
  // 向上生长,始终可见当前行。上方空间不足时钳到视口顶 8px
  const below = slashMenu.y
  const flip = below + menuHeight.value > viewportHeight - 8
  const y = flip ? Math.max(8, slashMenu.caretTop - 6 - menuHeight.value) : below
  return {
    left: `${x}px`,
    top: `${y}px`,
    width: `${MENU_WIDTH}px`,
    maxHeight: `${MENU_MAX_HEIGHT}px`,
  }
})

// 菜单高度随内容变化(过滤后选项变少)同步测量
watch(
  () => slashMenu.items.length,
  () => {
    nextTick(() => {
      if (menuRef.value) menuHeight.value = menuRef.value.offsetHeight || MENU_MAX_HEIGHT
    })
  },
)

function showGroup(index: number): boolean {
  if (index === 0) return true
  return slashMenu.items[index].group !== slashMenu.items[index - 1].group
}

function onPick(index: number) {
  runSlashItem(index)
}

const menuRef = ref<HTMLElement | null>(null)

/**
 * 键盘接管标志：一旦用户按 ↑↓，就进入「键盘模式」，忽略 mouseenter 对 active 的改写。
 * 否则鼠标停在某一项上时，用键盘往下翻、菜单内部滚动后，原来鼠标下的那一项会移位，
 * 触发新的 mouseenter 把 active 又拽回鼠标所在项 —— 表现为「键盘移动后又被鼠标抢回去」。
 * 鼠标真正移动（mousemove，哪怕 1px）才恢复 hover 跟随。
 */
const keyboardMode = ref(false)

function onKeydown(event: KeyboardEvent) {
  if (event.key === 'ArrowUp' || event.key === 'ArrowDown') keyboardMode.value = true
}

function onMousemove() {
  keyboardMode.value = false
}

function onItemEnter(index: number) {
  if (keyboardMode.value) return
  slashMenu.active = index
}

/**
 * 键盘 ↑↓ 改的是 active，列表不会自己跟着滚，选中项很容易跑出可视区
 * （菜单最高 340，命令项却有十几个）。这里把当前项夹进可视范围：
 * 只动菜单自己的 scrollTop，不用 scrollIntoView —— 后者会连带滚外层正文。
 */
watch(
  () => slashMenu.active,
  (index) => {
    if (!slashMenu.open) return
    void nextTick(() => {
      const menu = menuRef.value
      if (!menu) return
      const item = menu.querySelectorAll<HTMLElement>('.slash-item')[index]
      if (!item) return
      const top = item.offsetTop
      const bottom = top + item.offsetHeight
      const viewTop = menu.scrollTop
      const viewBottom = viewTop + menu.clientHeight
      if (top < viewTop) menu.scrollTop = Math.max(0, top - 6)
      else if (bottom > viewBottom) menu.scrollTop = bottom - menu.clientHeight + 6
    })
  },
)

/**
 * 滚轮兜底：菜单内容装得下时它没得滚，滚轮会顺着滚动链漏到背后的正文，
 * 正文一滚又触发 scroll 监听把菜单关掉。这种情况直接吃掉滚轮。
 */
function onWheel(event: WheelEvent) {
  const menu = menuRef.value
  if (!menu) return
  const scrollable = menu.scrollHeight > menu.clientHeight + 1
  if (!scrollable) event.preventDefault()
}

/** 只有正文自己滚动时才收起；菜单内部滚动、页面别处滚动都不算 */
function onScroll(event: Event) {
  if (!slashMenu.open) return
  const target = event.target
  if (!(target instanceof Element)) return
  if (target.closest('.slash-menu')) return
  if (!target.closest('.note-editor__scroll')) return
  closeSlashMenu()
}

/** 视口变化后 caret 坐标失效，直接收起 */
function onResize() {
  if (slashMenu.open) closeSlashMenu()
}

onMounted(() => {
  window.addEventListener('scroll', onScroll, true)
  window.addEventListener('resize', onResize)
  window.addEventListener('keydown', onKeydown, true)
  window.addEventListener('mousemove', onMousemove, true)
})

onBeforeUnmount(() => {
  window.removeEventListener('scroll', onScroll, true)
  window.removeEventListener('resize', onResize)
  window.removeEventListener('keydown', onKeydown, true)
  window.removeEventListener('mousemove', onMousemove, true)
})
</script>

<template>
  <Teleport to="body">
    <div
      v-if="slashMenu.open"
      ref="menuRef"
      class="slash-menu"
      :style="style"
      role="listbox"
      @mousedown.prevent
      @wheel.stop="onWheel"
    >
      <p v-if="slashMenu.items.length === 0" class="slash-empty">
        没有匹配「{{ slashMenu.query }}」的命令
      </p>
      <template v-else>
        <template v-for="(item, index) in slashMenu.items" :key="item.id">
          <p v-if="showGroup(index)" class="slash-group">{{ item.group }}</p>
          <button
            type="button"
            class="slash-item"
            :class="{ 'is-active': index === slashMenu.active }"
            role="option"
            :aria-selected="index === slashMenu.active"
            @mouseenter="onItemEnter(index)"
            @click="onPick(index)"
          >
            <span class="slash-icon" :class="`tone-${item.tone}`" v-html="item.icon" />
            <span class="slash-title">{{ item.title }}</span>
          </button>
        </template>
      </template>
    </div>
  </Teleport>
</template>

<style scoped>
.slash-menu {
  position: fixed;
  z-index: 1200;
  overflow-y: auto;
  /* 滚到尽头不要接着把背后的正文滚走（正文一滚菜单就关了） */
  overscroll-behavior: contain;
  scrollbar-width: thin;
  scrollbar-color: var(--border-strong) transparent;
  padding: 6px;
  background: var(--bg-primary);
  border: 1px solid var(--border-color);
  border-radius: 8px;
  box-shadow: 0 12px 32px rgba(15, 23, 42, 0.14);
}
.slash-group {
  margin: 6px 8px 2px;
  font-size: 12px;
  line-height: 18px;
  color: var(--text-muted);
}
.slash-item {
  display: flex;
  align-items: center;
  gap: 10px;
  width: 100%;
  height: 34px;
  padding: 0 8px;
  font-size: 13px;
  color: var(--text-primary);
  text-align: left;
  background: transparent;
  border: none;
  border-radius: 6px;
  cursor: pointer;
}
.slash-item.is-active {
  background: var(--bg-hover);
}
.slash-title {
  flex: 1;
  min-width: 0;
  overflow: hidden;
  white-space: nowrap;
  text-overflow: ellipsis;
}
.slash-icon {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  width: 22px;
  height: 22px;
  border-radius: 5px;
  background: var(--bg-secondary);
}
.slash-icon :deep(svg) {
  width: 15px;
  height: 15px;
}
.slash-icon.tone-blue {
  color: #2563eb;
  background: #eff6ff;
}
.slash-icon.tone-green {
  color: #0d9488;
  background: #ecfdf5;
}
.slash-icon.tone-orange {
  color: #ea580c;
  background: #fff7ed;
}
.slash-icon.tone-purple {
  color: #7c3aed;
  background: #f5f3ff;
}
.slash-icon.tone-gray {
  color: var(--text-secondary);
  background: var(--bg-secondary);
}
.slash-empty {
  margin: 0;
  padding: 12px 10px;
  font-size: 12px;
  color: var(--text-muted);
}
</style>
