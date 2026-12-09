<script setup lang="ts">
import { computed } from 'vue'

const props = defineProps<{
  version: string
  notes: string
  date?: string
}>()

defineEmits<{ close: [] }>()

const dateLabel = computed(() => {
  const raw = props.date?.trim() ?? ''
  const match = /^(\d{4})-(\d{2})-(\d{2})/.exec(raw)
  return match ? `${match[1]}-${match[2]}-${match[3]}` : ''
})

const notesText = computed(() => props.notes.trim() || '本次更新已完成。')
</script>

<template>
  <section class="whats-new" aria-labelledby="whats-new-title">
    <header class="whats-new-head">
      <span class="whats-new-kicker">更新完成</span>
      <h1 id="whats-new-title" class="whats-new-title">本次更新</h1>
      <p class="whats-new-version">
        <span class="mono">v{{ version }}</span>
        <span v-if="dateLabel" class="whats-new-date">{{ dateLabel }}</span>
      </p>
    </header>

    <div class="whats-new-notes">{{ notesText }}</div>

    <footer class="whats-new-actions">
      <button class="btn btn-primary" type="button" @click="$emit('close')">
        开始使用
      </button>
    </footer>
  </section>
</template>

<style scoped>
.whats-new {
  flex: 1;
  min-height: 0;
  overflow: auto;
  padding: 56px 64px 48px;
}

.whats-new-head,
.whats-new-notes {
  max-width: 720px;
}

.whats-new-kicker {
  font-size: 12px;
  font-weight: 500;
  color: var(--text-muted);
}

.whats-new-title {
  margin-top: 8px;
  font-size: 28px;
  font-weight: 600;
  line-height: 1.3;
  color: var(--text-primary);
}

.whats-new-version {
  display: flex;
  align-items: center;
  gap: 8px;
  margin-top: 8px;
  font-size: 14px;
  color: var(--text-secondary);
}

.whats-new-date {
  color: var(--text-muted);
}

.whats-new-date::before {
  content: "·";
  margin-right: 8px;
}

.whats-new-notes {
  margin-top: 32px;
  white-space: pre-wrap;
  overflow-wrap: anywhere;
  font-size: 14px;
  line-height: 1.8;
  color: var(--text-secondary);
}

.whats-new-actions {
  margin-top: 40px;
}
</style>
