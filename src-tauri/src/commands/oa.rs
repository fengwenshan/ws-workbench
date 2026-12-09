//! Risen OA：多账号管理 + 一键登录。
//!
//! Chrome 且插件已加载时，应用走完整 CAS + `loginV3`/`loginV4` 登录，把收集到的
//! cookie 通过一次性 loopback 服务交给扩展写入浏览器；其他浏览器回退到 ticket 方式。

use std::path::PathBuf;

use serde::Serialize;
use tauri::AppHandle;

use crate::browser_ext::BrowserInfo;
use crate::oa::accounts::{self, OaAccountInput, OaAccountPublic};

#[tauri::command]
pub fn oa_accounts(app: AppHandle) -> Result<Vec<OaAccountPublic>, String> {
    Ok(accounts::public(&accounts::load(&app)?))
}

#[tauri::command]
pub fn oa_account_save(
    app: AppHandle,
    input: OaAccountInput,
) -> Result<Vec<OaAccountPublic>, String> {
    accounts::upsert(&app, &input)
}

#[tauri::command]
pub fn oa_account_delete(app: AppHandle, id: String) -> Result<Vec<OaAccountPublic>, String> {
    accounts::delete(&app, &id)
}

#[derive(Debug, Clone, Serialize)]
pub struct OaLoginResult {
    pub browser: BrowserInfo,
    pub opened: bool,
    pub open_error: Option<String>,
    /// `cookies`：完整登录 + 扩展写入；`ticket`：回退到只把 ticket 交给浏览器
    pub mode: String,
    /// 扩展是否真的确认写入了 cookie（仅 cookies 模式有意义）
    pub synced: bool,
    /// 同步失败原因；成功或 ticket 模式为 None
    pub sync_error: Option<String>,
}

/// 用保存的账号登录。Chrome + 插件可用时同步全部 cookie；否则回退 ticket 方式。
// TODO(platform-verify:windows): 只剩「整条点击登录」这一步需要中完整性安装版实机走一遍。
// 已实机验证的部分：默认浏览器映射到 Chrome（is_default）、扩展 ID 算法（UTF-16LE，
// 与本机 Chrome Preferences 记录的 2 条未打包扩展 ID 全部一致）、cookie 桥握手
// （真实 bridge + Chrome 打开扩展页 → /cookies、/done、扩展确认成功）。
// 验证步骤：装 beta 包（中完整性；低完整性沙箱里 spawn Chrome 会被 UIPI 拦住，收不到任何回调），
// 用真实 OA 账号在 OA 页点登录；期望：日志「登录模式: cookies」+「cookie 同步: 成功」，
// 浏览器落在 OA 首页且 /rsprj/web/ 不跳登录页。需真实账号，不能在 CI 里验证；通过后删除本 TODO。
#[tauri::command]
pub async fn oa_login(
    app: AppHandle,
    account_id: String,
    browser_id: String,
) -> Result<OaLoginResult, String> {
    let browsers = crate::browser_ext::detect_browsers(true);
    let browser = if browser_id == crate::browser_ext::DEFAULT_BROWSER_ID {
        browsers
            .iter()
            .find(|browser| browser.is_default)
            .cloned()
            .unwrap_or_else(|| {
                BrowserInfo::new(
                    crate::browser_ext::DEFAULT_BROWSER_ID,
                    "默认浏览器",
                    PathBuf::new(),
                    None,
                    false,
                    false,
                )
            })
    } else {
        browsers
            .iter()
            .find(|browser| browser.id == browser_id)
            .cloned()
            .ok_or_else(|| format!("未检测到浏览器 {browser_id}"))?
    };
    eprintln!("[oa] 登录开始，目标浏览器: {}", browser.name);
    let account = accounts::find(&app, &account_id).map_err(|err| {
        eprintln!("[oa] 读取账号失败: {err}");
        err
    })?;

    let data_dir = crate::config::data_dir(&app)?;
    let managed = crate::browser_ext::managed_dir(&data_dir);
    // 旧版插件没有 bridge 页：即使已加载也回退 ticket，避免打开一个 404 的扩展页
    let bridge_page = managed.join("tabs").join("bridge.html");
    let extension_ready = browser.supports_extensions
        && bridge_page.is_file()
        && crate::browser_ext::is_loaded(&browser.id, &managed);
    eprintln!(
        "[oa] 登录模式: {}",
        if extension_ready { "cookies" } else { "ticket" }
    );

    let (opened, synced, mode, sync_error) = if extension_ready {
        let cookies = crate::oa::login::login_cookies(&account.username, &account.password)
            .await
            .map_err(|err| {
                eprintln!("[oa] 完整登录失败: {err}");
                err
            })?;
        let extension_id = crate::oa::bridge::extension_id(&managed).map_err(|err| {
            eprintln!("[oa] 计算插件 ID 失败: {err}");
            err
        })?;
        let bridge = crate::oa::bridge::CookieBridge::start(cookies).map_err(|err| {
            eprintln!("[oa] 启动登录状态同步服务失败: {err}");
            err
        })?;
        let url = bridge.url(&extension_id, crate::oa::login::OA_SERVICE);
        eprintln!("[oa] 打开扩展 bridge 页（插件 ID: {extension_id}，端口: {}）", bridge.port);
        let opened = crate::browser_ext::open_url(&browser.id, &url);
        let sync_result = if opened.is_ok() {
            bridge.wait(std::time::Duration::from_secs(8))
        } else {
            Err("浏览器没有打开".to_string())
        };
        let synced = sync_result.is_ok();
        let sync_error = sync_result.err();
        eprintln!(
            "[oa] 浏览器打开: {}，cookie 同步: {}",
            if opened.is_ok() { "成功" } else { "失败" },
            sync_error.as_deref().unwrap_or("成功")
        );
        (opened, synced, "cookies", sync_error)
    } else {
        let ticket = crate::oa::login::login_ticket(&account.username, &account.password)
            .await
            .map_err(|err| {
                eprintln!("[oa] CAS 登录失败: {err}");
                err
            })?;
        eprintln!("[oa] CAS ticket 已获取，回退 ticket 方式");
        let opened = crate::browser_ext::open_url(&browser.id, &ticket);
        eprintln!(
            "[oa] 浏览器打开: {}",
            if opened.is_ok() { "成功" } else { "失败" }
        );
        (opened, false, "ticket", None)
    };

    if opened.is_ok() {
        if let Err(err) = accounts::mark_logged_in(&app, &account_id) {
            eprintln!("[oa] 更新上次登录时间失败: {err}");
        }
    }
    let (opened, open_error) = match opened {
        Ok(()) => (true, None),
        Err(err) => (false, Some(err)),
    };
    Ok(OaLoginResult {
        browser,
        opened,
        open_error,
        mode: mode.to_string(),
        synced,
        sync_error,
    })
}
