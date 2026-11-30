//! LANLink 运行日志：内存环形缓冲，给面板上的「日志」抽屉用。
//!
//! 为什么不落盘：这层日志的用途是「现场看一眼为什么连不上 / 传不动」，
//! 不需要跨重启保留；写文件还要处理轮转、清理和加密（AGENTS.md §5），
//! 成本远大于收益。环形缓冲固定 500 行，进程退出即消失。
//!
//! 线程安全：发现线程、HTTP 线程、主进程命令都会写，用一把 `Mutex` 兜住；
//! 锁里只做 push/pop，不会和业务锁交叉（调用点都在业务锁之外）。

use std::collections::VecDeque;
use std::sync::{Mutex, OnceLock};

/// 最多保留多少行；超过就丢最旧的。
const MAX_LINES: usize = 500;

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
        timestamp: chrono::Local::now().format("%H:%M:%S").to_string(),
        level,
        message,
    });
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

    #[test]
    fn keeps_only_the_tail_and_ids_increase() {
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
        for index in 0..10 {
            warn(format!("限流测试 {index}"));
        }
        assert_eq!(read(3).len(), 3);
        assert!(read(3).last().unwrap().message.ends_with("限流测试 9"));
        assert_eq!(read(0).len(), 0);
    }
}
