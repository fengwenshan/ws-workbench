//! 会话目录：主进程与提权 worker 之间的通信通道
//!
//! 为什么不用管道：Windows 上通过 UAC/计划任务提权启动的进程**无法继承父进程的
//! 标准句柄**，`Start-Process -Verb RunAs` 也拿不到子进程输出。所以两边改为
//! 读写同一个目录里的文件：
//!
//! ```text
//! <app_data>/vpn/
//!   request.json    主进程写入的连接请求，worker 读取
//!   status.json     worker 原子覆盖写入的实时状态，主进程轮询
//!   worker.log      worker 追加的日志，主进程按偏移量增量读取
//!   stop.flag       主进程写入即请求停止，worker 轮询到后自行清理退出
//!   script/         生成的 vpnc-script 与脚本日志
//! ```
//!
//! 目录选在用户自己的 AppData 下：普通权限的主进程可写，以同一用户提权运行的
//! worker 同样可写，不需要放宽任何 ACL。

use std::fs;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use crate::vpn::models::{VpnRequest, VpnRule, VpnStatus};

pub const REQUEST_FILE: &str = "request.json";
pub const STATUS_FILE: &str = "status.json";
pub const LOG_FILE: &str = "worker.log";
pub const SCRIPT_LOG_FILE: &str = "script.log";
/// 上一趟的脚本回报：每趟连接开始前把 `script.log` 改名到这里，供事后排查。
pub const SCRIPT_PREV_LOG_FILE: &str = "script.prev.log";
pub const STOP_FILE: &str = "stop.flag";
/// 生成的 vpnc-script 与脚本日志目录
pub const SCRIPT_DIR: &str = "script";
/// 每次会话的运行标识，用来判断日志文件是不是被换过
pub const RUN_ID_FILE: &str = "run.id";
/// 运行期代理模式（rule / global / direct），主进程写、worker 轮询
pub const MODE_FILE: &str = "mode";
/// 运行期规则集，主进程写、worker 轮询；内容没变就不重新编译
pub const RULES_FILE: &str = "rules.json";
/// 父进程心跳：主进程连接期间定时刷新 mtime，worker 靠它判断主进程是否还活着
pub const ALIVE_FILE: &str = "main.alive";
/// 主进程 PID，worker 用来快速感知「界面进程已经没了」
pub const GUI_PID_FILE: &str = "main.pid";
/// 这条连接是哪个实例开的（只有它能断开 / 改规则，别的实例只能看）
pub const OWNER_FILE: &str = "owner.json";
/// DTLS 探测结果：openconnect 的 DTLS（UDP）在这张网络里通不通。
///
/// 现场最常见的形态是 UDP 被拦、又没有 ICMP 回绝 —— openconnect 会干等 12~20 秒
/// 才放弃 DTLS，而这段时间隧道根本不配置（要等它做 MTU 探测）。记一次结果，后续
/// 连接直接加 `--no-dtls`。
///
/// 清理者只有两处：已连接时用户在「检查网络」里发现出口变化
/// （`commands::vpn_check_network`），以及 worker 里「这一趟既没跳过 DTLS、也没被拖慢」
/// （`!dtls_skipped && !dtls_slow`；被拖慢正是刚写下这条记录的那一趟）的成功路径。
/// 断开状态下换网时两处都没有机会清，记录会留到 [`DTLS_STATE_TTL`]（代价只是这段
/// 时间继续走 HTTPS、少一点吞吐，不影响可用性）。
pub const DTLS_FILE: &str = "dtls.state";
/// 记住「DTLS 不通」的时长。太长会在网络恢复 UDP 之后一直不用 DTLS。
pub const DTLS_STATE_TTL: std::time::Duration = std::time::Duration::from_secs(24 * 3600);

/// 「在同一个提权进程里重新拨号」请求：主进程写，worker 读到就拆掉当前隧道重连。
///
/// 为什么不复用断开 + 连接：那会重新拉起一个提权 worker，macOS 上等于再弹一次
/// 管理员密码框（osascript）。重新拨号只是换一张网络，没必要重新授权。
pub const RESTART_FILE: &str = "restart.flag";

/// 「当前这个提权 worker 是谁」：`pid` + 可执行文件路径，一行两个字段。
///
/// 用途是**复用已经起来的 worker**：macOS 每次重新 osascript 提权都要输管理员密码，
/// 而复用的前提是主进程能判断「还活着、是同一个程序、当前空闲」。
pub const WORKER_INFO_FILE: &str = "worker.info";

/// 让空闲的 worker 主动退出（主进程决定重新提权、或要换一份程序时）。
///
/// 不能靠 pid 直接杀：worker 是 root，主进程没有权限。写个标记，空闲循环自己看到就走。
pub const WORKER_RETIRE_FILE: &str = "worker.retire";

/// 「这个提权 worker 正闲着，等下一份连接请求」。
///
/// 主进程靠它决定「复用现有 worker」还是「重新提权」：复用能省掉 macOS 上一次
/// 管理员密码。之所以不能只看 `status.json` 里的 worker pid —— 新连接开始前
/// `prepare()` 会先删掉 `status.json`，那份文件在判定时几乎必然不存在，
/// 于是复用永远失败、每次连接都另起一个 root worker，和本来就空闲的那个抢同一份
/// 请求（现场因此叠出了多条隧道）。空闲态必须自己有一个明确的标记。
pub const WORKER_IDLE_FILE: &str = "worker.idle";

/// 见过的内网子域名（跨连接复用，见 [`VpnSession::known_subs`]）。
pub const SUBS_FILE: &str = "dns-subs.txt";
/// 记多少个。一个人常用的内网服务远到不了这个数；连接时每多一个就是一次 DNS 查询。
pub const SUBS_MAX: usize = 64;

/// 连接的归属：开它的那个主进程。
///
/// 两台机器无关；这里管的是**同一台机器上同时开着两个 ws-workbench**（开发版 +
/// 安装包，或安装包 + 便携包）。会话目录是共享的，所以「谁开的」必须落盘：
/// 只有写这个文件的那个实例能断开、能改规则；其余实例看得到状态，但按不动按钮。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct SessionOwner {
    pub pid: u32,
    /// 实例名（`ws-workbench` / `ws-workbench-dev`），界面提示里直接用
    #[serde(default)]
    pub name: String,
}

/// 日志读取游标。
///
/// 只记偏移量是不够的：新会话会删掉旧日志重开一份，而新文件完全可能和旧文件
/// 一样长，单看长度会误判成「没有新内容」。
///
/// 这里不用文件创建时间做区分——Windows 有「文件系统隧道」特性，
/// 同名文件在删除后短时间内重建会**继承原来的创建时间**，靠它判断并不可靠。
/// 改成每次会话写入一个随机运行标识，标识变了就从头读。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LogCursor {
    pub offset: u64,
    pub run_id: String,
}

#[derive(Debug, Clone)]
pub struct VpnSession {
    pub dir: PathBuf,
}

/// 程序文件的修改时间（Unix 秒）。取不到时返回 `None`。
///
/// 用途：判断「复用到的 worker 是不是当前这个版本的 exe」。自动更新不改路径、
/// 只改内容，光比路径会把旧版本还在内存里的 worker 当成可复用。
fn exe_modified_secs(path: &std::path::Path) -> Option<u64> {
    fs::metadata(path)
        .ok()?
        .modified()
        .ok()?
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .map(|elapsed| elapsed.as_secs())
}

impl VpnSession {
    pub fn new(dir: PathBuf) -> Self {
        VpnSession { dir }
    }

    pub fn ensure(&self) -> Result<(), String> {
        fs::create_dir_all(&self.dir)
            .map_err(|e| format!("创建会话目录失败 {}: {}", self.dir.display(), e))?;
        fs::create_dir_all(self.script_dir())
            .map_err(|e| format!("创建脚本目录失败: {}", e))?;
        Ok(())
    }

    pub fn request_path(&self) -> PathBuf {
        self.dir.join(REQUEST_FILE)
    }

    pub fn status_path(&self) -> PathBuf {
        self.dir.join(STATUS_FILE)
    }

    pub fn log_path(&self) -> PathBuf {
        self.dir.join(LOG_FILE)
    }

    pub fn script_log_path(&self) -> PathBuf {
        self.dir.join(SCRIPT_LOG_FILE)
    }

    pub fn script_prev_log_path(&self) -> PathBuf {
        self.dir.join(SCRIPT_PREV_LOG_FILE)
    }

    /// 每趟连接开始前把 `script.log` 轮转成 `script.prev.log`。
    ///
    /// 为什么必须轮转：worker 按行数增量读这份文件，而 macOS 的 vpnc-script 是
    /// 一直 `>>` 追加、自己不会清。不轮转的话，重连时要么从上一次的末尾继续读
    /// （新回报来得晚，界面一直卡在连接中），要么从头重放上一趟的 `tundev=utunN`
    /// —— 那个网卡已经随隧道销毁，路由会装到不存在的设备上，表现为「重拨后
    /// 显示已连接、内网全不通」。Windows 脚本自己会改名，这里统一由 worker 做，
    /// 两个平台行为一致。
    pub fn rotate_script_log(&self) {
        let prev = self.script_prev_log_path();
        let _ = fs::remove_file(&prev);
        if self.script_log_path().exists() {
            let _ = fs::rename(self.script_log_path(), &prev);
        }
    }

    pub fn stop_path(&self) -> PathBuf {
        self.dir.join(STOP_FILE)
    }

    pub fn script_dir(&self) -> PathBuf {
        self.dir.join(SCRIPT_DIR)
    }

    pub fn mode_path(&self) -> PathBuf {
        self.dir.join(MODE_FILE)
    }

    pub fn rules_path(&self) -> PathBuf {
        self.dir.join(RULES_FILE)
    }

    pub fn alive_path(&self) -> PathBuf {
        self.dir.join(ALIVE_FILE)
    }

    /// 主进程 PID 文件：worker 用它判断「父进程还在不在」，比心跳文件快得多
    pub fn gui_pid_path(&self) -> PathBuf {
        self.dir.join(GUI_PID_FILE)
    }

    /// 记下当前主进程 PID（连接前由主进程写入）
    pub fn write_gui_pid(&self, pid: u32) -> Result<(), String> {
        self.ensure()?;
        fs::write(self.gui_pid_path(), pid.to_string())
            .map_err(|e| format!("写主进程 PID 失败: {}", e))
    }

    /// 读主进程 PID；没写过或内容坏了都返回 None（worker 退回心跳判断）
    pub fn read_gui_pid(&self) -> Option<u32> {
        fs::read_to_string(self.gui_pid_path())
            .ok()?
            .trim()
            .parse()
            .ok()
    }

    pub fn owner_path(&self) -> PathBuf {
        self.dir.join(OWNER_FILE)
    }

    /// 记下「这条连接是哪个实例开的」：连接发起时由主进程写入。
    pub fn write_owner(&self, owner: &SessionOwner) -> Result<(), String> {
        self.ensure()?;
        let json =
            serde_json::to_string(owner).map_err(|e| format!("序列化归属信息失败: {}", e))?;
        fs::write(self.owner_path(), json).map_err(|e| format!("写归属信息失败: {}", e))
    }

    /// 读归属信息；没写过（旧版本、或从没连过）返回 None。
    pub fn read_owner(&self) -> Option<SessionOwner> {
        let text = fs::read_to_string(self.owner_path()).ok()?;
        serde_json::from_str(text.trim()).ok()
    }

    pub fn clear_owner(&self) {
        let _ = fs::remove_file(self.owner_path());
    }

    /// 释放归属：只有记录里还是自己时才删。
    ///
    /// 连接没起来（用户取消提权、worker 拉不起来）时由主进程调用；不能无条件删，
    /// 万一另一个实例已经接管了这条会话，删掉就把它的归属也弄丢了。
    pub fn release_owner(&self, pid: u32) {
        if self.read_owner().map(|owner| owner.pid) == Some(pid) {
            self.clear_owner();
        }
    }

    /// 读取当前的运行标识
    pub fn run_id(&self) -> String {
        fs::read_to_string(self.dir.join(RUN_ID_FILE))
            .map(|text| text.trim().to_string())
            .unwrap_or_default()
    }

    /// 准备一次新会话：换一个运行标识，并清掉上一轮的残留文件
    pub fn prepare(&self) -> Result<(), String> {
        // 开发构建保留日志：调试时点连接还能回看上一次的输出
        self.prepare_keeping_log(crate::is_dev_build())
    }

    /// [`Self::prepare`] 的可测版本：`keep_log` 决定是否保留 `worker.log`。
    fn prepare_keeping_log(&self, keep_log: bool) -> Result<(), String> {
        self.ensure()?;
        self.clear_stop();
        let _ = fs::write(
            self.dir.join(RUN_ID_FILE),
            uuid::Uuid::new_v4().to_string(),
        );
        for path in [
            self.status_path(),
            // 连接请求里有明文密码（整块配置的加密信封不覆盖会话文件）。
            // 上一轮若在失败/强杀路径上没收干净，新会话开始前必须清掉。
            self.request_path(),
            // 开发构建保留 worker.log：调试时点连接还能回看上一次的输出；
            // 发布版仍然清掉，免得用户看到「这次连接也跑了那些步骤」的错觉。
            self.script_log_path(),
            self.mode_path(),
            self.rules_path(),
            self.dir.join(RESTART_FILE),
            self.dir.join(WORKER_RETIRE_FILE),
            self.alive_path(),
            self.gui_pid_path(),
            // 上一轮的归属信息必须清掉：留着会让新连接看起来还归那个实例
            self.owner_path(),
            // 这些是上一轮提权/启动/PowerShell 的现场文件，不清理会让新会话的
            // 收集包混入旧内容，误判成「这次也执行了同样的命令」。
            self.dir.join("powershell.log"),
            self.dir.join("elevate.exit"),
            self.dir.join("elevate.out"),
            self.dir.join("create-task.cmd"),
            self.dir.join("run-worker.cmd"),
            self.dir.join("delete-task.cmd"),
        ] {
            if path.exists() {
                let _ = fs::remove_file(path);
            }
        }
        if !keep_log {
            // 轮转而不是删除：现场经常是「重拨坏了 → 用户手动断开重连 → 证据被下一次
            // prepare 抹掉」。留一份 worker.prev.log，事后还能查到那次重拨发生了什么。
            let prev = self.dir.join("worker.prev.log");
            let _ = fs::rename(self.log_path(), &prev);
        }
        Ok(())
    }

    /// 原子写入：先写临时文件再改名，避免主进程读到写了一半的 JSON
    fn write_atomic(path: &Path, content: &str) -> Result<(), String> {
        let tmp = path.with_extension("tmp");
        {
            let mut file = fs::File::create(&tmp)
                .map_err(|e| format!("写入 {} 失败: {}", tmp.display(), e))?;
            file.write_all(content.as_bytes())
                .map_err(|e| format!("写入 {} 失败: {}", tmp.display(), e))?;
            file.flush()
                .map_err(|e| format!("刷新 {} 失败: {}", tmp.display(), e))?;
        }
        // Rust 的 fs::rename 在 Windows 上使用 MOVEFILE_REPLACE_EXISTING，可以直接覆盖
        fs::rename(&tmp, path).map_err(|e| {
            let _ = fs::remove_file(&tmp);
            format!("替换 {} 失败: {}", path.display(), e)
        })
    }

    pub fn write_request(&self, request: &VpnRequest) -> Result<(), String> {
        self.ensure()?;
        let json = serde_json::to_string_pretty(request)
            .map_err(|e| format!("序列化连接请求失败: {}", e))?;
        Self::write_atomic(&self.request_path(), &json)
    }

    pub fn read_request(&self) -> Result<VpnRequest, String> {
        let content = fs::read_to_string(self.request_path())
            .map_err(|e| format!("读取连接请求失败: {}", e))?;
        serde_json::from_str(&content).map_err(|e| format!("解析连接请求失败: {}", e))
    }

    pub fn delete_request(&self) {
        let _ = fs::remove_file(self.request_path());
    }

    pub fn write_status(&self, status: &VpnStatus) -> Result<(), String> {
        let json = serde_json::to_string_pretty(status)
            .map_err(|e| format!("序列化状态失败: {}", e))?;
        Self::write_atomic(&self.status_path(), &json)
    }

    pub fn read_status(&self) -> Option<VpnStatus> {
        let content = fs::read_to_string(self.status_path()).ok()?;
        serde_json::from_str(&content).ok()
    }

    /// 写运行期模式；worker 在 200ms 内就会读到
    pub fn write_mode(&self, mode: &str) -> Result<(), String> {
        self.ensure()?;
        Self::write_atomic(&self.mode_path(), &format!("{}\n", mode))
    }

    pub fn read_mode(&self) -> Option<String> {
        let content = fs::read_to_string(self.mode_path()).ok()?;
        let trimmed = content.trim();
        if trimmed.is_empty() {
            None
        } else {
            Some(trimmed.to_string())
        }
    }

    /// 写运行期规则集；worker 先比对原始文本，没变就不重新编译
    pub fn write_rules(&self, rules: &[VpnRule], default_policy: &str) -> Result<(), String> {
        self.ensure()?;
        let payload = serde_json::json!({
            "rules": rules,
            "default_policy": default_policy,
        });
        let content = serde_json::to_string_pretty(&payload)
            .map_err(|e| format!("序列化规则失败: {}", e))?;
        Self::write_atomic(&self.rules_path(), &content)
    }

    /// 读运行期规则集原始文本（用于判断是否有变化）
    pub fn read_rules_raw(&self) -> Option<String> {
        fs::read_to_string(self.rules_path()).ok()
    }

    /// 解析运行期规则集
    pub fn read_rules(&self) -> Option<(Vec<VpnRule>, String)> {
        let content = self.read_rules_raw()?;
        let value: serde_json::Value = serde_json::from_str(&content).ok()?;
        let rules: Vec<VpnRule> = serde_json::from_value(value.get("rules")?.clone()).ok()?;
        let default_policy = value
            .get("default_policy")
            .and_then(|v| v.as_str())
            .unwrap_or("DIRECT")
            .to_string();
        Some((rules, default_policy))
    }

    /// 刷新父进程心跳
    pub fn touch_alive(&self) -> Result<(), String> {
        self.ensure()?;
        // 必须写入非空内容。Windows 上对已存在的空文件再次 `fs::write(..., b"")`
        // 只做截断、不更新 LastWriteTime；worker 用文件 mtime 判断年龄，会看到
        // 心跳永远停在第一次创建的时刻，约 11 秒后误判主进程死亡并拆隧道。
        // 现场 12:39 的 `主进程心跳已停止（11s 未刷新）` 就是这个原因。
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|elapsed| elapsed.as_millis().to_string())
            .unwrap_or_else(|_| "alive".to_string());
        fs::write(self.alive_path(), stamp.as_bytes())
            .map_err(|e| format!("刷新心跳失败: {}", e))
    }

    /// 心跳文件的年龄；文件不存在时返回 None
    pub fn alive_age(&self) -> Option<std::time::Duration> {
        let meta = fs::metadata(self.alive_path()).ok()?;
        let modified = meta.modified().ok()?;
        modified.elapsed().ok()
    }

    pub fn dtls_path(&self) -> PathBuf {
        self.dir.join(DTLS_FILE)
    }

    /// 记下「这张网络里 DTLS 握手超时」，后续连接据此跳过 DTLS。
    ///
    /// 只写时间戳：判断是否过期用记录时间，不依赖网关
    /// （用户在「检查网络」里发现出口变化时由 `commands::vpn_check_network` 清掉记录）。
    pub fn mark_dtls_blocked(&self) -> Result<(), String> {
        self.ensure()?;
        Self::write_atomic(&self.dtls_path(), &format!("blocked {}\n", unix_now()))
    }

    /// DTLS 是否已经确认在这张网络上不通（且记录还没过期）。
    pub fn dtls_blocked(&self) -> bool {
        match fs::read_to_string(self.dtls_path()) {
            Ok(content) => parse_dtls_state(&content, unix_now()),
            Err(_) => false,
        }
    }

    /// 用户在「检查网络」里发现出口变化（`commands::vpn_check_network`）或 DTLS 确认可用
    /// （worker 连接成功且这一趟既没跳过 DTLS、也没被拖慢）时清掉记录，下一次连接重新探测。
    pub fn clear_dtls_state(&self) {
        if self.dtls_path().exists() {
            let _ = fs::remove_file(self.dtls_path());
        }
    }

    fn subs_path(&self) -> PathBuf {
        self.dir.join(SUBS_FILE)
    }

    /// 以前在缓存里见过、并且当时该走隧道的子域名。
    ///
    /// 回退路径没有本机转发器，子域地址只能从系统 DNS 缓存里「捡」：应用没解析过就
    /// 看不见，而缓存的 TTL 又往往撑不到下次连接。于是每次重连后第一次打开内网站点，
    /// 都要等「应用解析 → 我们扫到 → 注入」这一圈（实测 3~5 秒），系统通知已经弹过了。
    /// 把名字记下来、连接时先主动解析一遍，首批就能把它们装进隧道。
    ///
    /// 只是一串主机名（不含凭据、不含密码），和同目录的 `ip-routes.txt`、`worker.log` 同级。
    pub fn known_subs(&self) -> Vec<String> {
        match fs::read_to_string(self.subs_path()) {
            Ok(text) => text
                .lines()
                .map(|line| line.trim().to_ascii_lowercase())
                .filter(|line| !line.is_empty())
                .collect(),
            Err(_) => Vec::new(),
        }
    }

    /// 记一个新的子域名；已经在里面就什么都不做。
    ///
    /// 满了从最旧的开始丢（文件按发现顺序追加），这样长期用一个服务不会被新名字挤掉。
    pub fn remember_sub(&self, name: &str) -> Result<(), String> {
        let name = name.trim().to_ascii_lowercase();
        if name.is_empty() {
            return Ok(());
        }
        let mut subs = self.known_subs();
        if subs.iter().any(|item| item == &name) {
            return Ok(());
        }
        subs.push(name);
        if subs.len() > SUBS_MAX {
            let drop = subs.len() - SUBS_MAX;
            subs.drain(0..drop);
        }
        self.ensure()?;
        Self::write_atomic(&self.subs_path(), &format!("{}\n", subs.join("\n")))
    }

    /// 删掉运行期控制文件（断开 / 退出时调用）
    ///
    /// 含 `owner.json`：隧道没了就不该再有人「持有」它，否则别的窗口会一直以为
    /// 这条连接归某个（可能已经退出的）实例。
    pub fn remove_control_files(&self) {
        for path in [
            self.mode_path(),
            self.rules_path(),
            self.dir.join(RESTART_FILE),
            self.dir.join(WORKER_RETIRE_FILE),
            self.dir.join(WORKER_IDLE_FILE),
            self.alive_path(),
            self.owner_path(),
        ] {
            let _ = fs::remove_file(path);
        }
    }

    pub fn append_log(&self, line: &str) {
        if let Ok(mut file) = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.log_path())
        {
            let _ = writeln!(file, "{}", line);
        }
    }

    /// 从指定位置读取新增日志，返回 (新增行, 新游标)。
    /// 游标用借用传入，调用方后续还要拿它做比较，不需要被移走。
    pub fn read_log(&self, cursor: &LogCursor) -> (Vec<String>, LogCursor) {
        let current_run = self.run_id();
        let mut file = match fs::File::open(self.log_path()) {
            Ok(file) => file,
            Err(_) => {
                // 日志文件还不存在，但运行标识要跟着更新，免得下次误判成换了会话
                return (
                    Vec::new(),
                    LogCursor {
                        offset: 0,
                        run_id: current_run,
                    },
                )
            }
        };
        let len = file.metadata().map(|m| m.len()).unwrap_or(0);

        // 换了会话（运行标识变了），或者文件比记录的偏移量还短，
        // 都说明不是在原来那份文件上追加，必须从头读
        let start = if cursor.run_id != current_run || len < cursor.offset {
            0
        } else {
            cursor.offset
        };

        if file.seek(SeekFrom::Start(start)).is_err() {
            return (Vec::new(), cursor.clone());
        }
        let mut buffer = String::new();
        if file.read_to_string(&mut buffer).is_err() {
            return (Vec::new(), cursor.clone());
        }

        let next = LogCursor {
            offset: start.saturating_add(buffer.len() as u64),
            run_id: current_run,
        };
        let lines = buffer
            .lines()
            .filter(|line| !line.trim().is_empty())
            .map(|line| line.to_string())
            .collect();
        (lines, next)
    }

    /// 读日志尾部若干行，用于界面首次打开时补历史
    pub fn read_log_tail(&self, max_lines: usize) -> Vec<String> {
        let content = match fs::read_to_string(self.log_path()) {
            Ok(content) => content,
            Err(_) => return Vec::new(),
        };
        let all: Vec<String> = content
            .lines()
            .filter(|line| !line.trim().is_empty())
            .map(|line| line.to_string())
            .collect();
        let start = all.len().saturating_sub(max_lines);
        all[start..].to_vec()
    }

    pub fn request_stop(&self) {
        let _ = self.ensure();
        let _ = fs::write(self.stop_path(), b"stop");
    }

    pub fn is_stop_requested(&self) -> bool {
        self.stop_path().exists()
    }

    pub fn clear_stop(&self) {
        let _ = fs::remove_file(self.stop_path());
    }

    /// 记下当前 worker 的 pid、程序路径与程序文件的修改时间。
    ///
    /// 修改时间不是拿来算命：自动更新之后 exe 路径不变、内容变了，只比路径会把
    /// 旧版本还跑在内存里的 worker 当成「可复用」，于是新版本接着用旧逻辑拨号。
    pub fn write_worker_info(&self, pid: u32, exe: &str) -> Result<(), String> {
        self.ensure()?;
        let stamp = exe_modified_secs(std::path::Path::new(exe)).unwrap_or(0);
        fs::write(self.dir.join(WORKER_INFO_FILE), format!("{pid}\t{stamp}\t{exe}"))
            .map_err(|err| format!("写 worker 信息失败：{err}"))
    }

    pub fn read_worker_info(&self) -> Option<(u32, u64, String)> {
        let text = fs::read_to_string(self.dir.join(WORKER_INFO_FILE)).ok()?;
        let mut parts = text.split('\t');
        let pid = parts.next()?.trim().parse().ok()?;
        let stamp = parts.next()?.trim().parse().ok()?;
        let exe = parts.next()?.trim().to_string();
        Some((pid, stamp, exe))
    }

    pub fn remove_worker_info(&self) {
        let _ = fs::remove_file(self.dir.join(WORKER_INFO_FILE));
    }

    /// 请空闲 worker 退出（不等待，调用方自己看 pid）。
    pub fn request_worker_retire(&self) {
        let _ = self.ensure();
        let _ = fs::write(self.dir.join(WORKER_RETIRE_FILE), b"retire");
    }

    pub fn worker_retire_requested(&self) -> bool {
        self.dir.join(WORKER_RETIRE_FILE).exists()
    }

    pub fn clear_worker_retire(&self) {
        let _ = fs::remove_file(self.dir.join(WORKER_RETIRE_FILE));
    }

    /// 进入空闲态：写着「我在等下一份请求」，主进程读到才会复用它而不是重新提权。
    pub fn mark_idle(&self) {
        let _ = self.ensure();
        let _ = fs::write(self.dir.join(WORKER_IDLE_FILE), b"idle");
    }

    /// 离开空闲态：接到请求、被要求退休、或者进程要走了都必须清掉，
    /// 否则主进程会把一个正在干活的 worker 当成可复用。
    pub fn clear_idle(&self) {
        let _ = fs::remove_file(self.dir.join(WORKER_IDLE_FILE));
    }

    pub fn is_idle(&self) -> bool {
        self.dir.join(WORKER_IDLE_FILE).exists()
    }

    /// 请求 worker 在同一个提权进程里重新拨号（不需要重新输密码）。
    pub fn request_restart(&self) -> Result<(), String> {
        self.ensure()?;
        fs::write(self.dir.join(RESTART_FILE), b"restart")
            .map_err(|err| format!("写重新拨号请求失败：{err}"))
    }

    /// 取走一次重新拨号请求（读到即删，避免同一请求触发两趟重连）。
    pub fn take_restart_request(&self) -> bool {
        let path = self.dir.join(RESTART_FILE);
        if !path.exists() {
            return false;
        }
        let _ = fs::remove_file(&path);
        true
    }

    /// 连接结束后清掉明文密码
    pub fn scrub_request(&self) {
        self.delete_request();
    }
}

fn unix_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs())
        .unwrap_or(0)
}

/// `dtls.state` 的解析：`blocked <unix 秒>`，且记录未超过 [`DTLS_STATE_TTL`]。
///
/// 单独抽出来是为了能单测：这个判断直接决定「要不要牺牲 DTLS 换 12~20 秒」，
/// 宁可认不出（返回 false，照常尝试）也不要误判成永久关闭。
fn parse_dtls_state(content: &str, now: u64) -> bool {
    let Some(rest) = content.trim().strip_prefix("blocked ") else {
        return false;
    };
    let Ok(at) = rest.trim().parse::<u64>() else {
        return false;
    };
    // 时钟被往回调过（at > now）时按「刚记下」处理：多跳过几次比永远不再探测安全
    now.saturating_sub(at) < DTLS_STATE_TTL.as_secs()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vpn::models::ConnectorKind;

    /// 测试会话：离开作用域时连临时目录一起清掉。
    ///
    /// 以前测试末尾手动 `remove_dir_all`，断言一 panic 就漏清理，系统临时目录里
    /// 会越堆越多 `ws-vpn-test-*`。这里交给 `TempDir` 的 Drop。
    struct TempSession {
        session: VpnSession,
        _guard: crate::test_support::TempDir,
    }

    impl std::ops::Deref for TempSession {
        type Target = VpnSession;

        fn deref(&self) -> &Self::Target {
            &self.session
        }
    }

    impl std::ops::DerefMut for TempSession {
        fn deref_mut(&mut self) -> &mut Self::Target {
            &mut self.session
        }
    }

    fn temp_session(name: &str) -> TempSession {
        let dir = crate::test_support::TempDir::new(&format!("vpn-{name}"));
        let session = VpnSession::new(dir.path().to_path_buf());
        session.ensure().unwrap();
        TempSession {
            session,
            _guard: dir,
        }
    }

    fn sample_request() -> VpnRequest {
        VpnRequest {
            conn_identity: String::new(),
            proxy_mode: "rule".to_string(),
            profile_id: "p1".into(),
            profile_name: "公司 VPN".into(),
            server: "vpn.example.com:1218".into(),
            username: "13800138000".into(),
            password: "secret".into(),
            protocol: "anyconnect".into(),
            connector: ConnectorKind::Auto,
            connector_path: r"C:\app\openconnect\openconnect.exe".into(),
            rules: vec![crate::vpn::models::VpnRule {
                id: "r1".into(),
                kind: "DOMAIN-SUFFIX".into(),
                value: "example.com".into(),
                policy: "VPN".into(),
                remark: String::new(),
                enabled: true,
            }],
            default_policy: "DIRECT".into(),
            extra_args: vec![],
            script_path: r"C:\session\script\vpnc-script-win.js".into(),
            hook_exe: r"C:\app\ws-workbench.exe".into(),
            created_at: "2026-01-01T00:00:00Z".into(),
        }
    }

    #[test]
    fn request_roundtrip() {
        let session = temp_session("req");
        session.write_request(&sample_request()).unwrap();
        let back = session.read_request().unwrap();
        assert_eq!(back.server, "vpn.example.com:1218");
        assert_eq!(back.default_policy, "DIRECT");
        assert_eq!(back.rules.len(), 1);
        assert_eq!(back.rules[0].value, "example.com");
        // 规则的 kind/policy 必须能被引擎解析，否则运行期会被静默丢弃
        assert!(crate::vpn::rule_engine::RuleKind::parse(&back.rules[0].kind).is_ok());
        assert!(crate::vpn::rule_engine::Policy::parse(&back.rules[0].policy).is_ok());
    }

    #[test]
    fn status_roundtrip() {
        let session = temp_session("status");
        let status = VpnStatus {
            phase: crate::vpn::models::VpnPhase::Connected,
            vpn_ip: "198.51.100.39".into(),
            ..VpnStatus::default()
        };
        session.write_status(&status).unwrap();
        let back = session.read_status().unwrap();
        assert_eq!(back.phase, crate::vpn::models::VpnPhase::Connected);
        assert_eq!(back.vpn_ip, "198.51.100.39");
    }

    #[test]
    fn status_write_is_atomic_and_leaves_no_tmp() {
        let session = temp_session("atomic");
        let status = VpnStatus::default();
        session.write_status(&status).unwrap();
        session.write_status(&status).unwrap();
        assert!(session.status_path().exists());
        assert!(!session.status_path().with_extension("tmp").exists());
    }

    #[test]
    fn read_log_returns_only_new_lines() {
        let session = temp_session("log");
        session.append_log("第一行");
        let (lines, cursor) = session.read_log(&LogCursor::default());
        assert_eq!(lines, vec!["第一行".to_string()]);

        session.append_log("第二行");
        let (lines, cursor2) = session.read_log(&cursor);
        assert_eq!(lines, vec!["第二行".to_string()]);
        assert!(cursor2.offset > cursor.offset);

        // 没有新内容时不重复推送
        let (lines, _) = session.read_log(&cursor2);
        assert!(lines.is_empty());
    }

    #[test]
    fn read_log_recovers_when_file_shrinks() {
        let session = temp_session("shrink");
        session.append_log("很长的一行内容用来占位");
        let (_, cursor) = session.read_log(&LogCursor::default());
        fs::remove_file(session.log_path()).unwrap();
        session.append_log("新");
        // 文件比记录的偏移量短，应该从 0 重新读
        let (lines, _) = session.read_log(&cursor);
        assert_eq!(lines, vec!["新".to_string()]);
    }

    #[test]
    fn read_log_restarts_when_session_is_recreated() {
        let session = temp_session("rerun");
        session.prepare_keeping_log(false).unwrap();
        session.append_log("旧的");
        let (_, cursor) = session.read_log(&LogCursor::default());

        // 新会话：运行标识换掉、旧日志轮转到 worker.prev.log（保留排障证据）
        session.prepare_keeping_log(false).unwrap();
        let prev = fs::read_to_string(session.dir.join("worker.prev.log")).unwrap();
        assert!(prev.contains("旧的"));
        session.append_log("新的");

        let (lines, _) = session.read_log(&cursor);
        assert_eq!(lines, vec!["新的".to_string()]);
    }

    /// 重连前轮转脚本日志：旧内容进 prev，本次从空文件开始。
    #[test]
    fn script_log_rotation_keeps_previous_run() {
        let session = temp_session("script-rotate");
        session.ensure().unwrap();
        // 上一趟的回报
        fs::write(session.script_log_path(), "WS-WORKBENCH tundev=utun4\n").unwrap();
        session.rotate_script_log();
        assert!(!session.script_log_path().exists(), "本次必须从空文件开始");
        let prev = fs::read_to_string(session.script_prev_log_path()).unwrap();
        assert!(prev.contains("utun4"));

        // 本次的回报不会混进上一趟
        fs::write(session.script_log_path(), "WS-WORKBENCH tundev=utun7\n").unwrap();
        let prev = fs::read_to_string(session.script_prev_log_path()).unwrap();
        assert!(prev.contains("utun4") && !prev.contains("utun7"));

        // 再轮转一次：prev 只保留最近一次，旧 prev 被覆盖
        session.rotate_script_log();
        let prev = fs::read_to_string(session.script_prev_log_path()).unwrap();
        assert!(prev.contains("utun7") && !prev.contains("utun4"));
    }

    /// 开发构建保留日志：新会话不删 worker.log，上一次的输出还在。
    #[test]
    fn prepare_can_keep_the_previous_log() {
        let session = temp_session("keep-log");
        session.prepare_keeping_log(true).unwrap();
        session.append_log("上一次连接");
        session.prepare_keeping_log(true).unwrap();
        session.append_log("这一次连接");
        let text = fs::read_to_string(session.log_path()).unwrap();
        assert!(text.contains("上一次连接"));
        assert!(text.contains("这一次连接"));
    }

    #[test]
    fn run_id_changes_on_each_session() {
        let session = temp_session("runid");
        session.prepare().unwrap();
        let first = session.run_id();
        assert!(!first.is_empty());
        session.prepare().unwrap();
        assert_ne!(first, session.run_id());
    }

    #[test]
    fn read_log_without_file_keeps_run_id_in_sync() {
        let session = temp_session("nofile");
        session.prepare().unwrap();
        let (lines, cursor) = session.read_log(&LogCursor::default());
        assert!(lines.is_empty());
        // 即使还没有日志文件，游标也要带上当前运行标识
        assert_eq!(cursor.run_id, session.run_id());
    }

    #[test]
    fn read_log_tail_keeps_last_lines() {
        let session = temp_session("tail");
        for index in 0..10 {
            session.append_log(&format!("第 {} 行", index));
        }
        let tail = session.read_log_tail(3);
        assert_eq!(tail, vec!["第 7 行", "第 8 行", "第 9 行"]);
        // 行数不足时全给
        assert_eq!(session.read_log_tail(99).len(), 10);
    }

    #[test]
    fn stop_flag_lifecycle() {
        let session = temp_session("stop");
        assert!(!session.is_stop_requested());
        session.request_stop();
        assert!(session.is_stop_requested());
        session.clear_stop();
        assert!(!session.is_stop_requested());
    }

    #[test]
    fn prepare_clears_previous_run() {
        let session = temp_session("prepare");
        session.write_status(&VpnStatus::default()).unwrap();
        session.append_log("上一轮日志");
        std::fs::write(session.request_path(), r#"{"password":"secret"}"#).unwrap();
        session.request_stop();
        session.prepare().unwrap();
        assert!(session.read_status().is_none());
        // 连接请求里有明文密码：上一轮没擦干净时，新会话开始前必须清掉
        assert!(
            !session.request_path().exists(),
            "prepare 应当清掉 request.json"
        );
        assert!(!session.is_stop_requested());
        assert!(session.script_dir().exists());
    }

    #[test]
    fn mode_file_roundtrip_and_prepare_clears_it() {
        let session = temp_session("mode-file");
        session.prepare().unwrap();
        session.write_mode("global").unwrap();
        assert_eq!(session.read_mode().as_deref(), Some("global"));
        session.prepare().unwrap();
        assert!(session.read_mode().is_none());
    }

    #[test]
    fn rules_file_roundtrip_and_prepare_clears_it() {
        let session = temp_session("rules-file");
        session.prepare().unwrap();
        let rules = vec![VpnRule {
            id: "r1".to_string(),
            kind: "DOMAIN".to_string(),
            value: "example.com".to_string(),
            policy: "VPN".to_string(),
            remark: String::new(),
            enabled: true,
        }];
        session.write_rules(&rules, "VPN").unwrap();
        let raw = session.read_rules_raw().expect("应当读到规则原文");
        assert!(raw.contains("example.com"));
        let (parsed, policy) = session.read_rules().expect("应当能解析规则");
        assert_eq!(parsed.len(), 1);
        assert_eq!(policy, "VPN");
        assert_eq!(session.read_rules_raw().unwrap(), raw);
        session.prepare().unwrap();
        assert!(session.read_rules_raw().is_none());
    }

    #[test]
    fn alive_file_touched_and_cleared_by_prepare() {
        let session = temp_session("alive-file");
        session.prepare().unwrap();
        assert!(session.alive_age().is_none());
        session.touch_alive().unwrap();
        let age = session.alive_age().expect("心跳文件应当存在");
        assert!(age.as_secs() < 5);
        session.remove_control_files();
        assert!(session.alive_age().is_none());
    }

    #[test]
    fn gui_pid_roundtrip_and_cleared_by_prepare() {
        let session = temp_session("gui-pid");
        session.prepare().unwrap();
        assert!(session.read_gui_pid().is_none());
        session.write_gui_pid(4321).unwrap();
        assert_eq!(session.read_gui_pid(), Some(4321));
        // 新会话必须把上一轮的 PID 清掉，否则 worker 会拿旧 PID 判断父进程死活
        session.prepare().unwrap();
        assert!(session.read_gui_pid().is_none());
    }

    #[test]
    fn owner_roundtrip_and_cleared_by_prepare_and_teardown() {
        let session = temp_session("owner");
        session.prepare().unwrap();
        assert!(session.read_owner().is_none());

        let owner = SessionOwner {
            pid: 4321,
            name: "ws-workbench-dev".to_string(),
        };
        session.write_owner(&owner).unwrap();
        assert_eq!(session.read_owner(), Some(owner));
        // 归属信息坏掉时当作「没有归属」，不能因此卡死所有操作
        std::fs::write(session.owner_path(), b"{not json").unwrap();
        assert!(session.read_owner().is_none());

        // 隧道收尾时归属必须一起清掉
        session
            .write_owner(&SessionOwner {
                pid: 7,
                name: String::new(),
            })
            .unwrap();
        session.remove_control_files();
        assert!(session.read_owner().is_none());

        // 新会话开始前也要清掉
        session
            .write_owner(&SessionOwner {
                pid: 8,
                name: "ws-workbench".to_string(),
            })
            .unwrap();
        session.prepare().unwrap();
        assert!(session.read_owner().is_none());

        // 释放归属只删自己的：连接没起来时用，别把另一个实例的归属删了
        let mine = SessionOwner {
            pid: 9,
            name: "ws-workbench-dev".to_string(),
        };
        session.write_owner(&mine).unwrap();
        session.release_owner(10);
        assert_eq!(session.read_owner(), Some(mine.clone()));
        session.release_owner(9);
        assert!(session.read_owner().is_none());
    }

    #[test]
    fn touch_alive_refreshes_mtime_even_on_windows() {
        let session = temp_session("alive-mtime");
        session.prepare().unwrap();
        session.touch_alive().unwrap();

        // 把 mtime 拨回一分钟前，模拟 worker 看到的旧心跳；touch_alive 必须
        // 真的刷新它。旧实现写空字节，在 Windows 上不会更新 LastWriteTime，
        // 这个测试会失败。
        let old = std::time::SystemTime::now() - std::time::Duration::from_secs(60);
        let file = fs::OpenOptions::new()
            .write(true)
            .open(session.alive_path())
            .unwrap();
        file.set_modified(old).unwrap();
        drop(file);

        session.touch_alive().unwrap();
        let modified = fs::metadata(session.alive_path())
            .unwrap()
            .modified()
            .unwrap();
        assert!(
            modified > old + std::time::Duration::from_secs(30),
            "touch_alive 没有刷新 LastWriteTime: {:?}",
            modified
        );
    }

    #[test]
    fn dtls_state_only_blocks_when_recent() {
        let now = 1_000_000u64;
        assert!(parse_dtls_state(&format!("blocked {}\n", now - 60), now));
        // 刚记下（时钟回拨也按刚记下处理）
        assert!(parse_dtls_state(&format!("blocked {}", now), now));
        assert!(parse_dtls_state(&format!("blocked {}", now + 60), now));
        // 过期：必须重新探测，否则 UDP 恢复后会一直不用 DTLS
        let past_ttl = now - DTLS_STATE_TTL.as_secs() - 1;
        assert!(!parse_dtls_state(&format!("blocked {}", past_ttl), now));
        // 认不出的内容一律不拦，宁可按默认（尝试 DTLS）走
        assert!(!parse_dtls_state("", now));
        assert!(!parse_dtls_state("blocked", now));
        assert!(!parse_dtls_state("blocked abc", now));
        assert!(!parse_dtls_state("ok 1000", now));
    }

    #[test]
    fn dtls_state_round_trip_and_clear() {
        let session = temp_session("dtls");
        assert!(!session.dtls_blocked(), "初始不该拦 DTLS");
        session.mark_dtls_blocked().unwrap();
        assert!(session.dtls_blocked());
        session.clear_dtls_state();
        assert!(!session.dtls_blocked(), "清掉记录后要重新探测 DTLS");
    }

    /// worker 信息（pid + 程序路径）要能原样读回：主进程靠它判断能否复用提权进程。
    #[test]
    fn worker_info_round_trip() {
        let session = temp_session("worker-info");
        assert!(session.read_worker_info().is_none(), "初始没有记录");
        // 用一个真实存在的文件当「程序文件」：修改时间要被记下来
        let fake_exe = session.dir.join("ws-workbench");
        fs::write(&fake_exe, b"stub").unwrap();
        session
            .write_worker_info(4242, &fake_exe.to_string_lossy())
            .unwrap();
        let (pid, stamp, exe) = session.read_worker_info().unwrap();
        assert_eq!(pid, 4242);
        assert!(stamp > 0, "存在的程序文件要记下修改时间");
        assert_eq!(stamp, exe_modified_secs(&fake_exe).unwrap());
        assert!(exe.ends_with("ws-workbench"));
        session.remove_worker_info();
        assert!(session.read_worker_info().is_none());
    }

    /// 「请空闲 worker 退出」是一次性标记：prepare（新会话）要清掉它，
    /// 否则新起来的 worker 一看到就立刻退出。
    #[test]
    fn retire_flag_is_cleared_by_prepare() {
        let session = temp_session("retire");
        assert!(!session.worker_retire_requested());
        session.request_worker_retire();
        assert!(session.worker_retire_requested());
        session.prepare().unwrap();
        assert!(!session.worker_retire_requested(), "新会话不该继承退休标记");
    }

    /// 空闲标记：主进程据此决定「复用 worker 还是重新提权」。
    ///
    /// 关键约束是 `prepare()` **不能**清掉它：主进程正是在 prepare 之后读它，
    /// 一清就退化成「每次都重新提权」，与本来空闲的 worker 抢同一份请求。
    #[test]
    fn idle_flag_survives_prepare_but_is_cleared_by_control_cleanup() {
        let session = temp_session("idle");
        assert!(!session.is_idle());
        session.mark_idle();
        assert!(session.is_idle());
        session.prepare().unwrap();
        assert!(
            session.is_idle(),
            "prepare 之后主进程还要读它，不能清掉"
        );
        session.clear_idle();
        assert!(!session.is_idle());

        session.mark_idle();
        session.remove_control_files();
        assert!(!session.is_idle(), "会话收尾必须清掉空闲标记");
    }

    /// 重新拨号请求是「一次性」的：worker 读到即删，同一请求不能触发两趟重连。
    #[test]
    fn restart_request_is_one_shot() {
        let session = temp_session("restart");
        assert!(!session.take_restart_request(), "初始没有请求");
        session.request_restart().unwrap();
        assert!(session.take_restart_request(), "第一次要读到");
        assert!(!session.take_restart_request(), "读到即删，不能重复触发");
    }

    #[test]
    fn known_subs_dedupe_and_cap() {
        let session = temp_session("subs");
        assert!(session.known_subs().is_empty(), "一开始没有记录");
        session.remember_sub("Cas.RisenCN.com").unwrap();
        session.remember_sub("cas.risencn.com").unwrap();
        assert_eq!(
            session.known_subs(),
            vec!["cas.risencn.com".to_string()],
            "同名（大小写不同）只留一条，并且统一成小写"
        );
        for i in 0..SUBS_MAX + 5 {
            session.remember_sub(&format!("sub{}.risencn.com", i)).unwrap();
        }
        let subs = session.known_subs();
        assert_eq!(subs.len(), SUBS_MAX, "超过上限要截断");
        assert!(
            !subs.iter().any(|item| item == "cas.risencn.com"),
            "满员后从最旧的开始丢"
        );
    }
}
