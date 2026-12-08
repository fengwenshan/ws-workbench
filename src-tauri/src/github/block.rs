//! hosts 加速块：一段带固定标记的注释块，包住本应用写入的 GitHub 映射。
//!
//! 系统 hosts 是用户与其他工具共用的文件，本功能只允许改动自己的标记块，
//! 块外内容一律不动。块形如：
//!
//! ```text
//! # ===== ws-workbench: github-accel (begin) =====
//! # 由 ws-workbench「GitHub 加速」于 2026-12-08 12:00:00 生成
//! # 失效或变慢可回到应用里重新测速，或直接移除本块
//! 20.27.177.113 github.com
//! ...
//! # ===== ws-workbench: github-accel (end) =====
//! ```
//!
//! 生成时间与用途注释都在块内，因此移除时只删 begin/end 标记之间的内容，
//! 不碰块外任何行（包括紧邻块的用户注释）。纯字符串逻辑，全部可单测；
//! 调用方（`commands/github.rs`）负责读写文件与备份。

/// 块的开始标记。
pub const BEGIN_MARK: &str = "# ===== ws-workbench: github-accel (begin) =====";
/// 块的结束标记。
pub const END_MARK: &str = "# ===== ws-workbench: github-accel (end) =====";

/// 块里的映射行。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostEntry {
    pub ip: String,
    pub domain: String,
}

/// 解析已有 hosts 内容里的加速块。返回块内的映射行与生成时间注释。
///
/// 容错约定：
/// - 没有块（或只有 begin 没有 end 的残缺块）→ `None`；
/// - 块内注释行与空行跳过；生成时间注释 `# 由 ws-workbench「GitHub 加速」于 … 生成`
///   解析出时间戳；
/// - 非注释行按 `IP 域名 [多余列忽略]` 解析，解析失败的行忽略。
pub fn parse_block(content: &str) -> Option<(Vec<HostEntry>, Option<String>)> {
    let begin = content.find(BEGIN_MARK)?;
    let after_begin = &content[begin + BEGIN_MARK.len()..];
    let end_rel = after_begin.find(END_MARK)?;
    let body = &after_begin[..end_rel];

    let mut entries = Vec::new();
    let mut generated_at = None;
    for line in body.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            if let Some(stamp) = trimmed
                .strip_prefix("# 由 ws-workbench「GitHub 加速」于 ")
                .and_then(|rest| rest.strip_suffix(" 生成"))
            {
                generated_at = Some(stamp.trim().to_string());
            }
            continue;
        }
        let mut parts = trimmed.split_whitespace();
        if let (Some(ip), Some(domain)) = (parts.next(), parts.next()) {
            entries.push(HostEntry {
                ip: ip.to_string(),
                domain: domain.to_string(),
            });
        }
    }
    Some((entries, generated_at))
}

/// 移除加速块，返回移除后的全文。
///
/// - 成对标记：精确删除 begin..end 两行（含）之间的内容，块外字节不动，
///   仅把整体收尾成「恰好一个换行结尾」；
/// - 只有 begin 没有 end（残缺，可能由手工编辑造成）：删 begin 到文件尾，
///   避免残留半截映射行；
/// - 没有 begin：原样返回。
pub fn strip_block(content: &str) -> String {
    let Some(begin) = content.find(BEGIN_MARK) else {
        return content.to_string();
    };
    let after_begin = &content[begin + BEGIN_MARK.len()..];
    match after_begin.find(END_MARK) {
        Some(end_rel) => {
            let head = &content[..begin];
            let tail = &after_begin[end_rel + END_MARK.len()..];
            // END_MARK 总在自己的行尾：tail 以换行开头（或为空），去掉这一个换行
            let tail = tail.strip_prefix('\r').unwrap_or(tail);
            let tail = tail.strip_prefix('\n').unwrap_or(tail);
            let mut out = String::with_capacity(head.len() + tail.len());
            let head = head.trim_end_matches(['\n', '\r']);
            if !head.is_empty() {
                out.push_str(head);
                out.push('\n');
            }
            out.push_str(tail);
            ensure_single_trailing_newline(&out)
        }
        None => truncate_at(content, begin),
    }
}

/// 残缺块（begin 后没有 end）：保留 begin 之前的全部内容。
fn truncate_at(content: &str, begin: usize) -> String {
    let head = &content[..begin];
    let head = head.trim_end_matches(['\n', '\r']);
    if head.is_empty() {
        String::new()
    } else {
        format!("{head}\n")
    }
}

/// 保证文本以恰好一个换行结尾（hosts 文件惯例）；空文本保持为空。
fn ensure_single_trailing_newline(text: &str) -> String {
    let trimmed = text.trim_end_matches(['\n', '\r']);
    if trimmed.is_empty() {
        String::new()
    } else {
        format!("{trimmed}\n")
    }
}

/// 生成包含新加速块的完整 hosts 内容：`移除旧块后的正文` + 新块。
pub fn append_block(base: &str, entries: &[HostEntry], generated_at: &str) -> String {
    let mut out = strip_block(base);
    if !out.is_empty() && !out.ends_with('\n') {
        out.push('\n');
    }
    out.push_str(BEGIN_MARK);
    out.push('\n');
    out.push_str("# 由 ws-workbench「GitHub 加速」于 ");
    out.push_str(generated_at);
    out.push_str(" 生成\n");
    out.push_str("# 失效或变慢可回到应用里重新测速，或直接移除本块\n");
    for entry in entries {
        out.push_str(&entry.ip);
        out.push(' ');
        out.push_str(&entry.domain);
        out.push('\n');
    }
    out.push_str(END_MARK);
    out.push('\n');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const HEAD: &str = "127.0.0.1 localhost\n::1 localhost\n";

    fn block(entries: &[(&str, &str)]) -> String {
        let owned: Vec<HostEntry> = entries
            .iter()
            .map(|(ip, d)| HostEntry {
                ip: ip.to_string(),
                domain: d.to_string(),
            })
            .collect();
        append_block(HEAD, &owned, "2026-12-08 12:00:00")
    }

    #[test]
    fn append_then_parse_roundtrip() {
        let content = block(&[("20.27.177.113", "github.com")]);
        assert!(content.contains(BEGIN_MARK));
        assert!(content.contains(END_MARK));
        let (entries, at) = parse_block(&content).expect("应有块");
        assert_eq!(
            entries,
            vec![HostEntry {
                ip: "20.27.177.113".into(),
                domain: "github.com".into(),
            }]
        );
        assert_eq!(at.as_deref(), Some("2026-12-08 12:00:00"));
        // 块外内容未被破坏
        assert!(content.starts_with(HEAD));
    }

    #[test]
    fn parse_none_when_no_block() {
        assert!(parse_block(HEAD).is_none());
        assert!(parse_block("").is_none());
        // 只有 begin 的残缺块视为无块
        let broken = format!("{HEAD}{BEGIN_MARK}\n20.27.177.113 github.com\n");
        assert!(parse_block(&broken).is_none());
    }

    #[test]
    fn strip_removes_block_keeps_head() {
        let content = block(&[("1.2.3.4", "github.com")]);
        let stripped = strip_block(&content);
        assert_eq!(stripped, HEAD);
        assert!(parse_block(&stripped).is_none());
    }

    #[test]
    fn strip_noop_without_block() {
        assert_eq!(strip_block(HEAD), HEAD);
        assert_eq!(strip_block(""), "");
    }

    #[test]
    fn strip_removes_broken_block_to_eof() {
        let broken = format!("{HEAD}{BEGIN_MARK}\n9.9.9.9 github.com\n没有end标记");
        assert_eq!(strip_block(&broken), HEAD);
        // begin 在文件开头、无 end：整文件清空
        let broken2 = format!("{BEGIN_MARK}\n9.9.9.9 github.com\n");
        assert_eq!(strip_block(&broken2), "");
    }

    #[test]
    fn append_replaces_old_block() {
        let first = block(&[("1.2.3.4", "github.com")]);
        let second = append_block(
            &first,
            &[HostEntry {
                ip: "5.6.7.8".into(),
                domain: "api.github.com".into(),
            }],
            "2026-12-08 13:00:00",
        );
        assert_eq!(strip_block(&second), HEAD);
        let (entries, at) = parse_block(&second).expect("应有新块");
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].ip, "5.6.7.8");
        assert_eq!(at.as_deref(), Some("2026-12-08 13:00:00"));
        assert!(second.starts_with(HEAD));
        assert!(!second.contains("1.2.3.4"));
        assert_eq!(second.matches(BEGIN_MARK).count(), 1);
    }

    #[test]
    fn append_into_empty_hosts() {
        let out = append_block(
            "",
            &[HostEntry {
                ip: "1.2.3.4".into(),
                domain: "github.com".into(),
            }],
            "t",
        );
        let (entries, _) = parse_block(&out).expect("应有块");
        assert_eq!(entries.len(), 1);
        assert!(out.starts_with(BEGIN_MARK));
        assert!(out.ends_with('\n'));
    }

    #[test]
    fn strip_keeps_user_comments_outside_block() {
        // 块前的用户注释与条目不能被误删
        let content = format!(
            "{HEAD}# keep me\n20.0.0.1 keep.example\n{BEGIN_MARK}\n9.9.9.9 github.com\n{END_MARK}\n"
        );
        let stripped = strip_block(&content);
        assert!(stripped.contains("# keep me"));
        assert!(stripped.contains("20.0.0.1 keep.example"));
        assert!(!stripped.contains(BEGIN_MARK));
        assert!(!stripped.contains("9.9.9.9"));
        assert!(stripped.ends_with('\n'));
    }

    #[test]
    fn strip_block_in_middle() {
        // 块夹在中间：前后内容都保留
        let content = format!("{HEAD}{BEGIN_MARK}\n9.9.9.9 github.com\n{END_MARK}\n1.2.3.4 after.example\n");
        let stripped = strip_block(&content);
        assert!(stripped.starts_with(HEAD));
        assert!(stripped.contains("1.2.3.4 after.example"));
        assert!(!stripped.contains("9.9.9.9"));
    }

    #[test]
    fn parse_ignores_malformed_lines() {
        let content = format!(
            "{HEAD}{BEGIN_MARK}\n# 注释\n\n1.2.3.4 github.com\n坏行没有空格\n5.6.7.8 api.github.com extra\n{END_MARK}\n"
        );
        let (entries, _) = parse_block(&content).expect("应有块");
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].ip, "1.2.3.4");
        assert_eq!(entries[1].domain, "api.github.com");
    }
}
