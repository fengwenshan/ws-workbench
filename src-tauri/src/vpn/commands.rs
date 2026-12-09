//! VPN 相关的 Tauri 命令与状态轮询

use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use tauri::{AppHandle, Emitter, Manager, State};

use crate::platform::{Os, Platform};
use crate::vpn::guide;
use crate::vpn::models::*;
use crate::vpn::session::{LogCursor, VpnSession};
use crate::vpn::models::ProxyMode;
use crate::vpn::{elevate, netcheck, notify, platform};

/// 状态轮询间隔：既能让界面反应够快，也不会把磁盘打满
const POLL_INTERVAL: Duration = Duration::from_millis(600);

/// 前端监听的事件名
pub const EVENT_STATUS: &str = "vpn-status";
pub const EVENT_LOG: &str = "vpn-log";

/// 运行期状态
pub struct VpnRuntime {
    pub session: VpnSession,
    /// 运行期「当前生效配置」：同通道共享隧道时，它是切过去的那份配置的 id
    pub policy_profile_id: Option<String>,
    /// 已经推给前端的日志游标
    pub log_cursor: LogCursor,
    /// 上一次推送的状态，避免重复 emit
    pub last_status: Option<VpnStatus>,
    /// 上一次提权方式的描述，用于界面提示
    pub elevation: String,
}

pub struct VpnState(pub Mutex<VpnRuntime>);

impl VpnState {
    pub fn new(session: VpnSession) -> Self {
        VpnState(Mutex::new(VpnRuntime {
            session,
            policy_profile_id: None,
            log_cursor: LogCursor::default(),
            last_status: None,
            elevation: String::new(),
        }))
    }
}

/// 会话目录：主进程与提权 worker 都要能读写。
///
/// 首选应用数据目录（Roaming），但那里并不总是可写：企业策略、杀毒软件的
/// 受控文件夹访问、以及从受限令牌启动的进程都可能被拒绝。这种情况不该让整个
/// VPN 功能直接失败，所以依次退到本地数据目录、临时目录。
///
/// 解析结果会缓存：状态轮询每 600ms 就要用一次，不能每次都去探测磁盘。
static SESSION_DIR: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

/// 用户在界面上看到的会话目录来源，用于解释「为什么日志不在预期位置」
static SESSION_DIR_ORIGIN: std::sync::OnceLock<String> = std::sync::OnceLock::new();

/// 启动时没能探测到可写会话目录的原因（成功时为空）。
///
/// 这种情况会退到临时目录，然后**一直用到重启**。以前失败原因只打在 stderr 上，
/// GUI 用户看不到，最后只在点「连接」时看到一句
/// 「创建会话目录失败 C:\...\Temp\ws-workbench-vpn: 拒绝访问」——
/// 指向的临时目录只是受害者，真正的原因（用户目录当时不可写）被藏起来了。
static SESSION_DIR_ERROR: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

pub fn session_dir(app: &AppHandle) -> Result<PathBuf, String> {
    if let Some(dir) = SESSION_DIR.get() {
        return Ok(dir.clone());
    }
    let (dir, origin) = resolve_session_dir(app)?;
    let _ = SESSION_DIR.set(dir.clone());
    let _ = SESSION_DIR_ORIGIN.set(origin);
    Ok(dir)
}

/// 会话目录来自哪个位置（应用数据目录 / 本地数据目录 / 临时目录）
pub fn session_dir_origin() -> String {
    SESSION_DIR_ORIGIN
        .get()
        .cloned()
        .unwrap_or_else(|| "应用数据目录".to_string())
}

/// 把「启动时探测会话目录失败」的上下文拼到错误信息后面（没失败过就返回空串）。
fn session_dir_diagnosis() -> String {
    let reason = SESSION_DIR_ERROR
        .lock()
        .ok()
        .and_then(|slot| slot.clone())
        .unwrap_or_default();
    if reason.trim().is_empty() {
        return String::new();
    }
    format!(
        "\n应用启动时没能找到可写的会话目录，只能退到临时目录：{}。\
         重启应用会重新探测；如果重启后仍然失败，\
         请检查杀毒软件的「受控文件夹访问」或企业策略是否禁止本程序写入用户目录。",
        reason
    )
}

fn resolve_session_dir(app: &AppHandle) -> Result<(PathBuf, String), String> {
    let mut candidates: Vec<(String, PathBuf)> = Vec::new();
    if let Ok(base) = app.path().app_data_dir() {
        candidates.push(("应用数据目录".to_string(), base));
    }
    if let Ok(base) = app.path().app_local_data_dir() {
        candidates.push(("本地数据目录".to_string(), base));
    }
    // dev 构建在受限环境（受控文件夹访问、沙箱）下可能连本地数据目录都建不出来。
    // 这时退到可执行文件旁：target/debug 对开发进程一定可写，提权 worker 也用同一路径。
    // 目录名不能叫 `ws-workbench-dev`：开发构建的二进制本身就叫这个名字（macOS 的
    // Dock / 菜单栏认可执行文件名），同目录下会打架。
    #[cfg(debug_assertions)]
    if let Ok(exe) = std::env::current_exe() {
        if let Some(parent) = exe.parent() {
            candidates.push((
                "开发目录（可执行文件旁）".to_string(),
                parent.join("ws-workbench-vpn-dev"),
            ));
        }
    }
    // 便携版、以及用户目录整个不可写的机器：可执行文件旁边一定是我们自己的目录，
    // 不需要任何额外的用户目录权限。放在临时目录**之前**——临时目录会随时间被清理，
    // 而且它自己也可能不可写（本机就遇到过 TEMP 的权限被改过、整个目录写不了的情况）。
    if let Ok(exe) = std::env::current_exe() {
        if let Some(parent) = exe.parent() {
            candidates.push(("程序目录（可执行文件旁）".to_string(), parent.to_path_buf()));
        }
    }
    // 兜底：临时目录在当前用户 profile 下，权限最宽松
    candidates.push((
        "临时目录".to_string(),
        std::env::temp_dir().join(crate::vpn::APP_DIR_NAME),
    ));

    let mut tried: Vec<String> = Vec::new();
    for (label, base) in candidates {
        match probe_writable(&base) {
            Some(dir) => {
                if let Ok(mut slot) = SESSION_DIR_ERROR.lock() {
                    *slot = None;
                }
                return Ok((dir, label));
            }
            None => tried.push(base.display().to_string()),
        }
    }

    let reason = format!(
        "找不到可写的会话目录，已依次尝试：{}。\
         请检查杀毒软件的受控文件夹访问或企业策略是否禁止本程序写入用户目录。",
        tried.join("、")
    );
    if let Ok(mut slot) = SESSION_DIR_ERROR.lock() {
        *slot = Some(format!("已依次尝试：{}", tried.join("、")));
    }
    Err(reason)
}

/// 目录能建出来不代表能写进去。
///
/// `create_dir_all` 在目录已存在时会直接返回成功，把一个只读目录也伪装成可用，
/// 所以必须真写一个探针文件才算数 —— 否则问题会推迟到连接时才爆发。
///
/// 探测失败会重试几次：杀毒软件/索引器短暂持有刚建的目录、或沙箱在切换策略的
/// 一瞬间收紧权限，都会让一次探测假失败，进而把整个会话退到临时目录直到重启。
fn probe_writable(base: &std::path::Path) -> Option<PathBuf> {
    let dir = base.join(session_subdir());
    for attempt in 0..3 {
        if attempt > 0 {
            std::thread::sleep(std::time::Duration::from_millis(120));
        }
        if std::fs::create_dir_all(&dir).is_err() {
            continue;
        }
        let probe = dir.join(".write-probe");
        if std::fs::write(&probe, b"ok").is_err() {
            continue;
        }
        let _ = std::fs::remove_file(&probe);
        return Some(dir);
    }
    None
}

fn session_of(app: &AppHandle) -> Result<VpnSession, String> {
    Ok(VpnSession::new(session_dir(app)?))
}

/// 会话子目录名：安装包和开发版共用同一个（`app_data_dir` 相同，identifier 都是
/// `com.ws.workbench`）。
///
/// 曾经试着按构建分开（开发版 `vpn-dev`），代价是两个窗口互相看不见状态：开发版
/// 显示「未连接」而隧道其实是安装包连着的，于是被诱导再连一次、抢同一套路由。
/// 现在改成共享目录 + 归属标记（见 `session_owner_view` / `ensure_can_control`）：
/// 谁连的谁才能断开，别的实例只看不动。
pub fn session_subdir() -> &'static str {
    "vpn"
}

/// 界面用的归属视图：谁开着这条连接、是不是本进程。
#[derive(Debug, Clone, serde::Serialize)]
pub struct SessionOwnerView {
    pub pid: u32,
    /// 实例名（`ws-workbench` / `ws-workbench-dev`）
    pub name: String,
    /// false = 只能看，连接 / 断开 / 改规则都按不动
    pub mine: bool,
}

fn owner_label(owner: &crate::vpn::session::SessionOwner) -> String {
    if owner.name.trim().is_empty() {
        "另一个窗口".to_string()
    } else {
        owner.name.clone()
    }
}

/// 当前这条连接归谁：`owner.json` 只在连接存在期间存在，断开时由 worker 删掉。
///
/// 记录里的进程已经消失（崩溃 / 被强杀 / 开发版自动重启）时返回 `None`：这条连接
/// 已经没有人在持有，界面不能显示成「由另一个窗口连接」，否则按钮永远按不动 ——
/// 实际动作走的是 [`ensure_can_control`]，那种情况本来就放行，两边判断必须一致。
pub fn session_owner_view(session: &VpnSession) -> Option<SessionOwnerView> {
    let owner = session.read_owner()?;
    let mine = owner.pid == std::process::id();
    if !mine && !is_process_alive(owner.pid) {
        return None;
    }
    Some(SessionOwnerView {
        pid: owner.pid,
        name: owner_label(&owner),
        mine,
    })
}

/// 只有开这条连接的实例能断开 / 改规则，其余实例一律拒绝。
///
/// 退出收尾（托盘退出、Cmd+Q、关机）也走这个判断：`owner.json` 指向另一个还活着
/// 的进程时，本次退出不能拆别人的隧道，也不能删它的控制文件。记录里的进程已经
/// 消失（崩溃 / 被强杀）则放行，由本次操作接管收尾。
pub fn ensure_can_control(session: &VpnSession) -> Result<(), String> {
    check_control(session, std::process::id(), is_process_alive)
}

/// [`ensure_can_control`] 的纯判定版本：进程存活判断注入进来，单测不用真去查进程表。
fn check_control(
    session: &VpnSession,
    mine: u32,
    alive: impl Fn(u32) -> bool,
) -> Result<(), String> {
    let Some(owner) = session.read_owner() else {
        return Ok(());
    };
    if owner.pid == mine || !alive(owner.pid) {
        return Ok(());
    }
    Err(format!(
        "VPN 正由「{}」连接：只有那个窗口能断开或修改，这个窗口只能看状态",
        owner_label(&owner)
    ))
}

/// 上次注册免 UAC 计划任务时用的会话目录（记在配置里）。
///
/// 计划任务的命令行把会话目录写死了，所以「任务存在」不等于「任务可用」。
/// 记一份到 store 里，连接时比一下字符串就够了，不必每次去查任务定义。
fn recorded_task_dir(app: &AppHandle) -> Option<String> {
    let dir = crate::config::load_config(app).vpn_worker_session_dir;
    if dir.trim().is_empty() {
        None
    } else {
        Some(dir)
    }
}

/// 把「注册计划任务时用的会话目录」记进配置，供下次连接比对。
fn remember_task_dir(app: &AppHandle, dir: &std::path::Path) {
    let mut config = crate::config::load_config(app);
    let value = dir.to_string_lossy().to_string();
    if config.vpn_worker_session_dir == value {
        return;
    }
    config.vpn_worker_session_dir = value;
    if let Err(err) = crate::config::save_config(app, &config) {
        // 记不上不影响本次连接，只是下次可能多弹一次 UAC，不要因此中断流程
        eprintln!("记录计划任务会话目录失败: {}", err);
    }
}

/// 清掉记录（移除计划任务时一并调用）
fn forget_task_dir(app: &AppHandle) {
    let mut config = crate::config::load_config(app);
    if config.vpn_worker_session_dir.is_empty() {
        return;
    }
    config.vpn_worker_session_dir = String::new();
    let _ = crate::config::save_config(app, &config);
}

// ============================== 连接器 ==============================

/// 组装探测上下文：资源目录 / 可执行文件目录 / 应用数据目录。
/// 与项目打包页共用同一份上下文，保证「设置页里指定的路径」两边都生效。
fn detect_context(app: &AppHandle) -> crate::apps::AppContext {
    crate::commands::app_context(app)
}

#[tauri::command]
pub fn vpn_detect_connectors(
    app: AppHandle,
    custom_openconnect: Option<String>,
) -> Vec<ConnectorInfo> {
    platform::detect_all(
        &detect_context(&app),
        custom_openconnect.as_deref().unwrap_or(""),
    )
}

/// 记住用户指定的 openconnect 运行位置。
///
/// 传进来的可能是可执行文件本身、它所在的目录，或 Homebrew 的 Cellar 版本目录，
/// 由 `platform::import_openconnect` 统一解析。当前产品只支持 macOS / Windows，
/// 两边都固定用安装包内置副本、拒绝导入外部副本；保留这个命令是为了平台层签名统一，
/// 将来支持 Linux 时直接接上即可。
#[tauri::command]
pub fn vpn_import_openconnect(app: AppHandle, source_dir: String) -> Result<String, String> {
    let data_dir = app
        .path()
        .app_data_dir()
        .map_err(|e| format!("无法获取应用数据目录: {}", e))?;
    let imported = platform::import_openconnect(&data_dir, std::path::Path::new(&source_dir))?;
    // 位置一定要回显：自定义前缀叫什么名字都行，用户只能靠这行确认程序认的是哪个文件
    Ok(format!(
        "已记住 OpenConnect {} 的位置：{}",
        imported.version, imported.path
    ))
}

#[tauri::command]
pub fn vpn_remove_managed_openconnect(app: AppHandle) -> Result<String, String> {
    let data_dir = app
        .path()
        .app_data_dir()
        .map_err(|e| format!("无法获取应用数据目录: {}", e))?;
    platform::remove_managed_openconnect(&data_dir)?;
    Ok("已移除登记的 OpenConnect 位置".to_string())
}

#[tauri::command]
pub fn vpn_install_guide(candidates: Vec<ConnectorInfo>) -> InstallGuide {
    let openconnect_available = candidates
        .iter()
        .any(|c| c.kind == "openconnect" && c.available);
    guide::build(Os::current(), openconnect_available)
}

// ============================== 规则校验 ==============================

/// 单条规则的入参校验，供 UI 即时反馈。
pub fn validate_rule_input(kind: &str, value: &str) -> Result<(), String> {
    use crate::vpn::rule_engine::RuleKind;
    let kind = RuleKind::parse(kind)?;
    if value.trim().is_empty() {
        return Err("匹配值不能为空".to_string());
    }
    match kind {
        RuleKind::Domain | RuleKind::DomainSuffix => {
            crate::vpn::split::normalize_domain(value)
                .ok_or_else(|| format!("不是合法域名：{}", value))?;
        }
        RuleKind::IpCidr => {
            crate::vpn::split::normalize_ip_rule(value)?;
        }
    }
    Ok(())
}

/// 校验单条规则，返回可以落盘的规范化值。
///
/// 域名规则原样返回；`IP-CIDR` 返回归一后的 CIDR（单 IP 补成 `/32`，
/// 网段抹掉主机位），前端保存时直接用这个值。
#[tauri::command]
pub fn vpn_validate_rule(kind: String, value: String) -> Result<String, String> {
    validate_rule_input(&kind, &value)?;
    match crate::vpn::rule_engine::RuleKind::parse(&kind)? {
        crate::vpn::rule_engine::RuleKind::IpCidr => {
            crate::vpn::split::normalize_ip_rule(&value)
        }
        _ => Ok(value),
    }
}

/// 预览一条输入会走哪：和真实数据面共用同一套判定。
///
/// 输入可以是域名，也可以是 IPv4 地址 / 网段（`IP-CIDR` 按最长前缀判定）；
/// 输入是网段时按网络地址判定。域名走 [`SplitPlan::tunnels`]，IP 走
/// [`SplitPlan::ip_tunnels`]。直连例外在预览里必须显示 DIRECT。
pub(crate) fn preview_verdict(
    rules: &[VpnRule],
    default_policy: &str,
    target: Option<&str>,
) -> Result<String, String> {
    let plan = crate::vpn::split::plan(rules, default_policy);
    let Some(target) = target.map(str::trim).filter(|item| !item.is_empty()) else {
        return Err("请提供要预览的域名或 IP".to_string());
    };
    if let Ok(normalized) = crate::vpn::split::normalize_ip_rule(target) {
        let (network, _) = crate::vpn::route::parse_cidr(&normalized)?;
        let ip = std::net::Ipv4Addr::from(network);
        return Ok(if plan.ip_tunnels(ip) { "VPN" } else { "DIRECT" }.to_string());
    }
    Ok(if plan.tunnels(target) { "VPN" } else { "DIRECT" }.to_string())
}

#[tauri::command]
pub fn vpn_preview_rules(
    rules: Vec<VpnRule>,
    default_policy: String,
    target: Option<String>,
) -> Result<String, String> {
    preview_verdict(&rules, &default_policy, target.as_deref())
}

// ============================== 提权 ==============================

#[derive(serde::Serialize)]
pub struct ElevationInfo {
    /// 当前进程是否已是管理员
    pub elevated: bool,
    /// 任务本身是否存在（可能指向旧程序/旧会话目录）
    pub task_exists: bool,
    /// Windows 计划任务是否已注册且指向当前程序（注册后连接不再弹 UAC）
    pub task_ready: bool,
    /// 平台
    pub platform: String,
    /// 给界面的一句话说明
    pub hint: String,
}

#[tauri::command]
pub fn vpn_elevation_info(app: AppHandle) -> ElevationInfo {
    // 平台判断统一走 platform 模块。
    // 之前这里是「不是 windows 就当 macos」，Linux 上会错误地提示系统授权框。
    let os = Os::current();
    let elevated = elevate::is_elevated();
    // 任务存在还不够：里面写死了会话目录，回退过就作废了，
    // 否则界面会显示「已注册免 UAC」，结果连接时又弹一次 UAC。
    let task_exists = elevate::worker_task_exists();
    let task_ready = match (session_of(&app), std::env::current_exe()) {
        (Ok(session), Ok(exe)) => {
            let recorded = recorded_task_dir(&app);
            task_exists && elevate::worker_task_matches(&exe, &session.dir, recorded.as_deref())
        }
        _ => task_exists,
    };

    let hint = if elevated {
        "当前已是管理员权限，无需额外提权".to_string()
    } else if Platform::is_windows(&Platform) {
        if task_ready {
            "已注册免 UAC 计划任务，之后连接不再弹管理员确认；\
             换新包时覆盖解压到同一个目录，升级后也不会再弹"
                .to_string()
        } else if task_exists {
            "现有计划任务指向旧程序或旧目录：下次连接只弹一次 UAC，\
             会在同一次里自动刷新到当前版本，之后不再弹"
                .to_string()
        } else {
            "首次连接会弹一次管理员确认，并在同一次里自动注册免 UAC 任务；\
             之后连接不再弹框"
                .to_string()
        }
    } else if Platform::is_macos(&Platform) {
        "首次连接会弹出系统授权框（等价于 Windows 的 UAC）".to_string()
    } else {
        "Linux 下需要 root 权限或 CAP_NET_ADMIN 才能创建隧道并修改路由".to_string()
    };

    ElevationInfo {
        elevated,
        task_exists,
        task_ready,
        platform: os.as_str().to_string(),
        hint,
    }
}

/// 注册免 UAC 的计划任务（Windows 会弹一次 UAC 用于注册）
#[tauri::command]
pub fn vpn_setup_elevation(app: AppHandle) -> Result<String, String> {
    let session = session_of(&app)?;
    let exe = std::env::current_exe().map_err(|e| format!("取当前程序路径失败: {}", e))?;
    session
        .ensure()
        .map_err(|err| format!("{}{}", err, session_dir_diagnosis()))?;
    let matched = elevate::ensure_worker_task(&exe, &session)?;
    if matched {
        // 任务命令行里带着会话目录，记下来，下次连接就知道它还有没有效
        remember_task_dir(&app, &session.dir);
        Ok("计划任务已注册，之后连接不再弹 UAC".to_string())
    } else if elevate::worker_task_exists() {
        session.append_log(
            "[elevate] 计划任务已存在，但任务定义没有指向当前程序或会话目录；\
             请先移除任务后重试",
        );
        Err("计划任务已存在，但没有指向当前程序/会话目录，状态未生效。请先点“移除任务”，再重新注册。".to_string())
    } else {
        Err("计划任务注册后未查询到，可能被系统策略拦截".to_string())
    }
}

#[tauri::command]
pub fn vpn_remove_elevation(app: AppHandle) -> Result<String, String> {
    // macOS：移掉免密码助手（用一次授权框，删掉 sudoers 与脚本）
    #[cfg(target_os = "macos")]
    {
        elevate::remove_helper_elevated()?;
        if let Ok(session) = session_of(&app) {
            session.append_log("[elevate] 已移除免密码助手，下次连接会重新询问密码");
        }
        return Ok("已移除免密码助手".to_string());
    }
    #[allow(unreachable_code)]
    if elevate::worker_task_exists() {
        if let Err(first) = elevate::delete_worker_task() {
            // 任务以 HIGHEST 权限注册，普通权限删除可能被拒绝。以前这里直接
            // 把错误抛给前端，但前端没有 catch，按钮看起来就是“没反应”。
            let session = session_of(&app)?;
            session.append_log(&format!(
                "[elevate] 普通权限删除计划任务失败，改用 UAC 提权删除: {}",
                first
            ));
            elevate::delete_worker_task_elevated(&session).map_err(|second| {
                format!(
                    "移除计划任务失败：{}；提权删除也失败：{}",
                    first, second
                )
            })?;
        }
    }
    forget_task_dir(&app);
    Ok("已移除免 UAC 计划任务".to_string())
}

// ============================== 连接 / 断开 ==============================

#[derive(serde::Serialize)]
pub struct ConnectResult {
    pub connector_name: String,
    pub connector_path: String,
    pub elevation: String,
}

/// 一次连接运行期要用的全部策略。
struct ProxyPlan {
    mode: ProxyMode,
    /// 启用中的规则；全局/直连模式下只是随请求带着，不编译也不参与判定
    rules: Vec<VpnRule>,
    default_policy: String,
}

/// 解析代理模式并整理规则。
///
/// 规则始终全量下发：worker 在全局/直连模式下会忽略它们，但用户切回规则模式时
/// 需要立刻能用，不必重连。是否编译校验由调用方按模式决定。
fn resolve_proxy_plan(
    mode: &str,
    rules: Vec<VpnRule>,
    default_policy: String,
) -> Result<ProxyPlan, String> {
    Ok(ProxyPlan {
        mode: ProxyMode::parse(mode)?,
        rules: rules.into_iter().filter(|rule| rule.enabled).collect(),
        default_policy,
    })
}

/// 编译校验一份规则集；任何一条不合法都返回错误。
/// 连接与运行期热更新共用，保证「能存进配置的规则」和「能连上的规则」一致。
fn validate_rule_set(rules: &[VpnRule], default_policy: &str) -> Result<(), String> {
    use crate::vpn::rule_engine::{Policy, RuleKind};
    for r in rules.iter().filter(|rule| rule.enabled) {
        RuleKind::parse(&r.kind)?;
        Policy::parse(&r.policy)?;
        validate_rule_input(&r.kind, &r.value)?;
    }
    Policy::parse(default_policy)?;
    Ok(())
}

/// 会话是否处于「有活动连接」状态。
///
/// 不能只看 `status.json` 的 `phase`：worker 被强杀 / 开发版自动重启之后，那份
/// 文件会停在「已连接」上，于是新连接被「已有活动连接」挡回去，而界面上根本没有
/// 可断开的连接 —— 用户只能手动删会话文件。这里按 pid 复查一次存活，与
/// [`status_after_liveness`] 用同一套判定。
fn session_is_active(session: &VpnSession) -> bool {
    let status = status_after_liveness(session);
    !matches!(status.phase, VpnPhase::Disconnected | VpnPhase::Failed)
}

/// 运行期切换代理模式。
///
/// 连接中写 `mode` 文件，worker 200ms 内读到并只改判定开关；
/// 未连接时直接返回 Ok，模式本身由前端持久化在配置里。
#[tauri::command]
pub fn vpn_set_proxy_mode(state: State<'_, VpnState>, mode: String) -> Result<(), String> {
    let mode = ProxyMode::parse(&mode)?;
    // 先把 session 复制出来再判归属：确认归属可能要查一次进程表，不能攥着状态锁等
    let session = {
        let runtime = state.0.lock().map_err(|_| "内部状态锁定失败".to_string())?;
        runtime.session.clone()
    };
    if !session_is_active(&session) {
        return Ok(());
    }
    ensure_can_control(&session)?;
    session.write_mode(mode.as_str())
}

/// 运行期推送规则。
///
/// 先编译校验再落盘：校验失败时返回错误，正在运行的旧规则继续生效。
#[tauri::command]
pub fn vpn_push_rules(
    state: State<'_, VpnState>,
    rules: Vec<VpnRule>,
    default_policy: Option<String>,
) -> Result<(), String> {
    let default_policy = default_policy
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "DIRECT".to_string());
    let enabled: Vec<VpnRule> = rules.into_iter().filter(|r| r.enabled).collect();
    validate_rule_set(&enabled, &default_policy)?;
    let enabled_count = enabled.len();
    // 同样：归属判定放在锁外（判定可能要查进程表），锁里只做文件读写
    let session = {
        let runtime = state.0.lock().map_err(|_| "内部状态锁定失败".to_string())?;
        runtime.session.clone()
    };
    if !session_is_active(&session) {
        return Ok(());
    }
    ensure_can_control(&session)?;
    let profile_name = session
        .read_status()
        .map(|status| status.profile_name)
        .unwrap_or_default();
    session.write_rules(&enabled, &default_policy)?;
    // 写进请求文件只代表 worker 会在 200ms 内读到；流水线上这就是「已生效」。
    // 锁已经放开再发通知：PowerShell 要几十到几百毫秒，别占着状态锁。
    spawn_notify(
        &session,
        "分流规则已生效",
        &format!(
            "{} 条规则已重新下发到隧道（{}）",
            enabled_count, profile_name
        ),
    );
    Ok(())
}

/// 同通道切换的三种结论
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SwitchDecision {
    /// 已连接且通道身份相同：只换运行期策略，隧道不动
    Shared,
    /// 已连接但通道身份不同：必须先断开重连
    NeedsReconnect,
    /// 当前没有活动连接
    NoSession,
}

fn decide_switch(active: Option<&str>, target: Option<&str>) -> SwitchDecision {
    match (active, target) {
        (None, _) => SwitchDecision::NoSession,
        // 空身份说明状态文件来自旧版本，不能当成同通道
        (Some(current), Some(next)) if !current.is_empty() && current == next => {
            SwitchDecision::Shared
        }
        _ => SwitchDecision::NeedsReconnect,
    }
}

/// 批量计算配置的通道身份，前端据此渲染「共用通道」状态
#[tauri::command]
pub fn vpn_conn_identities(profiles: Vec<VpnProfile>) -> Vec<String> {
    profiles.iter().map(conn_identity).collect()
}

/// 同通道切换：把运行期策略换成这份配置的规则与模式，隧道、网卡、路由一律不动。
///
/// 返回 true 表示已切换；false 表示通道参数不同，需要前端确认后断开重连。
#[tauri::command]
pub fn vpn_switch_profile(
    state: State<'_, VpnState>,
    profile: VpnProfile,
    rules: Vec<VpnRule>,
    default_policy: Option<String>,
) -> Result<bool, String> {
    // 归属判定放在取锁之前：判定可能要查进程表，别占着状态锁等
    {
        let session = {
            let runtime = state.0.lock().map_err(|_| "内部状态锁定失败".to_string())?;
            runtime.session.clone()
        };
        if !session_is_active(&session) {
            return Err("当前未连接".to_string());
        }
        ensure_can_control(&session)?;
    }
    let mut runtime = state.0.lock().map_err(|_| "内部状态锁定失败".to_string())?;
    let session = runtime.session.clone();
    let status = session.read_status().unwrap_or_default();
    let target = conn_identity(&profile);
    match decide_switch(Some(status.conn_identity.as_str()), Some(target.as_str())) {
        SwitchDecision::NoSession => Err("当前未连接".to_string()),
        SwitchDecision::NeedsReconnect => Ok(false),
        SwitchDecision::Shared => {
            let default_policy = default_policy
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| "DIRECT".to_string());
            let enabled: Vec<VpnRule> =
                rules.into_iter().filter(|rule| rule.enabled).collect();
            // 校验失败就直接返回错误，正在跑的隧道与旧规则都不受影响
            validate_rule_set(&enabled, &default_policy)?;
            session.write_rules(&enabled, &default_policy)?;
            session.write_mode(&profile.proxy_mode)?;
            runtime.policy_profile_id = Some(profile.id.clone());
            Ok(true)
        }
    }
}

/// 必须是 async：非 async 的 Tauri 命令跑在主线程上，而下面的提权步骤要等用户
/// 在系统授权框上点确认（最长 120s + 10s 轮询），同步执行会把整个界面卡死。
#[tauri::command]
pub async fn vpn_connect(
    app: AppHandle,
    state: State<'_, VpnState>,
    profile: VpnProfile,
    rules: Vec<VpnRule>,
    default_policy: Option<String>,
    custom_openconnect: Option<String>,
) -> Result<ConnectResult, String> {
    // 已有活动连接时拒绝再次连接：多个 worker 会抢同一套路由。
    // 同通道切换走 vpn_switch_profile，不需要重建隧道。
    // 连接是另一个窗口开的（开发版 / 安装包同时开着）时也拒绝，并把话说明白。
    if let Ok(runtime) = state.0.lock() {
        if session_is_active(&runtime.session) {
            return Err(match session_owner_view(&runtime.session) {
                Some(owner) if !owner.mine => format!(
                    "VPN 正由「{}」连接，请到那个窗口断开后再连（这个窗口只能看状态）",
                    owner.name
                ),
                _ => "已有活动连接，请先断开当前连接".to_string(),
            });
        }
    }
    // 兜底策略由前端从所选规则集透传，缺省或空白时退回直连
    let default_policy = default_policy
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "DIRECT".to_string());
    // 代理模式决定 worker 怎么布线；规则表始终随请求全量下发：全局/直连模式下
    // worker 不拿它们参与判定，但运行期切回规则模式时只能靠这份快照（切模式只写
    // `mode` 文件，不会重新下发规则）。兜底走向由前端固定为直连。
    let plan = resolve_proxy_plan(&profile.proxy_mode, rules, default_policy)?;
    let (rules, default_policy) = (plan.rules.clone(), plan.default_policy.clone());
    // 1. 选连接器
    let candidates = vpn_detect_connectors(app.clone(), custom_openconnect.clone());
    let picked = platform::pick_connector(&candidates, profile.connector).ok_or_else(|| {
        "没有可用的连接器：没找到 openconnect。请到 VPN 页查看安装引导。".to_string()
    })?;
    let connector = picked.clone();

    // 2. 取密码（password 已是明文，落盘保护由整块配置的 SM4 信封承担）
    // 旧字段级密文若迁移失败会保留 password_encrypted=true，此时绝不能把密文当密码发出去
    if profile.password_encrypted {
        return Err("该配置的旧密码尚未完成迁移，请在 VPN 配置页重新填写密码".to_string());
    }
    let password = profile.password.clone();
    if password.is_empty() {
        return Err("这个配置还没有保存密码，请先在配置里填写密码".to_string());
    }

    // 3. 规则已经在 resolve_proxy_plan 里整理：只保留启用项；规则始终随请求
    // 全量下发，全局/直连模式只是不参与判定，运行期切回规则模式无需重连。

    // 规则只在规则模式下编译校验：全局/直连用不到规则，不该因为它们不合法连不上。
    // 规则模式下这是 fail-closed —— 宁可连接失败，也不放行一份语义错误的规则集。
    if plan.mode == ProxyMode::Rule {
        validate_rule_set(&rules, &default_policy)?;
    }

    // 「有没有空闲 worker 可复用」必须在 `prepare()` **之前**问：
    // prepare 一写新的 `run.id`，空闲 worker 200ms 内就会接手，之后再问只会得到「没有」。
    // 判定要读 worker.info、查进程表、看 worker.idle，全部放在锁外做。
    let exe = std::env::current_exe().map_err(|e| format!("取当前程序路径失败: {}", e))?;
    let idle_before = {
        let probe = {
            let runtime = state.0.lock().map_err(|_| "内部状态锁定失败".to_string())?;
            runtime.session.clone()
        };
        !elevate::is_elevated() && idle_worker_reusable(&probe, &exe)
    };

    // 先落盘连接请求。持锁的部分只做文件操作，绝不跨过提权那一步。
    let session = {
        let mut runtime = state.0.lock().map_err(|_| "内部状态锁定失败".to_string())?;
        // 启动时如果退到了临时目录，这里再探一次：用户目录当时可能只是被
        // 杀毒/沙箱临时锁住，现在又好了。能探到就切回去，不必让用户重启。
        if let Ok(dir) = session_dir(&app) {
            if dir != runtime.session.dir {
                runtime.session = VpnSession::new(dir);
            }
        }
        let session = runtime.session.clone();
        session
            .prepare()
            .map_err(|err| format!("{}{}", err, session_dir_diagnosis()))?;
        runtime.log_cursor = LogCursor::default();
        runtime.last_status = None;
        runtime.policy_profile_id = Some(profile.id.clone());
        session
    };

    let request = VpnRequest {
        profile_id: profile.id.clone(),
        profile_name: profile.name.clone(),
        server: profile.server.clone(),
        username: profile.username.clone(),
        password,
        protocol: profile.protocol.clone(),
        connector: profile.connector,
        connector_path: connector.path.clone(),
        proxy_mode: plan.mode.as_str().to_string(),
        conn_identity: conn_identity(&profile),
        rules: rules.clone(),
        default_policy: default_policy.clone(),
        extra_args: profile.extra_args.clone(),
        script_path: String::new(), // worker 生成脚本后回填
        hook_exe: exe.to_string_lossy().to_string(),
        created_at: crate::util::time::now_local_rfc3339(),
    };
    session.write_request(&request)?;
    // 把主进程 PID 也落盘：worker 每个循环都会看它，界面进程被任务管理器强杀时
    // 立刻就能发现并收掉隧道，不用等心跳文件过期；心跳文件继续作为兜底。
    session.write_gui_pid(std::process::id())?;
    // 记下归属：只有本实例能断开 / 改规则。别的实例看得到状态，但按不动按钮 ——
    // 否则关掉开发版就会把安装包正在用的隧道一起拆了（现场 Windows / macOS 都有）。
    session.write_owner(&crate::vpn::session::SessionOwner {
        pid: std::process::id(),
        name: crate::app_display_name(),
    })?;

    // 接下来可能弹出 UAC 并等用户点确认，这一步必须放开锁：
    // 否则状态轮询线程会被一起卡住，界面看上去就像死了。
    //
    // 这条日志先于任何提权动作落盘：如果 worker 根本没起来（现场 11:02 的
    // worker.log 只有心跳行），至少要能证明主进程确实请求过启动、以及失败在哪。
    session.append_log(&format!(
        "[启动] 正在请求启动 worker：管理员={}，程序={}，会话目录={}",
        elevate::is_elevated(),
        exe.display(),
        session.dir.display()
    ));
    // 先看能不能复用已经在跑的空闲 worker：macOS 上这能省掉一次管理员密码。
    // `idle_before` 是在 `prepare()` 之前问的（那时才问得出真相），这里直接用它。
    let mut reused = false;
    if idle_before {
        reused = wait_worker_picked_up(&session, Duration::from_secs(5));
        if !reused {
            // 同一个程序却没能接手：让它退出再重新提权，绝不留下两个 root worker
            // 抢同一份 request.json（那会一个连接两个隧道）。
            session.append_log("[启动] 空闲 worker 没接手这次请求，先让它退出再重新提权");
            session.request_worker_retire();
            std::thread::sleep(Duration::from_millis(600));
        }
    }
    if reused {
        session.append_log(
            "[启动] 复用已在运行的提权 worker：本次不再弹出管理员授权框",
        );
    }

    let elevation = if reused {
        "复用已运行的 worker（未重新提权）".to_string()
    } else if elevate::is_elevated() {
        match spawn_worker_directly(&exe, &session) {
            Ok(()) => "直接启动（当前已是管理员）".to_string(),
            Err(e) => {
                session.append_log(&format!("[启动] 直接启动 worker 失败: {}", e));
                // 请求里有明文密码：启动没成功就不能把它留在盘上
                session.scrub_request();
                // 连接没起来就不要继续「持有」它，否则另一个窗口会一直只读
                session.release_owner(std::process::id());
                return Err(e);
            }
        }
    } else {
        // 计划任务的命令行里写死了「exe 路径 + 会话目录」，所以「任务存在」
        // 不等于「任务可用」：便携版/安装版共用同一份 AppData 会话目录时，
        // 旧任务会一直拉起另一个位置的旧版本 worker。两者任一不一致都要重注册。
        //
        // 注意这里**不再单独预注册**：注册本身要过一次 UAC，而下面 start_worker
        // 在任务不可用时会把「注册 + 启动」合并进同一次提权里做完，单独来一遍
        // 只会让换新包后的第一次连接连弹两次 UAC（现场就是被这个坑到，
        // 才变成每次都手点「注册免 UAC 任务」）。
        let recorded = recorded_task_dir(&app);
        let task_usable = elevate::worker_task_exists()
            && elevate::worker_task_matches(&exe, &session.dir, recorded.as_deref());

        if Platform::is_windows(&Platform) && !task_usable {
            session.append_log(
                "[启动] 免 UAC 任务不在当前程序/会话目录上：本次提权启动会顺带注册或刷新它\
                 （只多这一次 UAC，之后连接不再弹框）",
            );
        }
        match elevate::start_worker(&exe, &session, recorded.as_deref()) {
            Ok(method) => {
                // 任务确实修好了才记目录：记早了会让面板显示「已注册」却仍然弹 UAC
                if Platform::is_windows(&Platform)
                    && elevate::worker_task_matches(&exe, &session.dir, None)
                {
                    remember_task_dir(&app, &session.dir);
                }
                session.append_log(&format!("[启动] worker 启动请求已返回：{}", method));
                method
            }
            Err(e) => {
                session.append_log(&format!("[启动] worker 启动失败: {}", e));
                // 用户拒绝 UAC / 计划任务拉不起来时，worker 不会来擦这份请求
                session.scrub_request();
                // 同上：没连上就释放归属，免得另一个窗口被永久置灰
                session.release_owner(std::process::id());
                return Err(e);
            }
        }
    };

    if let Ok(mut runtime) = state.0.lock() {
        runtime.elevation = elevation.clone();
    }

    // 心跳线程：worker 靠这个文件判断主进程是否还活着。
    // 主进程被强杀时没人来请求停止，worker 会在心跳过期后自己走正常收尾流程。
    {
        let heartbeat = session.clone();
        std::thread::spawn(move || {
            heartbeat.append_log("[心跳] 开始为 worker 续命");
            let started = Instant::now();
            let mut failures = 0u32;
            // 是否见过 worker 真正进入活动阶段。
            // worker 启动时先落盘的那份状态可能还是默认的 Disconnected（例如
            // 采集网络快照那一步），心跳如果把这当成「会话结束」就会提前停止续命，
            // worker 随后误判主进程死亡、把刚建好的隧道收掉。见下方判定。
            let mut seen_active = false;
            loop {
                if let Err(err) = heartbeat.touch_alive() {
                    // 一次写失败绝不能当成「主进程死了」：真机现场出现过隧道刚
                    // CSTP connected、两秒后就被 worker 判成心跳停止而掐掉的情况，
                    // 而主进程其实好好的——这个文件每 2s 被重写一次，杀软扫描、
                    // 磁盘瞬时占用都会让某一次写失败。
                    failures += 1;
                    if failures == 1 || failures.is_multiple_of(15) {
                        heartbeat.append_log(&format!(
                            "[心跳] 第 {} 次刷新失败，继续重试: {}",
                            failures, err
                        ));
                    }
                    if failures >= 30 {
                        // 连续一分钟都写不进去，认输：让 worker 的兜底生效
                        heartbeat.append_log("[心跳] 连续刷新失败，停止续命");
                        break;
                    }
                } else {
                    failures = 0;
                }
                std::thread::sleep(Duration::from_secs(2));
                match heartbeat.read_status() {
                    Some(status) => {
                        if heartbeat_should_stop(seen_active, status.phase) {
                            heartbeat.append_log("[心跳] 会话已结束，停止续命");
                            break;
                        }
                        if !matches!(status.phase, VpnPhase::Disconnected | VpnPhase::Failed) {
                            seen_active = true;
                        }
                    }
                    // 启动阶段可能还读不到状态；超过两分钟仍读不到就放弃
                    None if started.elapsed() > Duration::from_secs(120) => {
                        heartbeat.append_log("[心跳] 两分钟读不到状态，停止续命");
                        break;
                    }
                    None => {}
                }
            }
        });
    }

    Ok(ConnectResult {
        connector_name: connector.name,
        connector_path: connector.path,
        elevation,
    })
}

/// 心跳线程是否该停止续命。
///
/// `Failed` 一定是本次会话的终点；`Disconnected` 则必须等 worker 真正进入过
/// 活动阶段（准备中/连接中/配路由/已连接）才算数——否则启动早期那份默认状态
/// 就会把心跳线程骗停，worker 再因为心跳过期拆掉隧道。这正是现场
/// 「CSTP connected 之后几秒断开」的一类成因。
fn heartbeat_should_stop(seen_active: bool, phase: VpnPhase) -> bool {
    match phase {
        VpnPhase::Failed => true,
        VpnPhase::Disconnected => seen_active,
        _ => false,
    }
}

/// 当前进程已是管理员时，直接起 worker，省掉一次多余的系统授权
fn spawn_worker_directly(exe: &std::path::Path, session: &VpnSession) -> Result<(), String> {
    use std::process::{Command, Stdio};

    let mut command = Command::new(exe);
    command
        .arg("--vpn-worker")
        .arg(&session.dir)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(crate::vpn::connector::CREATE_NO_WINDOW);
    }
    command
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("启动 worker 失败: {}", e))
}

/// 同样必须是 async：这里要等 worker 收尾（最长 20s），同步执行会卡住界面。
#[tauri::command]
pub async fn vpn_disconnect(app: AppHandle, state: State<'_, VpnState>) -> Result<String, String> {
    let (session, _) = {
        let mut runtime = state.0.lock().map_err(|_| "内部状态锁定失败".to_string())?;
        runtime.policy_profile_id = None;
        (runtime.session.clone(), ())
    };
    // 这条连接是别的窗口开的：不给断。真正的归属在 owner.json 里，界面上的按钮
    // 只是提前置灰，用户绕过界面（快捷面板 / 旧版本前端）也断不掉。
    ensure_can_control(&session)?;

    let status = session.read_status().unwrap_or_default();
    // 不能只看 status：连接刚起步时 `prepare()` 刚清过 status.json，worker 还没写
    // 第一份，此时显示的是默认 Disconnected。若据此当成「未连接」直接返回，这次
    // 断开请求就丢了，worker 会继续把隧道建起来（界面随后又跳回「已连接」）。
    // request.json 还在（且没被 scrub）就说明这次会话正在起步/进行中。
    let pending_request = session.request_path().exists();
    if status.phase == VpnPhase::Disconnected && !pending_request {
        return Ok("当前未连接".to_string());
    }

    elevate::stop_worker(&session);
    // 事件统一发快照形状：前端监听器按 VpnSnapshotPayload 解析
    app.emit(
        EVENT_STATUS,
        VpnSnapshotPayload {
            status: VpnStatus {
                phase: VpnPhase::Disconnecting,
                message: "正在断开并还原路由".to_string(),
                ..status
            },
            elevation: String::new(),
            policy_profile_id: String::new(),
            owner: session_owner_view(&session),
        },
    )
    .ok();

    // 等 worker 自己收尾，超时就标记为已断开，避免界面卡在「断开中」
    let started = Instant::now();
    // 进到这个分支时到底有没有 worker，只有 status 知道；它还是默认的 Disconnected
    // 且 pid 为 0 就说明「不确定」。stop.flag 已经写了（晚到的 worker 会立刻收尾），
    // 这种不确定状态只等 5s，别让「其实没连」也卡满 20s 再报超时。
    let mut saw_worker = status.pid != 0 || status.phase != VpnPhase::Disconnected;
    let deadline = started + Duration::from_secs(20);
    while Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(300));
        if let Some(latest) = session.read_status() {
            if latest.phase == VpnPhase::Disconnected || latest.phase == VpnPhase::Failed {
                return Ok(latest.message);
            }
            saw_worker = true;
            // worker 进程已经没了却还没写终态，说明是被强杀
            if latest.pid != 0 && !is_process_alive(latest.pid) {
                let mut final_status = latest;
                final_status.phase = VpnPhase::Disconnected;
                final_status.message = "worker 已退出，已断开".to_string();
                final_status.routes.clear();
                let _ = session.write_status(&final_status);
                return Ok(final_status.message);
            }
        }
        if !saw_worker && started.elapsed() > Duration::from_secs(5) {
            return Ok("当前未连接".to_string());
        }
    }

    Err("断开超时，请检查日志；若网络异常可尝试重新连接一次".to_string())
}

/// 进程是否还活着（用于判断 worker 是否被强杀）
fn is_process_alive(pid: u32) -> bool {
    if pid == 0 {
        return false;
    }
    #[cfg(target_os = "windows")]
    {
        let (text, _) = crate::process::run_with_timeout(
            std::path::Path::new("tasklist.exe"),
            &["/FI", &format!("PID eq {}", pid), "/NH"],
            // 退出流程会轮询这个检查；15 秒的超时会让“退出”看起来卡死。
            // tasklist 正常是毫秒级，3 秒足够；超时就当作不可判定，不再
            // 无限期拖住退出（主进程仍有托盘退出的看门狗兜底）。
            Duration::from_secs(3),
        );
        text.contains(&pid.to_string())
    }
    #[cfg(target_os = "macos")]
    {
        // macOS 没有 /proc，必须真的去问一下进程表。
        // `ps -p <pid> -o pid=` 命中时退出码为 0 并打印 pid，找不到时非 0 且无输出。
        let (text, ok) = crate::process::run_with_timeout(
            std::path::Path::new("/bin/ps"),
            &["-p", &pid.to_string(), "-o", "pid="],
            Duration::from_secs(5),
        );
        ok && text.contains(&pid.to_string())
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        std::path::Path::new(&format!("/proc/{}", pid)).exists()
    }
}

// ============================== 状态与日志 ==============================

#[derive(serde::Serialize, Clone)]
pub struct VpnSnapshotPayload {
    pub status: VpnStatus,
    pub elevation: String,
    /// 运行期「当前生效配置」；为空时以 status.profile_id 为准
    pub policy_profile_id: String,
    /// 这条连接归谁；`Some` 且 `mine == false` 时界面只读
    pub owner: Option<SessionOwnerView>,
}

/// 把「上次连接的主进程已经不在」的状态改判成未连接，交给界面之前处理。
///
/// worker 被强杀、开发版自动重启、整机重启之后，`status.json` 会停在上一次的
/// 「已连接」上。界面照抄这份状态就是「显示已连接、实际没连、按钮还按不动」，
/// 用户唯一能做的操作是去删会话文件。判定依据是 `owner.json` 里那个**主进程**
/// 的 pid：它和我们同一个用户、同一个完整性级别，存活判断可靠；而 `status.pid`
/// 是提权 worker，从低完整性的开发版里 `tasklist` 看不到它，拿它判活会把正在
/// 建立的隧道误判成断线（现场踩过）。
fn status_after_liveness(session: &VpnSession) -> VpnStatus {
    let status = session.read_status().unwrap_or_default();
    normalize_stale_status(
        status,
        session.read_owner(),
        std::process::id(),
        is_process_alive,
    )
}

/// [`status_after_liveness`] 的纯判定版本：归属与存活判断都注入，单测不碰进程表。
///
/// - 连接记录里的主进程还活着（或者就是我们自己）：`status.json` 可信；
/// - 记录里的主进程没了：上一次连接的残留，改判成未连接；
/// - 没有归属记录：不动。过渡态（`preparing` / `elevating`）也可能还没写 owner，
///   这种情况宁可显示「连接中」，也不能把正在进行的连接判成断线。
fn normalize_stale_status(
    status: VpnStatus,
    owner: Option<crate::vpn::session::SessionOwner>,
    mine: u32,
    alive: impl Fn(u32) -> bool,
) -> VpnStatus {
    if matches!(status.phase, VpnPhase::Disconnected | VpnPhase::Failed) {
        return status;
    }
    let stale = match owner {
        Some(owner) => owner.pid != mine && !alive(owner.pid),
        None => false,
    };
    if !stale {
        return status;
    }
    VpnStatus {
        phase: VpnPhase::Disconnected,
        message: "上次连接已中断（后台进程不在了），可以直接重新连接".to_string(),
        routes: Vec::new(),
        warnings: Vec::new(),
        ..status
    }
}

#[tauri::command]
pub fn vpn_get_snapshot(state: State<'_, VpnState>) -> VpnSnapshotPayload {
    let runtime = match state.0.lock() {
        Ok(runtime) => runtime,
        Err(_) => {
            return VpnSnapshotPayload {
                status: VpnStatus::default(),
                elevation: String::new(),
                policy_profile_id: String::new(),
                owner: None,
            }
        }
    };
    let status = status_after_liveness(&runtime.session);
    let policy_profile_id = runtime
        .policy_profile_id
        .clone()
        .unwrap_or_else(|| status.profile_id.clone());
    VpnSnapshotPayload {
        status,
        elevation: runtime.elevation.clone(),
        policy_profile_id,
        owner: session_owner_view(&runtime.session),
    }
}

/// 已经有一个空闲的提权 worker 在等活干吗。
///
/// macOS 每次重新 `osascript` 提权都要输一遍管理员密码。worker 在两次连接之间会
/// 保持存活（见 `worker::wait_for_next_session`），主进程这时只要把新的 request.json
/// 写进去就会自动开始，完全不用再提权。
///
/// 三道校验缺一不可：pid 还活着、记下的程序路径和本次要跑的是同一个文件
/// （开发版与安装版共用会话目录，绝不能互相复用）、且不是「已经退出但 pid 被复用」。
fn idle_worker_reusable(session: &VpnSession, exe: &std::path::Path) -> bool {
    let Some((pid, stamp, worker_exe)) = session.read_worker_info() else {
        return false;
    };
    if !is_process_alive(pid) {
        return false;
    }
    // 只有正在空闲等请求的 worker 才能复用。这里**不能**拿 `status.json` 的 worker pid
    // 去对：新连接开始前 `prepare()` 会先删掉那份文件，判定到这里几乎必然读不到，
    // 于是复用永远失败、每次连接都另起一个 root worker，和空闲的那个抢同一份请求。
    if !session.is_idle() {
        return false;
    }
    if !crate::vpn::worker::same_program(std::path::Path::new(&worker_exe), exe) {
        return false;
    }
    // 自动更新后 exe 路径不变、内容变了：修改时间对不上就不要复用，
    // 否则新版本会接着用旧版本还在内存里的 worker。
    let current = std::fs::metadata(exe)
        .and_then(|meta| meta.modified())
        .ok()
        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|elapsed| elapsed.as_secs())
        .unwrap_or(0);
    stamp == current
}

/// 等空闲 worker 真正接手这次请求（阶段离开「未连接」）。
///
/// 复用是「写文件 + 另一个进程轮询」的异步过程，没有返回值可等。这里给 5 秒窗口：
/// 接不上就退回原来的「重新提权」路径，宁可多输一次密码，也不能卡着连不上。
fn wait_worker_picked_up(session: &VpnSession, timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        let status = session.read_status().unwrap_or_default();
        if !matches!(status.phase, VpnPhase::Disconnected) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    false
}

/// 两次「自动重拨」之间至少隔这么久。
///
/// 换网时 DHCP 拿地址、隧道重建会让流程本身持续几秒，期间再有事件很容易叠成
/// 连续重拨。15 秒足够熬过一次换网，又不会耽误用户真的换第二张网。
const AUTO_REDIAL_MIN_GAP: Duration = Duration::from_secs(15);

/// 上一次自动重拨的时间（Unix 毫秒），用于节流。
static LAST_AUTO_REDIAL_MS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

fn unix_millis_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis() as u64)
        .unwrap_or(0)
}

/// 网络真的变了（`netwatch` 发来的通知）：连着的 VPN 自动重新拨号。
///
/// 这里是「自动接收通知」的落点。判定顺序很重要：
/// 1. **没网就不动**——拨了也必然失败，还会把状态刷成「连接中」误导用户；
///    等网络恢复后会有下一次通知，那时再拨。
/// 2. 只有**已连接**才重拨：正在连接 / 已断开时，各自有别的入口在管。
/// 3. 节流：`AUTO_REDIAL_MIN_GAP` 内不重复拨。
///
/// 重拨走 `restart.flag`（worker 在原地重连），不重新提权，所以不会弹密码框。
pub fn on_network_changed(app: &AppHandle, state: &crate::netwatch::NetworkState) {
    let Some(vpn_state) = app.try_state::<VpnState>() else {
        return;
    };
    let session = match vpn_state.0.lock() {
        Ok(runtime) => runtime.session.clone(),
        Err(_) => return,
    };

    if !state.online {
        // 断网：什么都不做。日志留一行，免得事后看到「已连接」却不通时无从下手。
        session.append_log(&format!(
            "[网络] 物理出口已断开（{}），等待网络恢复后再重拨",
            if state.interface.is_empty() {
                "无默认网关"
            } else {
                &state.interface
            }
        ));
        return;
    }

    if status_after_liveness(&session).phase != VpnPhase::Connected {
        return;
    }

    let now = unix_millis_now();
    let last = LAST_AUTO_REDIAL_MS.load(std::sync::atomic::Ordering::Relaxed);
    if now.saturating_sub(last) < AUTO_REDIAL_MIN_GAP.as_millis() as u64 {
        session.append_log("[网络] 刚重拨过，这次变化先跳过（节流 15 秒）");
        return;
    }
    LAST_AUTO_REDIAL_MS.store(now, std::sync::atomic::Ordering::Relaxed);

    session.append_log(&format!(
        "[网络] 出口变化（{} via {}）→ 自动重新拨号",
        if state.interface.is_empty() {
            "未知网卡"
        } else {
            &state.interface
        },
        state.gateway
    ));
    if let Err(err) = session.request_restart() {
        session.append_log(&format!("[网络] 自动重拨请求写入失败：{err}"));
    }
}

/// 让 worker 在同一个提权进程里重新拨号（不重新拉起 worker，也就不会二次要密码）。
///
/// 「检查网络」判定需要重拨时调它；比「断开 + 连接」少一次提权，状态也不闪成断开。
#[tauri::command]
pub fn vpn_request_reconnect(state: State<'_, VpnState>) -> Result<(), String> {
    let session = {
        let runtime = state.0.lock().map_err(|_| "内部状态锁定失败".to_string())?;
        runtime.session.clone()
    };
    ensure_can_control(&session)?;
    if status_after_liveness(&session).phase != VpnPhase::Connected {
        return Err("VPN 未连接，无法重新拨号".to_string());
    }
    session.request_restart()
}

/// 「检查网络」的结果（见 docs/superpowers/specs/2026-11-29-vpn-manual-network-check-design.md）
#[derive(serde::Serialize)]
pub struct NetworkCheck {
    /// 出口是否相对连接时的基线变了；没有连接基线时恒为 `false`，
    /// 要区分「没变」和「没比对」得看 `before` 是否为空。
    pub changed: bool,
    /// 探活结果：`Some(true)` 通、`Some(false)` 不通。
    /// `None` 表示没探成：网络已变化（按约定不探），或探活结果未知（服务器地址
    /// 为空、地址非法、解析失败 / 超时）。读不到连接参数会直接报错，不落到这里。
    pub healthy: Option<bool>,
    /// 是否需要重新拨号
    pub should_redial: bool,
    /// 给日志的一句话（界面按 changed / healthy 自己挑文案）
    pub reason: String,
    /// 连接时的基线出口
    pub before: Option<NetworkSnapshot>,
    /// 当前出口
    pub after: NetworkSnapshot,
}

/// 探活超时：VPN 服务器在同一网络内，2 秒足够区分「通」和「链路已死」。
const NETWORK_PROBE_TIMEOUT: Duration = Duration::from_secs(2);

/// 检查当前网络相对连接时是否变化、隧道是否还活着。
///
/// 必须 async：采集默认出口在 Windows 上要起一次 PowerShell（1~2 秒），探活最长
/// 2 秒；同步命令跑在主线程上，这期间窗口事件、托盘、IPC 全停。
/// 只做判定（外加在出口变化时清掉 `dtls.state`，让下次重拨重新尝试 DTLS），重拨由
/// 前端用 `vpn_disconnect` + `vpn_connect` 完成：那条路径的状态流转、提示、失败处理
/// 都已经测过，没必要在这里再走一遍 worker 的生命周期。
#[tauri::command(async)]
pub fn vpn_check_network(state: State<'_, VpnState>) -> Result<NetworkCheck, String> {
    let session = {
        let runtime = state.0.lock().map_err(|_| "内部状态锁定失败".to_string())?;
        runtime.session.clone()
    };
    // 锁外再读：归属判断会跑 ps / tasklist（秒级），request.json 是磁盘 IO，
    // 都不该占着内部状态的锁。
    // 这个命令会改共享状态（出口变化时清 `dtls.state`），和断开 / 改规则一样先过归属
    // 判断：只读窗口不能清掉正在连接那台的 DTLS 记录。
    ensure_can_control(&session)?;
    let status = status_after_liveness(&session);
    if status.phase != VpnPhase::Connected {
        return Err("VPN 未连接，没有可比对的基线".to_string());
    }
    // 已连接却读不出连接参数时不能当成「缺少服务端地址」继续跑：那会静默得出
    // 「不重拨、隧道正常」的结论，把真正的原因（文件缺失 / JSON 损坏）藏起来。
    let server = session
        .read_request()
        .map_err(|e| format!("读取连接参数失败：{e}"))?
        .server;

    let after = netcheck::current_exit();
    let before = status.snapshot.clone();
    let changed = before
        .as_ref()
        .map(|baseline| netcheck::baseline_changed(baseline, &after))
        .unwrap_or(false);

    // 出口变了就不再探活，也不再为了「新网络也许放行 UDP」去试探一次 DTLS。
    //
    // 原来的做法是换网时清掉 `dtls.state`，让重拨重新尝试 DTLS。代价是：新网络同样
    // 拦 UDP 时（很常见），openconnect 要等满握手超时才配置隧道——实测 12.2 秒。
    // 用户点「检查网络」的时候要的是立刻恢复，不是一次 UDP 探测。
    //
    // 因此这里**保留**记录，重拨直接带 `--no-dtls`。记录不是永久的：
    // - 超过 24 小时 TTL 自动失效（`parse_dtls_state`）；
    // - 某次连接既没跳过 DTLS 也没被拖慢时，worker 会自己清掉它。
    // 代价是这段时间继续走 HTTPS、少一点吞吐，不影响可用性。

    // 网络变了就不必再探活：结论已经是「要重拨」，多一次连接只会拖慢响应。
    //
    // 探活优先走隧道：对 VPN DNS 发一条查询（它的 /32 装在隧道里）。只探服务器端口
    // 是不够的——服务器从物理网络永远连得上，合盖唤醒 / 同名 AP / 服务端踢线时
    // 隧道已经半死，TCP 探活照样通，于是「判正常、不重拨」，正好漏掉最该重拨的场景。
    let mut detail = String::new();
    let probe_outcome = if changed {
        None
    } else if status.applied_mode == "direct" {
        detail = "直连模式，不做隧道探活".to_string();
        None
    } else if let Some(dns) = status.dns.first() {
        let outcome = netcheck::probe_tunnel_dns(dns, NETWORK_PROBE_TIMEOUT);
        if outcome != netcheck::ProbeOutcome::Reachable {
            detail = format!("隧道内 DNS {dns} 无应答");
        }
        Some(outcome)
    } else {
        // 没有 VPN DNS（服务端没下发）：退回探服务器端口，聊胜于无。
        let report = netcheck::probe_server(&server, NETWORK_PROBE_TIMEOUT);
        detail = report.detail;
        Some(report.outcome)
    };
    let (should_redial, reason) = netcheck::decide(changed, probe_outcome);
    // 没有基线就是根本没比对过，不能说成「网络未变化」。但探活失败要重拨时，
    // decide 的结论和原因也必须留在日志里，不能被这句覆盖掉。
    let mut reason = if before.is_none() {
        if should_redial {
            format!("没有连接时的网络基线，跳过比对；{reason}")
        } else {
            "没有连接时的网络基线，跳过比对，仅探活".to_string()
        }
    } else if changed {
        // 出口变化同时清掉了 DTLS 记录，日志要说清「下次重拨会重新试 UDP」。
        format!("{reason}；下次重拨会重新尝试 DTLS")
    } else {
        reason.to_string()
    };
    // 探活的失败原因（隧道内无应答 / 解析超时 / 连接被拒 / 地址非法）要进日志，
    // 否则现场只看到一句「隧道探活失败」，不知道该查 DNS 还是查服务器。
    // `decide` 的文案本身带括号，这里用分号拼接，避免出现嵌套括号。
    if !detail.is_empty() {
        reason.push('；');
        reason.push_str(&detail);
    }
    // 判定结果写进 worker.log：出问题时用户往往会「断开再连」，
    // 那次连接会把日志轮转成 worker.prev.log，但至少这次判定留在了历史里。
    session.append_log(&format!(
        "[检查网络] {}（出口 {} via {}，拨号={}）",
        reason,
        after.default_if_alias,
        after.default_gateway,
        if should_redial { "是" } else { "否" }
    ));
    Ok(NetworkCheck {
        changed,
        // 未知（Unresolved）不能压成「不通」：界面会据此报隧道挂了。
        healthy: probe_outcome.and_then(|outcome| match outcome {
            netcheck::ProbeOutcome::Reachable => Some(true),
            netcheck::ProbeOutcome::Unreachable => Some(false),
            netcheck::ProbeOutcome::Unresolved => None,
        }),
        should_redial,
        reason,
        before,
        after,
    })
}

/// 前端刚打开 VPN 页时，把已有的日志尾巴一次性拉回来
#[tauri::command]
pub fn vpn_read_logs(state: State<'_, VpnState>, max_lines: Option<usize>) -> Vec<String> {
    match state.0.lock() {
        Ok(runtime) => runtime.session.read_log_tail(max_lines.unwrap_or(500)),
        Err(_) => Vec::new(),
    }
}

#[tauri::command]
pub fn vpn_open_session_dir(app: AppHandle) -> Result<(), String> {
    let dir = session_dir(&app)?;
    if !dir.exists() {
        std::fs::create_dir_all(&dir).map_err(|e| format!("创建目录失败: {}", e))?;
    }
    crate::commands::open_dir(dir.to_string_lossy().to_string()).map(|_| ())
}

/// 会话目录的实际位置与来源。
///
/// 界面用来说明日志到底写在哪儿 —— 一旦发生回退（Roaming 不可写时退到本地数据
/// 目录或临时目录），用户按默认路径是找不到日志的，必须明确告知。
#[tauri::command]
pub fn vpn_session_dir_info(app: AppHandle) -> Result<SessionDirInfo, String> {
    let dir = session_dir(&app)?;
    let origin = session_dir_origin();
    Ok(SessionDirInfo {
        path: dir.to_string_lossy().to_string(),
        fallback: origin != "应用数据目录",
        origin,
    })
}

#[tauri::command]
pub fn vpn_clear_logs(state: State<'_, VpnState>) -> Result<(), String> {
    let runtime = state.0.lock().map_err(|_| "内部状态锁定失败".to_string())?;
    let path = runtime.session.log_path();
    let _ = std::fs::remove_file(&path);
    Ok(())
}

// ============================== 状态轮询 ==============================

/// 后台轮询会话目录，把状态与新增日志推给前端。
///
/// 之所以用轮询而不是管道：提权 worker 无法把输出回传给父进程，
/// 只能靠共用的状态文件。
pub fn start_status_poller(app: AppHandle) {
    std::thread::spawn(move || {
        let mut cursor = LogCursor::default();
        let mut last_status_json = String::new();
        // 上一次已经比对过的状态：通知只在「跃迁」那一拍发，避免每轮写盘都弹一次
        let mut notified = notify::Snapshot::default();
        let mut notified_ready = false;

        loop {
            std::thread::sleep(POLL_INTERVAL);

            let state = match app.try_state::<VpnState>() {
                Some(state) => state,
                // 应用正在退出
                None => return,
            };

            let (status, elevation, lines, policy_owner, session) = {
                let runtime = match state.0.lock() {
                    Ok(runtime) => runtime,
                    Err(_) => continue,
                };
                let (lines, next_cursor) = runtime.session.read_log(&cursor);
                cursor = next_cursor;
                (
                    runtime.session.read_status(),
                    runtime.elevation.clone(),
                    lines,
                    runtime.policy_profile_id.clone(),
                    runtime.session.clone(),
                )
            };

            if let Some(status) = status {
                let policy_profile_id =
                    policy_owner.unwrap_or_else(|| status.profile_id.clone());
                let owner = session_owner_view(&session);
                // 归属变化（另一个窗口连上 / 断开）也要推给界面，否则按钮状态会停在旧值
                let owner_key = owner
                    .as_ref()
                    .map(|view| format!("{}:{}", view.pid, view.mine))
                    .unwrap_or_default();
                let json = format!(
                    "{}|{}",
                    serde_json::to_string(&status).unwrap_or_default(),
                    owner_key
                );
                if json != last_status_json {
                    last_status_json = json;
                    let _ = app.emit(
                        EVENT_STATUS,
                        VpnSnapshotPayload {
                            status: status.clone(),
                            elevation: elevation.clone(),
                            policy_profile_id: policy_profile_id.clone(),
                            owner,
                        },
                    );
                }

                // 系统通知由主进程发，而不是等 webview 回调：窗口收进托盘、webview
                // 被销毁时也要能提示；同时避免前端两处状态同时到达时重复弹。
                let current = notify::Snapshot::new(
                    status.phase.as_str(),
                    status.applied_mode.as_str(),
                    status.ready,
                );
                if notified_ready {
                    for trigger in notify::triggers(&notified, &current) {
                        let (title, body) = match trigger {
                            notify::Trigger::Connected => (
                                "VPN 已连接",
                                format!("{} 已生效{}", status.profile_name, ip_suffix(&status.vpn_ip)),
                            ),
                            notify::Trigger::Disconnected => (
                                "VPN 已断开",
                                format!("{} 已断开，分流与路由已还原", status.profile_name),
                            ),
                            notify::Trigger::ModeSwitched => (
                                "代理模式已切换",
                                format!(
                                    "当前：{}（{}）",
                                    mode_label(&status.applied_mode),
                                    status.profile_name
                                ),
                            ),
                        };
                        spawn_notify(&session, title, &body);
                    }
                }
                notified = current;
                notified_ready = true;
            }

            if !lines.is_empty() {
                let _ = app.emit(EVENT_LOG, lines);
            }
        }
    });
}

/// 系统通知一律另起线程发，不能占着状态轮询线程或命令线程（起一次 PowerShell
/// 要几百毫秒，占住了界面状态就不动了）。两条平台实现都在 `notify` 里：
/// Windows 走 WinRT toast（发不出去时如实返回错误），macOS 走 `osascript`。
///
/// 失败也要在日志里留一行 —— 现场判断「为什么没弹」全靠它。
fn spawn_notify(session: &VpnSession, title: &str, body: &str) {
    let session = session.clone();
    let title = title.to_string();
    let body = body.to_string();
    std::thread::spawn(move || {
        match notify::notify(&title, &body) {
            Ok(()) => session.append_log(&format!(
                "[通知] 已向系统提交「{}」（是否显示取决于系统通知设置）",
                title
            )),
            Err(err) => session.append_log(&format!(
                "[通知] 系统通知「{}」发送失败：{}",
                title,
                first_line(&err)
            )),
        }
    });
}

/// 错误文本里常有整段 PowerShell 的 CLIXML，日志里只留第一行有用信息
fn first_line(text: &str) -> String {
    text.lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("未知错误")
        .chars()
        .take(200)
        .collect()
}

/// 连接通知里附带的隧道地址；没有地址就什么都不加
fn ip_suffix(vpn_ip: &str) -> String {
    if vpn_ip.trim().is_empty() {
        String::new()
    } else {
        format!("（{}）", vpn_ip.trim())
    }
}

/// `applied_mode` 的中文名
fn mode_label(mode: &str) -> &'static str {
    match mode.trim().to_ascii_lowercase().as_str() {
        "global" => "全局",
        "direct" => "直连",
        _ => "规则",
    }
}

/// 应用退出前请求 worker 停止，避免留下无人回收的路由
pub fn shutdown(app: &AppHandle) {
    if let Ok(session) = session_of(app) {
        // 隧道是另一个窗口开的：这次退出不能碰它，也别删它的控制文件
        if let Err(reason) = ensure_can_control(&session) {
            session.append_log(&format!("[退出] {reason}"));
            return;
        }
        if let Some(status) = session.read_status() {
            // 即使状态已经写成 Disconnected/Failed，只要 worker 进程还活着，
            // 也要发停止请求：它可能还在杀 openconnect、还原路由。
            let worker_alive = status.pid != 0 && is_process_alive(status.pid);
            if worker_alive
                || (status.phase != VpnPhase::Disconnected
                    && status.phase != VpnPhase::Failed)
            {
                elevate::stop_worker(&session);
            }
        }
        // 托盘退出、Cmd+Q、菜单退出都走这里：别把控制文件留给下次
        session.remove_control_files();
    }
}

/// Windows 托盘退出用：等 worker 收尾后再退出主进程。
///
/// 便携包是从解压目录直接运行的，worker 和 openconnect.exe 也在该目录下。
/// 旧逻辑写完 stop.flag 立刻 `app.exit(0)`，用户马上删目录时 worker 还没
/// 杀掉 openconnect，Windows 就会报“文件或文件夹已在另一程序打开”。
/// 这里最多等 `timeout`，让 worker 先杀子进程、还原路由，再退出主程序。
#[cfg(target_os = "windows")]
pub fn shutdown_and_wait(app: &AppHandle, timeout: Duration) {
    let Ok(session) = session_of(app) else {
        return;
    };
    // 隧道是另一个窗口开的：这次退出不能碰它
    if let Err(reason) = ensure_can_control(&session) {
        session.append_log(&format!("[退出] {reason}"));
        return;
    }
    session.append_log("[退出] 收到托盘退出请求，开始收尾");
    let status = session.read_status();
    let pid = status.as_ref().map(|status| status.pid).unwrap_or(0);
    let worker_alive = pid != 0 && is_process_alive(pid);
    let active = status
        .as_ref()
        .map(|status| {
            status.phase != VpnPhase::Disconnected && status.phase != VpnPhase::Failed
        })
        .unwrap_or(false);

    if worker_alive || active {
        session.append_log("[退出] 正在请求 worker 收尾，等待隧道和子进程退出");
        elevate::stop_worker(&session);
    } else {
        session.append_log("[退出] 没有活动 worker，直接退出");
    }

    if worker_alive {
        let deadline = Instant::now() + timeout;
        while Instant::now() < deadline {
            if !is_process_alive(pid) {
                session.append_log("[退出] worker 已退出，主程序准备退出");
                break;
            }
            std::thread::sleep(Duration::from_millis(200));
        }
        if is_process_alive(pid) {
            session.append_log(&format!(
                "[退出] worker 在 {}s 内未退出，主程序仍将退出；若目录被占用，请在任务管理器“详细信息”里结束 ws-workbench.exe / openconnect.exe",
                timeout.as_secs()
            ));
        }
    }

    // 最后再清控制文件：先清 main.alive 会让 worker 提前判定主进程死亡，
    // 但这里本来就是在请求退出，先写 stop、等它收尾更稳。
    session.remove_control_files();
}

/// 安装更新前等 worker 退出的上限。
///
/// worker 正常收尾（杀 openconnect、还原路由和 DNS）通常一两秒；10 秒还没退，
/// 说明它卡在某个 PowerShell / 路由操作上，这时候更该让用户手动处理，
/// 而不是把安装包塞进一个还占着 exe 的环境里。
const UPDATE_STOP_TIMEOUT: Duration = Duration::from_secs(10);

/// 隧道拆完后，等空闲 worker 进程退出的宽限期。
///
/// 空闲 worker 每 200ms 轮询一次退休标记，正常一两百毫秒就走；留 3 秒是给
/// 慢盘 / 杀软扫描的余量。超过就不等了——隧道已经拆完，等进程只会白挡更新。
const UPDATE_WORKER_EXIT_GRACE: Duration = Duration::from_secs(3);

/// 更新安装前让 VPN 收尾：连接中 / 已连接时先请求 worker 断开，并等它退出。
///
/// 不处理的后果：
/// - Windows：worker 和主程序是同一个 exe，安装包替换 `ws-workbench.exe` 时会撞上
///   文件占用；而且 worker 是提权的，安装程序未必收得掉它。
/// - macOS：更新包替换 `.app` 后如果旧 worker 还在跑，新界面显示「未连接」，
///   但隧道和路由还挂在旧进程那边，用户看到的就是「VPN 明明没连却还能访问内网」。
/// - 两边都可能出现：新版本已经装上，旧 worker 还在按旧配置改路由。
///
/// 状态停在 `Disconnected` / `Failed` 时直接放行——pid 可能已被系统复用，
/// 不能因为「看起来还活着」就白等 10 秒。
#[tauri::command]
pub async fn vpn_prepare_update(app: AppHandle) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || prepare_update_for_install(&app))
        .await
        .map_err(|err| format!("等待 VPN 断开失败: {err}"))?
}

fn prepare_update_for_install(app: &AppHandle) -> Result<(), String> {
    let Ok(session) = session_of(app) else {
        return Ok(());
    };
    // 连接是别的窗口开的：更新要替换程序文件，必须先在那边断开，不能替它拆隧道
    if let Err(reason) = ensure_can_control(&session) {
        session.append_log(&format!("[更新] {reason}"));
        return Err(reason);
    }

    if phase_blocks_update(current_phase(&session)) {
        session.append_log("[更新] VPN 尚未断开，安装前先请求 worker 收尾");
        elevate::stop_worker(&session);

        // 判据是「隧道拆完没有」，不是「worker 进程退没退」：
        // macOS 的空闲 worker 为了省掉下次的管理员授权会一直留着（见
        // `worker::run` 的 reuse 分支），拿进程退出来判永远等不到，
        // 现场表现就是「VPN 明明已经断开，更新还报 VPN 未断开」。
        let deadline = Instant::now() + UPDATE_STOP_TIMEOUT;
        while phase_blocks_update(current_phase(&session)) {
            if Instant::now() >= deadline {
                session.append_log("[更新] 隧道 10 秒内没有拆完，取消这次安装");
                return Err(
                    "VPN 未能在 10 秒内断开，已取消更新：请到「代理」页手动断开后再点更新"
                        .to_string(),
                );
            }
            std::thread::sleep(Duration::from_millis(200));
        }
        session.append_log("[更新] VPN 已断开，可以安装更新");
    }

    retire_idle_worker(&session);
    session.remove_control_files();
    Ok(())
}

/// 当前状态阶段；状态文件缺失时按「未连接」处理（和启动时的判断一致）。
fn current_phase(session: &VpnSession) -> VpnPhase {
    session
        .read_status()
        .map(|status| status.phase)
        .unwrap_or(VpnPhase::Disconnected)
}

/// 让空闲 worker 退休，并给它一个有上限的宽限期退出。
///
/// 为什么还要让它退：更新要替换程序文件——Windows 上 worker 是同一个 exe，
/// 不退会占用文件；macOS 上也不该把一个 root 进程留在后台。
/// 但它退不退**不阻塞更新**：隧道在上面已经确认拆完，超时就继续；
/// 万一宽限期内没走，补写一次退休标记，让它下个轮询周期自己结束
/// （主进程随后重启，它看到 GUI pid 变了也会退）。
fn retire_idle_worker(session: &VpnSession) {
    retire_idle_worker_with_grace(session, UPDATE_WORKER_EXIT_GRACE);
}

fn retire_idle_worker_with_grace(session: &VpnSession, grace: Duration) {
    retire_idle_worker_inner(session, grace, is_process_alive);
}

/// 进程存活判断作为参数注入，测试里不用真的起一个常驻 worker
/// （沙箱里 `ps` 有时不可用，直接调 `is_process_alive` 会恒为 false）。
fn retire_idle_worker_inner(session: &VpnSession, grace: Duration, alive: impl Fn(u32) -> bool) {
    let pid = session
        .read_status()
        .map(|status| status.pid)
        .unwrap_or(0);
    // 从没起过 worker，或者进程已经没了：没有要退休的
    if pid == 0 || !alive(pid) {
        return;
    }

    session.request_worker_retire();
    let deadline = Instant::now() + grace;
    while alive(pid) && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(100));
    }
    if alive(pid) {
        session.append_log("[更新] 空闲 worker 未在宽限期内退出，继续安装（隧道已断开）");
    } else {
        session.append_log("[更新] 空闲 worker 已退出");
    }
}

/// 这个阶段是否还需要等 VPN 退出。只有静止态（未连接 / 失败）不用等。
fn phase_blocks_update(phase: VpnPhase) -> bool {
    !matches!(phase, VpnPhase::Disconnected | VpnPhase::Failed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn session_dir_is_shared_between_builds() {
        // 开发版和安装包的 app_data_dir 是同一个：共用会话目录才能互相看见状态，
        // 「谁能断开」靠 owner.json 判定，不靠目录隔离。
        assert_eq!(session_subdir(), "vpn");
    }

    #[test]
    fn only_the_owner_can_close_or_change() {
        let dir = tempfile::tempdir().unwrap();
        let session = VpnSession::new(dir.path().to_path_buf());
        // 从没连过：谁都可以操作
        assert!(check_control(&session, 100, |_| true).is_ok());
        session
            .write_owner(&crate::vpn::session::SessionOwner {
                pid: 200,
                name: "ws-workbench".to_string(),
            })
            .unwrap();
        // 另一个窗口开的、而且它还活着：连接 / 断开 / 改规则全部拒绝
        let err = check_control(&session, 100, |pid| pid == 200).unwrap_err();
        assert!(err.contains("ws-workbench"), "提示里要带上是哪个窗口：{err}");
        assert!(err.contains("只能看状态"), "提示要说清只能看：{err}");
        // 开它的窗口已经没了（崩溃残留）：允许接管收尾
        assert!(check_control(&session, 100, |_| false).is_ok());
        // 自己开的：正常操作
        assert!(check_control(&session, 200, |_| true).is_ok());
        // 归属视图跟着走：本进程开的 mine = true。
        // 不用固定 pid 200 断言视图：它不一定在跑，`session_owner_view` 会按存活过滤。
        session
            .write_owner(&crate::vpn::session::SessionOwner {
                pid: std::process::id(),
                name: "ws-workbench".to_string(),
            })
            .unwrap();
        let view = session_owner_view(&session).expect("本进程还活着，归属视图应当存在");
        assert!(view.mine);
    }

    #[test]
    fn dead_owner_leaves_no_readonly_view() {
        let dir = tempfile::tempdir().unwrap();
        let session = VpnSession::new(dir.path().to_path_buf());
        // 记录里的进程已经不在了（崩溃 / 被强杀 / 开发版自动重启）：界面不该显示
        // 「由另一个窗口连接」，否则按钮永远按不动，而动作本身是放行的。
        session
            .write_owner(&crate::vpn::session::SessionOwner {
                pid: 4_294_967_294,
                name: "ws-workbench".to_string(),
            })
            .unwrap();
        assert!(session_owner_view(&session).is_none());
    }

    #[test]
    fn stale_status_only_when_the_owner_process_is_gone() {
        let some = |pid: u32| crate::vpn::session::SessionOwner {
            pid,
            name: "ws-workbench".to_string(),
        };
        let connecting = VpnStatus {
            phase: VpnPhase::Connecting,
            pid: 8884,
            message: "正在建立隧道".to_string(),
            ..Default::default()
        };
        // 归属进程还活着（另一个窗口正在连）：状态原样交给界面
        let kept =
            normalize_stale_status(connecting.clone(), Some(some(2222)), 1111, |pid| pid == 2222);
        assert_eq!(kept.phase, VpnPhase::Connecting);
        // 归属进程就是自己：同样原样
        let mine = normalize_stale_status(connecting.clone(), Some(some(1111)), 1111, |_| false);
        assert_eq!(mine.phase, VpnPhase::Connecting);
        // 归属进程没了（崩溃 / 开发版自动重启）：不能停在「已连接」
        let dead = VpnStatus {
            phase: VpnPhase::Connected,
            pid: 8884,
            message: "已连接".to_string(),
            warnings: vec!["系统代理…".to_string()],
            ..Default::default()
        };
        let fixed = normalize_stale_status(dead, Some(some(2222)), 1111, |_| false);
        assert_eq!(fixed.phase, VpnPhase::Disconnected);
        assert!(fixed.routes.is_empty(), "残留路由要清掉");
        assert!(fixed.warnings.is_empty(), "旧连接的提示要清掉");
        assert!(fixed.message.contains("重新连接"), "要告诉用户可以直接重连");
        // 没有归属记录：不动。过渡态可能还没写 owner，不能把进行中的连接判成断线
        let preparing = VpnStatus {
            phase: VpnPhase::Preparing,
            pid: 0,
            message: "准备中".to_string(),
            ..Default::default()
        };
        assert_eq!(
            normalize_stale_status(preparing, None, 1111, |_| false).phase,
            VpnPhase::Preparing
        );
        // 本来就是未连接：一个字都不改
        let idle = VpnStatus {
            phase: VpnPhase::Disconnected,
            pid: 0,
            message: "当前未连接".to_string(),
            ..Default::default()
        };
        assert_eq!(
            normalize_stale_status(idle, Some(some(2222)), 1111, |_| false).message,
            "当前未连接"
        );
    }

    #[test]
    fn prepare_clears_the_previous_owner() {
        let dir = tempfile::tempdir().unwrap();
        let session = VpnSession::new(dir.path().to_path_buf());
        session
            .write_owner(&crate::vpn::session::SessionOwner {
                pid: 200,
                name: "ws-workbench-dev".to_string(),
            })
            .unwrap();
        session.prepare().unwrap();
        // 新会话开始前必须清掉旧归属，否则新连接会被当成「别人的」
        assert!(session.read_owner().is_none());
    }

    #[test]
    fn update_waits_only_for_live_phases() {
        // 静止态直接放行：pid 被复用也不能卡更新
        assert!(!phase_blocks_update(VpnPhase::Disconnected));
        assert!(!phase_blocks_update(VpnPhase::Failed));
        // 连接过程中的任何阶段都要先断开
        assert!(phase_blocks_update(VpnPhase::Preparing));
        assert!(phase_blocks_update(VpnPhase::Elevating));
        assert!(phase_blocks_update(VpnPhase::Connecting));
        assert!(phase_blocks_update(VpnPhase::ConfiguringRoutes));
        assert!(phase_blocks_update(VpnPhase::Connected));
        assert!(phase_blocks_update(VpnPhase::Disconnecting));
    }

    #[test]
    fn update_decides_by_tunnel_not_by_worker_process() {
        // 现场 bug：macOS 的 worker 断开后以「空闲」常驻，隧道其实已经拆了，
        // 但更新检查在等进程退出，等满 10 秒后报「VPN 未能在 10 秒内断开」。
        // 判据必须是状态阶段：Disconnected 时不管 worker 进程还活着都要放行。
        let dir = tempfile::tempdir().unwrap();
        let session = VpnSession::new(dir.path().to_path_buf());
        session
            .write_status(&VpnStatus {
                phase: VpnPhase::Disconnected,
                pid: std::process::id(), // 活着的进程（模拟常驻的空闲 worker）
                message: "已断开".to_string(),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(current_phase(&session), VpnPhase::Disconnected);
        assert!(!phase_blocks_update(current_phase(&session)));
    }

    #[test]
    fn missing_status_is_treated_as_disconnected() {
        // 从没跑过 worker：状态文件不存在，不能把更新卡住
        let dir = tempfile::tempdir().unwrap();
        let session = VpnSession::new(dir.path().to_path_buf());
        assert_eq!(current_phase(&session), VpnPhase::Disconnected);
    }

    #[test]
    fn idle_worker_is_asked_to_retire() {
        let dir = tempfile::tempdir().unwrap();
        let session = VpnSession::new(dir.path().to_path_buf());
        session
            .write_status(&VpnStatus {
                phase: VpnPhase::Disconnected,
                pid: 4321,
                ..Default::default()
            })
            .unwrap();
        // 模拟一个「活着且迟迟不退」的空闲 worker：只验证确实请求了退休，
        // 且宽限期到点就放手（不 panic、不无限等）。
        retire_idle_worker_inner(&session, Duration::from_millis(50), |_| true);
        assert!(session.worker_retire_requested());
    }

    #[test]
    fn dead_worker_is_not_retired_twice() {
        let dir = tempfile::tempdir().unwrap();
        let session = VpnSession::new(dir.path().to_path_buf());
        session
            .write_status(&VpnStatus {
                phase: VpnPhase::Disconnected,
                pid: 4321,
                ..Default::default()
            })
            .unwrap();
        retire_idle_worker_inner(&session, Duration::from_millis(50), |_| false);
        assert!(!session.worker_retire_requested());
    }

    #[test]
    fn no_worker_means_no_retire_request() {
        let dir = tempfile::tempdir().unwrap();
        let session = VpnSession::new(dir.path().to_path_buf());
        retire_idle_worker_with_grace(&session, Duration::from_millis(50));
        assert!(!session.worker_retire_requested());
    }

    #[test]
    fn heartbeat_ignores_the_startup_disconnected_status() {
        // worker 一开始写的默认阶段是 Disconnected；心跳线程不能把这一份
        // 当成「会话结束」，否则刚建好的隧道会被误杀。
        assert!(!heartbeat_should_stop(false, VpnPhase::Disconnected));
        // 已经见过活动阶段（连接中/已连接）之后再回到 Disconnected 才是真结束
        assert!(heartbeat_should_stop(true, VpnPhase::Disconnected));
        // 失败一定是终点，哪怕还没见过活动阶段
        assert!(heartbeat_should_stop(false, VpnPhase::Failed));
        assert!(!heartbeat_should_stop(false, VpnPhase::Connecting));
    }

    #[test]
    fn validates_the_live_kinds() {
        assert!(validate_rule_input("DOMAIN", "oa.example.com").is_ok());
        assert!(validate_rule_input("DOMAIN-SUFFIX", "example.com").is_ok());
        assert!(validate_rule_input("IP-CIDR", "10.0.0.0/8").is_ok());
        assert!(validate_rule_input("IP-CIDR", "192.168.6.115").is_ok());
        assert!(validate_rule_input("IP-CIDR", "10.0.0.0/33").is_err());
        assert!(validate_rule_input("IP-CIDR", "0.0.0.0/0").is_err());
        assert!(validate_rule_input("IP-CIDR", "").is_err());
        assert!(validate_rule_input("10.0.0.0/8", "10.0.0.0/8").is_err());
        assert!(validate_rule_input("DOMAIN", "").is_err());
        assert!(validate_rule_input("bogus", "x").is_err());
        // 退役的四种类型必须明确报错，而不是静默通过
        for kind in ["DOMAIN-KEYWORD", "PROCESS-NAME", "DST-PORT", "RULE-SET"] {
            assert!(
                validate_rule_input(kind, "443").is_err(),
                "{} 应该被拒绝",
                kind
            );
        }
    }

    #[test]
    fn ip_rules_are_normalized_on_validate() {
        assert_eq!(
            vpn_validate_rule("ip-cidr".into(), " 192.168.6.115 ".into()).unwrap(),
            "192.168.6.115/32"
        );
        assert_eq!(
            vpn_validate_rule("ip-cidr".into(), "192.168.6.77/24".into()).unwrap(),
            "192.168.6.0/24"
        );
        assert!(vpn_validate_rule("ip-cidr".into(), "0.0.0.0/0".into()).is_err());
    }

    #[test]
    fn domain_rule_rejects_empty_value() {
        assert!(validate_rule_input("DOMAIN", "").is_err());
    }

    #[test]
    fn probe_accepts_a_writable_directory() {
        let root = std::env::temp_dir().join(format!("ws-probe-ok-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);

        let dir = probe_writable(&root).expect("临时目录应该可写");
        assert!(dir.ends_with(session_subdir()), "实际: {}", dir.display());
        // 探针文件不能留在用户的会话目录里
        assert!(!dir.join(".write-probe").exists());

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn probe_rejects_when_directory_cannot_be_created() {
        // 父路径是个文件，create_dir_all 必然失败
        let root = std::env::temp_dir().join(format!("ws-probe-bad-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::write(&root, b"not a dir").unwrap();

        assert!(probe_writable(&root).is_none());

        let _ = std::fs::remove_file(&root);
    }

    /// 核心性质：目录能建出来 ≠ 能写进去。
    ///
    /// 用「探针路径已被一个同名目录占住」制造「建得成、写不进」的情形。
    /// 如果只看 create_dir_all 的返回值，这种目录会被误判成可用，
    /// 问题就会推迟到用户点「连接」时才以「拒绝访问」爆出来 —— 那正是最初的现场。
    #[test]
    fn probe_rejects_directory_that_exists_but_cannot_be_written() {
        let root = std::env::temp_dir().join(format!("ws-probe-ro-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join(session_subdir()).join(".write-probe")).unwrap();

        assert!(
            probe_writable(&root).is_none(),
            "写不进去的目录不能被当成可用"
        );

        let _ = std::fs::remove_dir_all(&root);
    }

    fn sample_rule(enabled: bool) -> VpnRule {
        VpnRule {
            id: "r1".to_string(),
            kind: "DOMAIN".to_string(),
            value: "example.com".to_string(),
            policy: "VPN".to_string(),
            remark: String::new(),
            enabled,
        }
    }

    #[test]
    fn rule_mode_keeps_enabled_rules_and_default() {
        let plan = resolve_proxy_plan(
            "rule",
            vec![sample_rule(true), sample_rule(false)],
            "DIRECT".to_string(),
        )
        .unwrap();
        assert_eq!(plan.mode, ProxyMode::Rule);
        assert_eq!(plan.rules.len(), 1);
        assert_eq!(plan.default_policy, "DIRECT");
    }

    #[test]
    fn global_mode_keeps_rules_but_switches_mode() {
        let plan = resolve_proxy_plan(
            "global",
            vec![sample_rule(true)],
            "DIRECT".to_string(),
        )
        .unwrap();
        assert_eq!(plan.mode, ProxyMode::Global);
        assert_eq!(plan.rules.len(), 1);
    }

    #[test]
    fn direct_mode_keeps_rules_but_switches_mode() {
        let plan = resolve_proxy_plan(
            "direct",
            vec![sample_rule(true)],
            "DIRECT".to_string(),
        )
        .unwrap();
        assert_eq!(plan.mode, ProxyMode::Direct);
        assert_eq!(plan.rules.len(), 1);
    }

    #[test]
    fn unknown_proxy_mode_is_rejected() {
        assert!(resolve_proxy_plan("bogus", Vec::new(), "DIRECT".to_string()).is_err());
    }

    #[test]
    fn switch_decision_matches_channel_identity() {
        assert_eq!(decide_switch(Some("abc"), Some("abc")), SwitchDecision::Shared);
        assert_eq!(
            decide_switch(Some("abc"), Some("def")),
            SwitchDecision::NeedsReconnect
        );
        assert_eq!(decide_switch(None, Some("abc")), SwitchDecision::NoSession);
        // 旧状态文件里没有身份时按「需要重连」处理，不能当成同通道
        assert_eq!(
            decide_switch(Some(""), Some("abc")),
            SwitchDecision::NeedsReconnect
        );
    }

    fn rule_of(kind: &str, value: &str, policy: &str) -> VpnRule {
        VpnRule {
            id: "r".to_string(),
            kind: kind.to_string(),
            value: value.to_string(),
            policy: policy.to_string(),
            remark: String::new(),
            enabled: true,
        }
    }

    /// 预览要和数据面同一套判定：直连例外不能被预览成 VPN。
    #[test]
    fn preview_shows_direct_for_exceptions() {
        let rules = vec![
            rule_of("DOMAIN-SUFFIX", "example.com", "VPN"),
            rule_of("DOMAIN", "hlwapi.example.com", "DIRECT"),
        ];
        assert_eq!(
            preview_verdict(&rules, "DIRECT", Some("hlwapi.example.com")).unwrap(),
            "DIRECT"
        );
        assert_eq!(
            preview_verdict(&rules, "DIRECT", Some("oa.example.com")).unwrap(),
            "VPN"
        );
        assert_eq!(
            preview_verdict(&rules, "DIRECT", Some("a.hlwapi.example.com")).unwrap(),
            "VPN",
            "完整域名例外只作用于它自己"
        );
        assert!(preview_verdict(&rules, "DIRECT", None).is_err(), "没有域名就没什么可预览");
    }

    /// `IP-CIDR` 重新上线：校验放行，预览按最长前缀给出走向。
    #[test]
    fn ip_cidr_rules_are_accepted_and_previewed() {
        let rules = vec![
            rule_of("DOMAIN-SUFFIX", "example.com", "VPN"),
            rule_of("IP-CIDR", "10.10.0.0/16", "VPN"),
            rule_of("IP-CIDR", "10.10.3.7/32", "DIRECT"),
        ];
        assert!(validate_rule_input("IP-CIDR", "10.10.0.0/16").is_ok());
        assert!(validate_rule_set(&rules, "DIRECT").is_ok());
        assert_eq!(
            preview_verdict(&rules, "DIRECT", Some("10.10.3.7")).unwrap(),
            "DIRECT"
        );
        assert_eq!(
            preview_verdict(&rules, "DIRECT", Some("10.10.3.8")).unwrap(),
            "VPN"
        );
        assert_eq!(
            preview_verdict(&rules, "DIRECT", Some("oa.example.com")).unwrap(),
            "VPN"
        );
        assert!(preview_verdict(&rules, "DIRECT", None).is_err());
    }
}
