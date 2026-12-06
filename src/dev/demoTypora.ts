import { createApp, h } from 'vue'
import NoteEditor from '@/components/NoteEditor.vue'
import '@/assets/styles/main.css'

const content = `
<h1>Typora 风格沉浸写作</h1>
<p>单栏所见即所得：没有工具栏、没有块手柄干扰，<em>选中文字</em>才会浮出格式栏，其余时间就是纯粹的写作面。</p>
<h2>设计要点</h2>
<ul>
<li>无边框画布，正文与页面同底色</li>
<li>代码块带语言标签与语法高亮，悬停右上角露出入口</li>
<li>表格保持飞书式行列交互，但整体样式更收敛</li>
</ul>
<pre><code class="language-typescript">interface Note {
  id: string
  title: string
  body: string  // HTML 落盘
}

const save = (n: Note) => localStorage.setItem(n.id, n.body)</code></pre>
<blockquote><p>引用块：写作时不想被打断，交互都藏在悬停与快捷键里。</p></blockquote>
<p>试试在标题后回车，或选中一段文字。</p>
`

const app = createApp({
  setup() {
    return () =>
      h(NoteEditor, {
        note: content,
        defaultUploadDir: null,
        uploadImages: async (files: File[]) => files.map((f) => URL.createObjectURL(f)),
        onUpdate: () => {},
        onChange: () => {},
        onLog: () => {},
        onActiveHeading: () => {},
      })
  },
})

app.mount('#app')
