import { Extension, type CommandProps } from '@tiptap/core'

/**
 * 段落 / 标题的缩进。
 *
 * Tiptap 没有内置的块级缩进，飞书的「缩进和对齐」里缩进是独立能力，
 * 这里用全局属性 `indent`（0–8）落在 `data-indent` + `margin-left` 上，
 * HTML 落盘后仍能还原，不影响列表自身的缩进（列表项里的段落跳过）。
 */
export interface IndentOptions {
  types: string[]
  /** 每一级的左缩进像素 */
  step: number
  max: number
}

declare module '@tiptap/core' {
  interface Commands<ReturnType> {
    indent: {
      indent: () => ReturnType
      outdent: () => ReturnType
    }
  }
}

export const Indent = Extension.create<IndentOptions>({
  name: 'indent',

  addOptions() {
    return { types: ['paragraph', 'heading'], step: 24, max: 8 }
  },

  addGlobalAttributes() {
    return [
      {
        types: this.options.types,
        attributes: {
          indent: {
            default: 0,
            parseHTML: (element) => {
              const value = Number((element as HTMLElement).dataset.indent ?? 0)
              return Number.isFinite(value) ? Math.min(this.options.max, Math.max(0, value)) : 0
            },
            renderHTML: (attributes) => {
              const indent = Number(attributes.indent ?? 0)
              if (!indent) return {}
              return {
                'data-indent': String(indent),
                style: `margin-left:${indent * this.options.step}px`,
              }
            },
          },
        },
      },
    ]
  },

  addCommands() {
    const shift = (delta: number) => () => ({ state, tr, dispatch }: CommandProps) => {
      const { from, to } = state.selection
      let changed = false
      state.doc.nodesBetween(from, to, (node, pos) => {
        if (!this.options.types.includes(node.type.name)) return
        // 列表项内的段落交给 sinkListItem，避免两套缩进叠加
        if (state.doc.resolve(pos).depth > 1) return
        const current = Number(node.attrs.indent ?? 0)
        const next = Math.max(0, Math.min(this.options.max, current + delta))
        if (next === current) return
        tr.setNodeMarkup(pos, undefined, { ...node.attrs, indent: next })
        changed = true
      })
      if (!changed) return false
      if (dispatch) dispatch(tr)
      return true
    }

    return { indent: shift(1), outdent: shift(-1) }
  },
})
