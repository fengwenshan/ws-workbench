//! Windows 任务栏未读红点：`ITaskbarList3::SetOverlayIcon`。
//!
//! 选 overlay 而不是换应用图标的原因：任务栏按钮取的是大图标（`ICON_BIG`），
//! Tauri 的 `set_icon` 只改小图标（tao 的 `set_window_icon` 固定 `IconType::Small`），
//! 改了任务栏也看不到；overlay 是系统给「未读」准备的正规位置，右下角一个小红点，
//! 不动应用图标本身，也不影响托盘。
//!
//! TODO(platform-verify:windows): 任务栏按钮右下角的红点是否可见、切回前台是否消失；
//! 验证步骤：Windows 实机装 beta 版，两台机器互相发现后，把主窗口切到别的应用再让
//! 对方发一条消息；期望：任务栏 ws-workbench 按钮右下角出现红点，点该按钮回到应用后
//! 红点消失、界面停在 LANLink 页。注意：提权窗口 / 低完整性沙箱里 Explorer 可能不画
//! overlay，需在正常安装版验证，不要在沙箱或提权进程里判定失败。

use std::ffi::c_void;
use std::sync::atomic::{AtomicIsize, Ordering};

use tauri::{AppHandle, Manager};
use windows::core::{HSTRING, PCWSTR};
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Gdi::{
    CreateBitmap, CreateDIBSection, DeleteObject, GetDC, ReleaseDC, BITMAPINFO, BITMAPV5HEADER,
    BI_BITFIELDS, DIB_RGB_COLORS, HGDIOBJ,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED,
};
use windows::Win32::UI::Shell::{ITaskbarList3, TaskbarList};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateIconIndirect, DestroyIcon, HICON, ICONINFO,
};

/// overlay 图标边长（系统推荐 16×16，高 DPI 下由 Explorer 自行缩放）。
const ICON_SIZE: usize = 16;
/// 正在使用的 overlay 图标句柄；0 = 没有。
///
/// `SetOverlayIcon` 不接管句柄所有权，图标必须一直有效到被替换，
/// 所以放静态里，清红点时再 `DestroyIcon`。
static OVERLAY: AtomicIsize = AtomicIsize::new(0);

/// 开 / 关任务栏红点。调用方可以来自任意线程，统一挪到主线程执行
/// （COM 对象和窗口句柄都要求主线程）。
pub fn set_overlay(app: &AppHandle, on: bool) {
    let app = app.clone();
    let _ = app.clone().run_on_main_thread(move || apply(&app, on));
}

fn apply(app: &AppHandle, on: bool) {
    let Some(window) = app.get_webview_window("main") else {
        return;
    };
    // tauri 依赖 windows 0.62，本项目锁在 0.61：两边 HWND 是不同类型，
    // 拿裸指针重新包一层即可。
    let Ok(raw) = window.hwnd() else {
        return;
    };
    let hwnd = HWND(raw.0);
    let Ok(taskbar) = taskbar() else {
        eprintln!("[attention] 取不到任务栏接口，跳过红点");
        return;
    };

    unsafe {
        if on {
            let icon = match create_overlay_icon() {
                Some(icon) => icon,
                None => {
                    eprintln!("[attention] 生成红点图标失败");
                    return;
                }
            };
            let description = HSTRING::from("LANLink 有新消息");
            if let Err(err) = taskbar.SetOverlayIcon(hwnd, icon, &description) {
                eprintln!("[attention] 设置任务栏红点失败: {err}");
                let _ = DestroyIcon(icon);
                return;
            }
            // 换掉上一张（正常不会走到，提醒态本身有去重）
            destroy_previous();
            OVERLAY.store(icon.0 as isize, Ordering::Relaxed);
        } else {
            // 传空 HICON 就是撤掉 overlay
            let _ = taskbar.SetOverlayIcon(hwnd, HICON::default(), PCWSTR::null());
            destroy_previous();
        }
    }
}

/// 取任务栏按钮接口（`ITaskbarList3`），失败返回错误让调用方跳过。
fn taskbar() -> windows::core::Result<ITaskbarList3> {
    unsafe {
        // 主线程可能已经初始化过 COM（tao 为拖拽调过 OleInitialize），
        // 重复初始化返回 S_FALSE，忽略即可。
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let list: ITaskbarList3 = CoCreateInstance(&TaskbarList, None, CLSCTX_INPROC_SERVER)?;
        list.HrInit()?;
        Ok(list)
    }
}

fn destroy_previous() {
    let previous = OVERLAY.swap(0, Ordering::Relaxed);
    if previous != 0 {
        unsafe {
            let _ = DestroyIcon(HICON(previous as *mut c_void));
        }
    }
}

/// 画一个 16×16 的红点（白色描边，避免深色任务栏上看不清），转成 HICON。
///
/// 用 32bpp DIB + `CreateIconIndirect`：alpha 通道直接作为图标透明度，
/// 边缘做 1px 渐变，缩小显示时不至于糊成方块。
fn create_overlay_icon() -> Option<HICON> {
    let mut pixels = vec![0u8; ICON_SIZE * ICON_SIZE * 4];
    let center = (ICON_SIZE as f32 - 1.0) / 2.0;
    let outer = ICON_SIZE as f32 / 2.0 - 1.0;
    let inner = outer - 2.5;

    for y in 0..ICON_SIZE {
        for x in 0..ICON_SIZE {
            let dx = x as f32 - center;
            let dy = y as f32 - center;
            let distance = (dx * dx + dy * dy).sqrt();
            // 外缘 1px 渐变，圆内红、白圈、圆外全透明
            let alpha = (outer + 0.5 - distance).clamp(0.0, 1.0);
            if alpha <= 0.0 {
                continue;
            }
            let (r, g, b) = if distance <= inner {
                (239u8, 68u8, 68u8)
            } else {
                (255u8, 255u8, 255u8)
            };
            let offset = (y * ICON_SIZE + x) * 4;
            // DIB 是 BGRA
            pixels[offset] = b;
            pixels[offset + 1] = g;
            pixels[offset + 2] = r;
            pixels[offset + 3] = (alpha * 255.0).round() as u8;
        }
    }

    unsafe {
        let hdc = GetDC(None);
        let header = BITMAPV5HEADER {
            bV5Size: std::mem::size_of::<BITMAPV5HEADER>() as u32,
            bV5Width: ICON_SIZE as i32,
            // 负高度 = 自上而下存储，和上面的像素顺序一致
            bV5Height: -(ICON_SIZE as i32),
            bV5Planes: 1,
            bV5BitCount: 32,
            bV5Compression: BI_BITFIELDS,
            bV5SizeImage: (ICON_SIZE * ICON_SIZE * 4) as u32,
            bV5RedMask: 0x00ff_0000,
            bV5GreenMask: 0x0000_ff00,
            bV5BlueMask: 0x0000_00ff,
            bV5AlphaMask: 0xff00_0000,
            ..Default::default()
        };
        let mut bits: *mut c_void = std::ptr::null_mut();
        let color = match CreateDIBSection(
            Some(hdc),
            &header as *const BITMAPV5HEADER as *const BITMAPINFO,
            DIB_RGB_COLORS,
            &mut bits,
            None,
            0,
        ) {
            Ok(bitmap) => bitmap,
            Err(err) => {
                ReleaseDC(None, hdc);
                eprintln!("[attention] 创建 DIB 失败: {err}");
                return None;
            }
        };
        ReleaseDC(None, hdc);
        if bits.is_null() {
            let _ = DeleteObject(HGDIOBJ::from(color));
            return None;
        }
        std::ptr::copy_nonoverlapping(pixels.as_ptr(), bits as *mut u8, pixels.len());

        // 掩码位图：32bpp 图标靠 alpha 决定透明，掩码留全 0 即可
        let mask_stride = (ICON_SIZE + 31) / 32 * 4;
        let mask_bits = vec![0u8; mask_stride * ICON_SIZE];
        let mask = CreateBitmap(
            ICON_SIZE as i32,
            ICON_SIZE as i32,
            1,
            1,
            Some(mask_bits.as_ptr() as *const c_void),
        );

        let info = ICONINFO {
            fIcon: true.into(),
            xHotspot: 0,
            yHotspot: 0,
            hbmMask: mask,
            hbmColor: color,
        };
        let icon = CreateIconIndirect(&info);
        // CreateIconIndirect 会复制位图，原句柄可以马上释放
        let _ = DeleteObject(HGDIOBJ::from(color));
        let _ = DeleteObject(HGDIOBJ::from(mask));

        match icon {
            Ok(icon) => Some(icon),
            Err(err) => {
                eprintln!("[attention] 创建 overlay 图标失败: {err}");
                None
            }
        }
    }
}
