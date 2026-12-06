import { encryptUploadBytes, resolveUploadDir } from '@/api/attachments'
import { noteImageUrl } from '@/utils/note-assets'

/**
 * 笔记图片的加密上传链路。
 *
 * 编辑器的三条入口（工具栏选图 / 粘贴 / 拖入）都收敛到这里：读文件 → 走既有
 * `encryptUploadBytes` 落成 WST1 密文 → 返回 `wst-img://` 地址。正文只存地址，
 * 渲染时由自定义协议按需解密，不落明文副本。
 */

export interface NoteUploadResult {
  urls: string[]
  failed: number
  /** 失败原因（按文件一条），供调用方写日志 / 提示 */
  errors: string[]
}

function errorText(error: unknown): string {
  if (error instanceof Error) return error.message
  return String(error)
}

export function isImageFile(file: File): boolean {
  if (file.type && file.type.startsWith('image/')) return true
  // 部分 WebView 拿不到 type，用扩展名兜底
  return /\.(png|jpe?g|gif|webp|bmp|svg|avif|ico)$/i.test(file.name || '')
}

function extOf(file: File): string {
  const name = file.name || ''
  const idx = name.lastIndexOf('.')
  if (idx >= 0 && idx < name.length - 1) return name.slice(idx + 1).toLowerCase()
  const type = file.type || ''
  const slash = type.indexOf('/')
  return slash >= 0 ? type.slice(slash + 1).toLowerCase() : ''
}

function readFileAsBase64(file: File): Promise<string> {
  return new Promise((resolve, reject) => {
    const reader = new FileReader()
    reader.onload = () => {
      const result = reader.result
      if (typeof result !== 'string') {
        reject(new Error('读取文件失败'))
        return
      }
      const idx = result.indexOf(',')
      resolve(idx >= 0 ? result.slice(idx + 1) : result)
    }
    reader.onerror = () => reject(reader.error ?? new Error('读取文件失败'))
    reader.readAsDataURL(file)
  })
}

function pastedImageName(index: number, total: number, ext: string): string {
  const now = new Date()
  const pad = (n: number) => String(n).padStart(2, '0')
  const stamp =
    `${now.getFullYear()}${pad(now.getMonth() + 1)}${pad(now.getDate())}` +
    `-${pad(now.getHours())}${pad(now.getMinutes())}${pad(now.getSeconds())}`
  const suffix = total > 1 ? `-${index + 1}` : ''
  return `粘贴图片-${stamp}${suffix}.${ext || 'png'}`
}

/** 剪贴板 / 文件选择里的 File 统一命名：有名字用原名，没名字按粘贴时间生成 */
function uploadFileName(file: File, index: number, total: number): string {
  const name = (file.name || '').trim()
  return name || pastedImageName(index, total, extOf(file))
}

/**
 * 上传一批图片，返回可直接插进正文的地址。
 * 非图片文件会被跳过（不算失败），单张失败不阻断整批。
 */
export async function uploadNoteImages(
  files: File[],
  defaultUploadDir: string | null,
): Promise<NoteUploadResult> {
  const images = files.filter(isImageFile)
  const result: NoteUploadResult = { urls: [], failed: 0, errors: [] }
  if (images.length === 0) return result

  let uploadDir: string
  try {
    uploadDir = await resolveUploadDir(defaultUploadDir)
  } catch (error) {
    result.failed = images.length
    result.errors.push(`解析上传目录失败: ${errorText(error)}`)
    return result
  }

  for (const [index, file] of images.entries()) {
    try {
      const dataB64 = await readFileAsBase64(file)
      if (!dataB64) throw new Error('文件内容为空')
      const meta = await encryptUploadBytes(
        uploadDir,
        uploadFileName(file, index, images.length),
        extOf(file),
        dataB64,
      )
      result.urls.push(noteImageUrl(meta.id, meta.ext, meta.dir))
    } catch (error) {
      result.failed += 1
      result.errors.push(`${file.name || '剪贴板图片'}: ${errorText(error)}`)
    }
  }

  return result
}
