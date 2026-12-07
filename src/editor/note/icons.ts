/**
 * 编辑器菜单用的内联图标。
 *
 * 统一 16×16 viewBox、`stroke="currentColor"`，颜色由外层文字色决定：
 * 网格按钮靠这个跟随 hover 状态，列表项靠 tone 类名着色。
 */
export const ICONS = {
  text: '<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round"><path d="M3 4V3.2h10V4M8 3.4v9.4M5.9 12.9h4.2"/></svg>',
  h1: '<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4"><path d="M2.5 3v10M8.5 3v10M2.5 8h6M11 6.5l1.6-1.2v7.2"/></svg>',
  h2: '<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4"><path d="M2.5 3v10M8 3v10M2.5 8h5.5M10.6 6.2c.3-.7 1-1.1 1.9-1.1 1.1 0 1.9.7 1.9 1.8 0 1.5-1.6 2.1-3.7 4.1h3.8"/></svg>',
  h3: '<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4"><path d="M2.5 3v10M8 3v10M2.5 8h5.5M10.8 5.4h4M12.8 5.4c1.1 1 1.6 1.8 1.6 2.7 0 1.1-.8 1.9-2 1.9-.8 0-1.5-.3-1.9-.9"/></svg>',
  h4: '<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4"><path d="M2.5 3v10M7.5 3v10M2.5 8h5M13.8 5v5.6M13.8 5l-3 5.6h4.4"/></svg>',
  bullet:
    '<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4"><circle cx="3.2" cy="4.4" r="1" fill="currentColor" stroke="none"/><circle cx="3.2" cy="8" r="1" fill="currentColor" stroke="none"/><circle cx="3.2" cy="11.6" r="1" fill="currentColor" stroke="none"/><path d="M6 4.4h7.5M6 8h7.5M6 11.6h7.5"/></svg>',
  ordered:
    '<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.3"><path d="M2.6 3.4 3.8 2.7v3.6M2.4 9.2c0-.7.5-1.2 1.2-1.2s1.2.5 1.2 1.1c0 1.1-2.4 1.5-2.4 3h2.5M6.4 4.4h7M6.4 8h7M6.4 11.6h7"/></svg>',
  task: '<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4"><rect x="2" y="3" width="4" height="4" rx="1"/><path d="m2.8 5 1 1 1.4-1.8M8.4 5h5.2M8.4 11h5.2M4 12.6h0"/><rect x="2" y="9" width="4" height="4" rx="1"/></svg>',
  code: '<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round"><path d="m5.6 4.6-3 3.4 3 3.4M10.4 4.6l3 3.4-3 3.4"/></svg>',
  quote:
    '<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4"><path d="M3 3.6v8.8"/><path d="M6 5.2h7M6 10.8h5"/></svg>',
  divider:
    '<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4"><path d="M2.5 8h11"/><path d="M5 4.4h6M5 11.6h6" stroke-dasharray="1.2 1.8" stroke-linecap="round"/></svg>',
  table:
    '<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.3"><rect x="2.2" y="2.8" width="11.6" height="10.4" rx="1"/><path d="M2.2 6.4h11.6M2.2 10h11.6M6.2 6.4v6.8M10.2 6.4v6.8"/></svg>',
  image:
    '<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.3"><rect x="2.2" y="3" width="11.6" height="10" rx="1.2"/><circle cx="5.8" cy="6.4" r="1.1"/><path d="m3.4 12 3.3-3.4 2.2 2.1 1.9-1.7 2 2.2"/></svg>',
  plus: '<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round"><path d="M8 3.4v9.2M3.4 8h9.2"/></svg>',
  grip: '<svg viewBox="0 0 10 16" width="10" height="16" aria-hidden="true"><circle cx="3" cy="3" r="1.1" fill="currentColor" /><circle cx="7" cy="3" r="1.1" fill="currentColor" /><circle cx="3" cy="8" r="1.1" fill="currentColor" /><circle cx="7" cy="8" r="1.1" fill="currentColor" /><circle cx="3" cy="13" r="1.1" fill="currentColor" /><circle cx="7" cy="13" r="1.1" fill="currentColor" /></svg>',
  indent:
    '<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round"><path d="M2.4 3.4h11.2M2.4 12.6h11.2M7 8h6.6M2.4 6.2 5 8l-2.6 1.8"/></svg>',
  outdent:
    '<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round"><path d="M2.4 3.4h11.2M2.4 12.6h11.2M7 8h6.6M5 6.2 2.4 8 5 9.8"/></svg>',
  palette:
    '<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.3"><path d="M8 2.4a5.6 5.6 0 0 0 0 11.2c.9 0 1.4-.5 1.4-1.3 0-.4-.2-.7-.4-1-.2-.3-.4-.6-.4-1 0-.7.6-1.2 1.3-1.2h1.2c1.5 0 2.5-1 2.5-2.4C13.6 4.3 11.1 2.4 8 2.4Z"/><circle cx="5.6" cy="6.2" r=".75" fill="currentColor" stroke="none"/><circle cx="8.4" cy="4.9" r=".75" fill="currentColor" stroke="none"/><circle cx="11" cy="6.6" r=".75" fill="currentColor" stroke="none"/></svg>',
  cut: '<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4"><circle cx="4.2" cy="11.4" r="1.7"/><circle cx="11.8" cy="11.4" r="1.7"/><path d="M5.4 10.1 11.6 3M10.6 10.1 4.4 3" stroke-linecap="round"/></svg>',
  copy: '<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.3"><rect x="2.6" y="2.6" width="8" height="8" rx="1.2"/><path d="M5.8 12.6h6a1 1 0 0 0 1-1v-6"/></svg>',
  trash:
    '<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.3" stroke-linecap="round"><path d="M2.6 4.4h10.8M6 4.4V2.9h4v1.5M3.8 4.4l.7 8.2a1 1 0 0 0 1 .9h5a1 1 0 0 0 1-.9l.7-8.2M6.6 7v4M9.4 7v4"/></svg>',
  chevron: '<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round"><path d="m6.2 4 4 4-4 4"/></svg>',
  collapseDown:
    '<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round"><path d="m4 6.2 4 4 4-4"/></svg>',
  collapseRight:
    '<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round"><path d="m6.2 4 4 4-4 4"/></svg>',
  wrap: '<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round"><path d="M2.6 4.4h6.6a2 2 0 0 1 0 4H6.8a2 2 0 0 0 0 4h6.6M12.4 10.4l2-2-2-2"/></svg>',
  alignLeft:
    '<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round"><path d="M2.4 3.6h11.2M2.4 8h7M2.4 12.4h11.2"/></svg>',
  alignCenter:
    '<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round"><path d="M2.4 3.6h11.2M4.6 8h6.8M2.4 12.4h11.2"/></svg>',
  alignRight:
    '<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round"><path d="M2.4 3.6h11.2M6.6 8h7M2.4 12.4h11.2"/></svg>',
  alignJustify:
    '<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round"><path d="M2.4 3.6h11.2M2.4 8h11.2M2.4 12.4h11.2"/></svg>',
  bulb:
    '<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.3" stroke-linecap="round"><path d="M8 2.6a3.8 3.8 0 0 1 2.2 6.9c-.5.4-.8.8-.8 1.4v.3H6.6v-.3c0-.6-.3-1-.8-1.4A3.8 3.8 0 0 1 8 2.6ZM6.6 13h2.8M7.2 14.6h1.6"/></svg>',
} as const

export type IconName = keyof typeof ICONS
