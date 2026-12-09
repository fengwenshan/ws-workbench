import { createApp, h } from 'vue'
import NoteEditor from '@/components/NoteEditor.vue'
import '@/assets/styles/main.css'

const content = `
<h1>标题一</h1>
<p>正文段落</p>
<pre><code class="language-javascript">const greeting = "hello world";\nfunction foo() {\n  return greeting.length; // 注释\n}</code></pre>
<table><tbody><tr><th><p>表头1</p></th><th><p>表头2</p></th><th><p>表头3</p></th></tr><tr><td><p>a1</p></td><td><p>b1</p></td><td><p>c1</p></td></tr><tr><td><p>a2</p></td><td><p>b2</p></td><td><p>c2</p></td></tr></tbody></table>
<p>下方正文</p>
`

const app = createApp({
  setup() {
    return () =>
      h(NoteEditor, {
        note: content,
        defaultUploadDir: null,
        onUpdate: () => {},
        onChange: () => {},
        onLog: () => {},
        onActiveHeading: () => {},
      })
  },
})

app.mount('#app')
