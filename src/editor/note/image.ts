import { Image } from '@tiptap/extension-image'

/**
 * 笔记图片:在官方 Image(块级)基础上加对齐属性。
 *
 * 对齐存成 data-align(left 是缺省值不落属性,老笔记零迁移),
 * CSS 按 img[data-align] 控制布局,随 HTML 一起落盘。
 * 缩放(width/height)由官方扩展的 resize 能力写入,这里不管。
 */
export const NoteImage = Image.extend({
  addAttributes() {
    return {
      ...this.parent?.(),
      dataAlign: {
        default: 'left',
        parseHTML: (element) => element.getAttribute('data-align') ?? 'left',
        renderHTML: (attributes) => {
          const value = attributes.dataAlign
          return value === 'center' || value === 'right' ? { 'data-align': value } : {}
        },
      },
    }
  },
})
