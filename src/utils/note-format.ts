/**
 * 笔记正文的格式判定与 HTML 侧通用解析。
 *
 * 笔记正文现在有两种落盘形态：
 * - 老笔记：Markdown（Vditor 时代写入，`# 标题` / `| 表格 |` / `![]()`）
 * - 新笔记：编辑器（Tiptap）序列化出的 HTML（`<h1>` / `<table>` / `<img>`）
 *
 * 侧栏的大纲、附件、字数都不关心格式，只需要「是不是 HTML」这一个判断，
 * 以及一个能安全解析 HTML 的入口。这里只放纯函数，不引编辑器依赖。
 */

/** Tiptap 文档的第一个节点只会是这些块级标签之一 */
const HTML_START = /^<(p|h[1-6]|ul|ol|table|blockquote|pre|div|hr|img|figure)\b/i

/** Markdown 的块级语法（用来排除「以 <img> 开头的 Markdown」这种误判） */
const MARKDOWN_BLOCK = /^\s*(#{1,6}\s|```|~~~|[-*+]\s|\d+\.\s|\|)/m

const CLOSING_BLOCK = /<\/(p|h[1-6]|ul|ol|table|blockquote|pre|div|figure)\s*>/i

/** 正文是否为编辑器产出的 HTML */
export function isNoteHtml(content: string | null | undefined): boolean {
  const text = (content ?? '').trim()
  if (!text.startsWith('<') || !HTML_START.test(text)) return false
  if (CLOSING_BLOCK.test(text)) return true
  // 只有单个自闭合块（纯图片 / 纯分割线）时，再确认整段没有 Markdown 块级语法
  return !MARKDOWN_BLOCK.test(text)
}

/** HTML 解析入口；非浏览器环境（单测 / SSR）返回 null，由调用方回退 */
export function parseNoteHtml(content: string): HTMLElement | null {
  if (typeof DOMParser === 'undefined') return null
  try {
    const doc = new DOMParser().parseFromString(`<body>${content}</body>`, 'text/html')
    return doc.body
  } catch {
    return null
  }
}

/** HTML 正文的纯文本（用于字数统计；实体由浏览器解码） */
export function noteHtmlToText(content: string): string {
  const body = parseNoteHtml(content)
  if (body) return body.textContent ?? ''
  // 拿不到 DOM 时退化成去标签，至少不把标签算进字数
  return content.replace(/<[^>]+>/g, ' ')
}

/** 开头的空段落（`<p></p>` / `<p><br></p>` / `<p>&nbsp;</p>`，可能连着好几个） */
const LEADING_EMPTY_HTML = /^(?:<p\b[^>]*>(?:\s|&nbsp;|<br\s*\/?>)*<\/p>\s*)+/i

/**
 * 去掉正文最前面的空行 / 空段落。
 *
 * Markdown 的正文如果以空行开头（老笔记被编辑器改写、或从别处粘贴），
 * Tiptap 会老老实实解析出一个空段落，打开就是文档最上面多一行空白，
 * 光标还得再多点一下才到正文。这里在载入前削掉：
 * - HTML：连续的开头空 `<p>`
 * - Markdown：只削掉开头的空行（保留首行自身的缩进，不碰代码块）
 */
export function stripLeadingEmptyBlocks(content: string | null | undefined): string {
  const text = content ?? ''
  if (!text) return text
  if (isNoteHtml(text)) return text.replace(LEADING_EMPTY_HTML, '')
  return text.replace(/^(?:[ \t]*\r?\n)+/, '')
}

