import { createApp, h } from 'vue'
import NoteEditor from '@/components/NoteEditor.vue'
import '@/assets/styles/main.css'

const content = `
<h1>项目周会纪要</h1>
<p>这是一个<strong>飞书风格</strong>的块编辑器 demo，交互对齐飞书文档：悬停块出<strong>块手柄</strong>、空行输入 <code>/</code> 唤起命令面板、选中文本浮出<mark>格式栏</mark>。</p>
<p>下面是一张表格，悬停单元格试试：</p>
<table><tbody>
<tr><th><p>事项</p></th><th><p>负责人</p></th><th><p>状态</p></th></tr>
<tr><td><p>表格交互对齐飞书</p></td><td><p>前端</p></td><td><p>已完成</p></td></tr>
<tr><td><p>整体拖拽排序</p></td><td><p>前端</p></td><td><p>进行中</p></td></tr>
<tr><td><p>老数据兼容验证</p></td><td><p>测试</p></td><td><p>待开始</p></td></tr>
</tbody></table>
<blockquote><p>试试这些交互：</p></blockquote>
<ul><li><p>悬停表格单元格 —— 顶条 / 左条 / 列边界小点</p></li><li><p>悬停横线亮行、悬停竖线亮列，点 <strong>+</strong> 在对应位置插入行列</p></li><li><p>拖动列边界调列宽（最左边界不可拖，与飞书一致）</p></li><li><p>单元格内 <kbd>Ctrl+A</kbd> 只选本格内容</p></li><li><p>左上角手柄菜单：标题行列 / 均分列宽</p></li></ul>
`

const app = createApp({
  setup() {
    return () =>
      h(NoteEditor, {
        note: content,
        defaultUploadDir: null,
        // 浏览器 demo：图片转本地 objectURL，不走 Tauri 加密上传
        uploadImages: async (files: File[]) => files.map((f) => URL.createObjectURL(f)),
        onUpdate: () => {},
        onChange: () => {},
        onLog: () => {},
        onActiveHeading: () => {},
      })
  },
})

app.mount('#app')
