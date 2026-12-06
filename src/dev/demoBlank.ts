import { createApp, h, ref } from 'vue'
import NoteEditor from '@/components/NoteEditor.vue'
import '@/assets/styles/main.css'

// 纯白版：打开就是一张白纸，无标题、无容器、无状态条。
// 交互全部藏在悬停里 —— 选中文字出格式栏，空行输入 / 出命令面板。
const content = ''

const app = createApp({
  setup() {
    return () =>
      h('div', { class: 'blank-shell' }, [
        h(NoteEditor, {
          note: content,
          defaultUploadDir: null,
          uploadImages: async (files: File[]) => files.map((f) => URL.createObjectURL(f)),
          showStatus: false,
          onUpdate: () => {},
          onChange: () => {},
          onLog: () => {},
          onActiveHeading: () => {},
        }),
      ])
  },
})

app.mount('#app')
