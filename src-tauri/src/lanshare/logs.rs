//! LANLink 运行日志：内存环形缓冲，给面板上的「日志」抽屉用。
//!
//! 为什么不落盘：这层日志的用途是「现场看一眼为什么连不上 / 传不动」，
//! 不需要跨重启保留；写文件还要处理轮转、清理和加密（AGENTS.md §5），
//! 成本远大于收益。环形缓冲固定 500 行，进程退出即消失。
//!
//! 线程安全：发现线程、HTTP 线程、主进程命令都会写，用一把 `Mutex` 兜住；
//! 锁里只做 push/pop，不会和业务锁交叉（调用点都在业务锁之外）。

use std::collections::VecDeque;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

/// 最多保留多少行；超过就丢最旧的。
const MAX_LINES: usize = 500;

/// 落盘文件：`<app_data>/lan_share.log`。重启后要能接着看上一次的日志，
/// 纯内存做不到（用户退出再打开就空白了）。
const LOG_FILE_NAME: &str = "lan_share.log";

/// 文件超过这么大就截断重来，只保留最近一段。日志只用于现场排障，不需要长期留存。
const MAX_FILE_BYTES: u64 = 256 * 1024;

static LOG_FILE: OnceLock<PathBuf> = OnceLock::new();

/// 一条日志。字段与前端 `LogEntry` 对齐，抽屉组件可以直接复用。
#[derive(Debug, Clone, serde::Serialize)]
pub struct LanLogLine {
    pub id: usize,
    /// `HH:MM:SS`
    pub timestamp: String,
    /// info / warn / error
    pub level: &'static str,
    pub message: String,
}

struct Store {
    lines: VecDeque<LanLogLine>,
    next_id: usize,
}

fn store() -> &'static Mutex<Store> {
    static STORE: OnceLock<Mutex<Store>> = OnceLock::new();
    STORE.get_or_init(|| {
        Mutex::new(Store {
            lines: VecDeque::new(),
            next_id: 1,
        })
    })
}

fn push(level: &'static str, message: String) {
    let timestamp = chrono::Local::now().format("%H:%M:%S").to_string();
    append_to_file(&timestamp, level, &message);

    let Ok(mut guard) = store().lock() else {
        return;
    };
    let id = guard.next_id;
    guard.next_id += 1;
    if guard.lines.len() >= MAX_LINES {
        guard.lines.pop_front();
    }
    guard.lines.push_back(LanLogLine {
        id,
        timestamp,
        level,
        message,
    });
}

/// 一行写成一个制表符分隔的记录；正文里的换行压成空格，读回来才不会串行。
fn append_to_file(timestamp: &str, level: &str, message: &str) {
    let Some(path) = LOG_FILE.get() else {
        return;
    };
    if std::fs::metadata(path)
        .map(|meta| meta.len() >= MAX_FILE_BYTES)
        .unwrap_or(false)
    {
        let _ = std::fs::write(path, b"");
    }
    let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
    else {
        return;
    };
    let line = format!(
        "{timestamp}\t{level}\t{}\n",
        message.replace(['\r', '\n'], " ")
    );
    let _ = file.write_all(line.as_bytes());
}

/// 打开日志文件并把上一次的尾部读进内存。重复调用只生效一次。
pub fn init(dir: &Path) {
    let path = dir.join(LOG_FILE_NAME);
    if LOG_FILE.set(path.clone()).is_err() {
        return;
    }
    let _ = std::fs::create_dir_all(dir);
    let Ok(text) = std::fs::read_to_string(&path) else {
        return;
    };
    let Ok(mut guard) = store().lock() else {
        return;
    };
    for line in text.lines().rev().take(MAX_LINES).collect::<Vec<_>>().into_iter().rev() {
        let mut parts = line.splitn(3, '\t');
        let (Some(timestamp), Some(level), Some(message)) =
            (parts.next(), parts.next(), parts.next())
        else {
            continue;
        };
        let id = guard.next_id;
        guard.next_id += 1;
        guard.lines.push_back(LanLogLine {
            id,
            timestamp: timestamp.to_string(),
            level: match level {
                "warn" => "warn",
                "error" => "error",
                _ => "info",
            },
            message: message.to_string(),
        });
    }
}

pub fn info(message: impl Into<String>) {
    push("info", message.into());
}

pub fn warn(message: impl Into<String>) {
    push("warn", message.into());
}

pub fn error(message: impl Into<String>) {
    push("error", message.into());
}

/// 清空（面板上的「清空」按钮）。
pub fn clear() {
    if let Ok(mut guard) = store().lock() {
        guard.lines.clear();
    }
    if let Some(path) = LOG_FILE.get() {
        let _ = std::fs::write(path, b"");
    }
}

/// 取最近的 `max_lines` 行（按时间正序）。
pub fn read(max_lines: usize) -> Vec<LanLogLine> {
    let Ok(guard) = store().lock() else {
        return Vec::new();
    };
    let take = max_lines.min(guard.lines.len());
    guard
        .lines
        .iter()
        .skip(guard.lines.len() - take)
        .cloned()
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 这两条用例都在改同一个进程级环形缓冲，而 cargo 默认多线程跑测试：
    /// 不加锁时 `keeps_only_the_tail_and_ids_increase` 写进来的行会插到
    /// `read_respects_the_limit` 的末尾，「最后一行是限流测试 9」就会随机失败。
    /// 本机实测在 Windows 上必挂、在别的调度下又偶尔能过，就是这么来的。
    static SERIAL: std::sync::Mutex<()> = std::sync::Mutex::new(());

    fn serial() -> std::sync::MutexGuard<'static, ()> {
        SERIAL.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    #[test]
    fn keeps_only_the_tail_and_ids_increase() {
        let _guard = serial();
        let before = read(MAX_LINES).len();
        for index in 0..(MAX_LINES + 5) {
            info(format!("第 {index} 行"));
        }
        let lines = read(MAX_LINES);
        assert_eq!(lines.len(), MAX_LINES);
        assert!(lines.last().unwrap().message.ends_with(&format!("第 {} 行", MAX_LINES + 4)));
        assert!(lines.windows(2).all(|pair| pair[0].id < pair[1].id));
        assert!(before <= MAX_LINES);
    }

    #[test]
    fn read_respects_the_limit() {
        let _guard = serial();
        for index in 0..10 {
            warn(format!("限流测试 {index}"));
        }
        assert_eq!(read(3).len(), 3);
        assert!(read(3).last().unwrap().message.ends_with("限流测试 9"));
        assert_eq!(read(0).len(), 0);
    }
}
