//! `dws`（DingTalk Workspace CLI）封装：定位二进制、执行、解析 JSON 信封。
//!
//! 只依赖它的公开契约：`--format json` 的输出是一个 `{ ok, outcome, error }` 信封，
//! 失败时进程退出码非 0。**不解析任何本地化文本**——错误原因一律从信封里取。
//!
//! 为什么不直接调 OpenAPI：文件消息需要企业内部应用的 accessToken、媒体上传、
//! 机器人编码三套东西，`dws` 已经把它们封好了，而且它自己管登录态和密钥链。

use std::io::Read;
use std::path::Path;
use std::path::PathBuf;
use std::process::Command;
use std::process::Stdio;
use std::time::Duration;
use std::time::Instant;

/// 普通消息的超时。dws 自己还有 `--timeout`（默认 30 秒），这里留出余量。
const TEXT_TIMEOUT: Duration = Duration::from_secs(60);
/// 带文件的超时。dws 的文档写明文件直传最低保留 5 分钟，这里给到 6 分钟。
const FILE_TIMEOUT: Duration = Duration::from_secs(360);

/// 钉钉文件消息的大小上限。`media/upload` 对 type=file 限 20MB，
/// dws 自己也有一句 `file size %d bytes exceeds 20MB limit`，两边一致。
pub const MAX_FILE_BYTES: u64 = 20 * 1024 * 1024;

#[cfg(target_os = "macos")]
#[path = "macos.rs"]
mod platform;

#[cfg(target_os = "windows")]
#[path = "windows.rs"]
mod platform;

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
compile_error!("dws 封装目前只支持 macOS / Windows");

#[derive(Debug, Clone)]
pub enum Error {
    /// 本机没找到 dws 可执行文件
    NotInstalled,
    /// 没登录（或登录态读不出来）
    NotLoggedIn(String),
    /// dws 明确返回失败，message 是它自己的错误文案（不含 token）。
    /// `code` 是 dws 的退出码，只用于日志 / 调试，不进用户文案，
    /// 所以这里标注 allow，避免 dead_code 告警。
    #[allow(dead_code)]
    Cli { code: Option<i64>, message: String },
    /// 输出里找不到 JSON 信封
    Unexpected(String),
    Timeout(u64),
    Spawn(String),
}

impl Error {
    /// 给界面看的一句话。不含任何凭证。
    pub fn user_message(&self) -> String {
        match self {
            Error::NotInstalled => {
                "未找到 dws 命令。请先安装：npm i -g dingtalk-workspace-cli".to_string()
            }
            Error::NotLoggedIn(detail) => {
                if detail.trim().is_empty() {
                    "钉钉未登录。请先在终端执行 dws auth login".to_string()
                } else {
                    format!("钉钉未登录（{detail}）。请先在终端执行 dws auth login")
                }
            }
            Error::Cli { message, .. } => message.clone(),
            Error::Unexpected(raw) => format!("dws 返回了无法识别的输出：{}", shorten(raw, 200)),
            Error::Timeout(secs) => format!("dws 执行超时（{secs} 秒）"),
            Error::Spawn(err) => format!("启动 dws 失败：{err}"),
        }
    }
}

/// 登录态。`inconclusive` 表示本地快照读不出来（dws 的 readonly 语义），
/// 这种时候不要急着报「未登录」，让真正的发送去撞出准确错误。
#[derive(Debug, Clone)]
pub struct AuthStatus {
    pub authenticated: bool,
    pub message: String,
    pub inconclusive: bool,
}

/// 找到 dws 可执行文件。
///
/// 顺序：`WS_DWS_PATH` 显式覆盖 → 平台候选路径（pnpm/HOME 安装的 Go 二进制优先，
/// 其次才是 PATH 上的包装脚本）。
pub fn locate() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("WS_DWS_PATH") {
        let path = PathBuf::from(path);
        if path.is_file() {
            return Some(path);
        }
    }
    platform::candidates().into_iter().find(|path| path.is_file())
}

/// 读版本号；读不出来就返回 `None`，不当作错误——版本只用于展示。
pub fn version(bin: &Path) -> Option<String> {
    let args = ["version", "--format", "json"];
    let output = run(bin, &args, TEXT_TIMEOUT).ok()?;
    let value = extract_json(&output.stdout)?;
    value
        .get("version")
        .and_then(|value| value.as_str())
        .map(str::to_string)
}

/// 查登录态（只读本地快照，不触发刷新，不会卡认证锁）。
pub fn auth_status(bin: &Path) -> Result<AuthStatus, Error> {
    let args = ["auth", "status", "--readonly", "--format", "json"];
    let output = run(bin, &args, TEXT_TIMEOUT)?;
    let value = extract_json(&output.stdout).ok_or_else(|| Error::Unexpected(output.stdout.clone()))?;

    let authenticated = value
        .get("authenticated")
        .and_then(|value| value.as_bool())
        .unwrap_or(false);
    let message = value
        .get("message")
        .and_then(|value| value.as_str())
        .unwrap_or_default()
        .to_string();
    // 只读模式用非空 reason 表示「结果不确定」，不能当成已登出；
    // dws 在确定未登录时给的是「未登录」这句话。
    let inconclusive = !authenticated && !message.trim().is_empty() && !message.contains("未登录");

    Ok(AuthStatus {
        authenticated,
        message,
        inconclusive,
    })
}

/// 以当前登录用户身份发一条 Markdown 群消息。
pub fn send_markdown(
    bin: &Path,
    chat_id: &str,
    title: &str,
    content: &str,
    ai_tag: bool,
) -> Result<(), Error> {
    ensure_authenticated(bin)?;
    let args = markdown_args(chat_id, title, content, ai_tag);
    let output = run(bin, &args, TEXT_TIMEOUT)?;
    ensure_success(&output)
}

/// 以当前登录用户身份把本地文件发到群（钉钉显示为可下载附件）。
pub fn send_file(bin: &Path, chat_id: &str, file: &Path, ai_tag: bool) -> Result<(), Error> {
    ensure_authenticated(bin)?;
    let args = file_args(chat_id, file, ai_tag);
    let output = run(bin, &args, FILE_TIMEOUT)?;
    ensure_success(&output)
}

/// 搜到的群。
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct GroupOption {
    pub id: String,
    pub name: String,
}

/// 按关键词搜群（只读）。返回空列表表示没搜到，不是错误。
pub fn search_groups(bin: &Path, query: &str) -> Result<Vec<GroupOption>, Error> {
    ensure_authenticated(bin)?;
    let args = search_args(query);
    let output = run(bin, &args, TEXT_TIMEOUT)?;
    ensure_success(&output)?;
    let value =
        extract_json(&output.stdout).ok_or_else(|| Error::Unexpected(output.stdout.clone()))?;
    Ok(parse_groups(&value))
}

/// `chat search` 的参数（纯函数）。
pub fn search_args(query: &str) -> Vec<String> {
    vec![
        "chat".into(),
        "search".into(),
        "--query".into(),
        query.into(),
        "--limit".into(),
        "30".into(),
        "--format".into(),
        "json".into(),
    ]
}

/// 从搜索结果里抠出 `{id, name}`。
///
/// 不假定响应结构：`dws schema` 不提供响应 schema，不同版本把列表放在
/// `result` / `data.list` / 顶层数组里都见过。这里递归扫描，凡是同时带
/// 「会话 ID」和「名字」字段的对象都算一个候选，按 ID 去重。
pub fn parse_groups(value: &serde_json::Value) -> Vec<GroupOption> {
    let mut out: Vec<GroupOption> = Vec::new();
    collect_groups(value, &mut out);
    out
}

fn collect_groups(value: &serde_json::Value, out: &mut Vec<GroupOption>) {
    match value {
        serde_json::Value::Object(map) => {
            if let Some(option) = group_from_object(map) {
                if !out.iter().any(|existing| existing.id == option.id) {
                    out.push(option);
                }
            }
            for child in map.values() {
                collect_groups(child, out);
            }
        }
        serde_json::Value::Array(items) => {
            for item in items {
                collect_groups(item, out);
            }
        }
        _ => {}
    }
}

fn group_from_object(
    map: &serde_json::Map<String, serde_json::Value>,
) -> Option<GroupOption> {
    let mut id: Option<String> = None;
    let mut name: Option<String> = None;
    for (key, value) in map {
        let lower = key.to_ascii_lowercase();
        let Some(text) = value.as_str().map(str::trim).filter(|text| !text.is_empty()) else {
            continue;
        };
        if id.is_none() && (lower == "openconversationid" || lower.ends_with("conversationid")) {
            id = Some(text.to_string());
        }
        if name.is_none()
            && matches!(
                lower.as_str(),
                "conversationtitle" | "groupname" | "title" | "name"
            )
        {
            name = Some(text.to_string());
        }
    }
    Some(GroupOption { id: id?, name: name? })
}

/// 发送前的登录检查。不确定时放行，让真正的命令给出准确错误。
fn ensure_authenticated(bin: &Path) -> Result<(), Error> {
    match auth_status(bin) {
        Ok(status) if status.authenticated || status.inconclusive => Ok(()),
        Ok(status) => Err(Error::NotLoggedIn(status.message)),
        // 状态查不出来不阻塞发送（可能是版本差异），交给发送本身报错
        Err(Error::Unexpected(_)) => Ok(()),
        Err(err) => Err(err),
    }
}

/// `chat message send` 的参数（纯函数，单测覆盖）。
pub fn markdown_args(chat_id: &str, title: &str, content: &str, ai_tag: bool) -> Vec<String> {
    vec![
        "chat".into(),
        "message".into(),
        "send".into(),
        "--conversation-id".into(),
        chat_id.into(),
        "--title".into(),
        title.into(),
        "--content".into(),
        content.into(),
        "--format".into(),
        "json".into(),
        // stdin 是 null，任何交互提示都会把进程挂住；-y 直接跳过
        "--yes".into(),
        ai_tag_flag(ai_tag),
    ]
}

/// `chat message send --msg-type file` 的参数（纯函数，单测覆盖）。
pub fn file_args(chat_id: &str, file: &Path, ai_tag: bool) -> Vec<String> {
    vec![
        "chat".into(),
        "message".into(),
        "send".into(),
        "--conversation-id".into(),
        chat_id.into(),
        "--msg-type".into(),
        "file".into(),
        "--file".into(),
        file.to_string_lossy().to_string(),
        "--format".into(),
        "json".into(),
        "--yes".into(),
        ai_tag_flag(ai_tag),
        // 文件直传比普通请求慢，显式给足时间（秒）
        "--timeout".into(),
        "300".into(),
    ]
}

/// 显式传布尔值，避免依赖 dws 的默认值。
fn ai_tag_flag(ai_tag: bool) -> String {
    format!("--ai-tag={ai_tag}")
}

/// 执行 dws。stdout / stderr 分开收集：stdout 是 JSON 信封，stderr 是进度日志。
pub fn run(bin: &Path, args: &[impl AsRef<std::ffi::OsStr>], timeout: Duration) -> Result<Output, Error> {
    let mut command = Command::new(bin);
    command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    // 凡输出要被解析的子进程都钉死 C locale（第 8 节）
    crate::process::apply_c_locale(&mut command);
    platform::tune(&mut command);

    let mut child = command.spawn().map_err(|err| match err.kind() {
        std::io::ErrorKind::NotFound => Error::NotInstalled,
        _ => Error::Spawn(err.to_string()),
    })?;

    let stdout_reader = child.stdout.take().map(drain_pipe);
    let stderr_reader = child.stderr.take().map(drain_pipe);

    let deadline = Instant::now() + timeout;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                let stdout = join_pipe(stdout_reader);
                let stderr = join_pipe(stderr_reader);
                return Ok(Output {
                    stdout,
                    stderr,
                    code: status.code(),
                });
            }
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(Error::Timeout(timeout.as_secs()));
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            Err(err) => return Err(Error::Spawn(err.to_string())),
        }
    }
}

#[derive(Debug)]
pub struct Output {
    pub stdout: String,
    pub stderr: String,
    pub code: Option<i32>,
}

/// 校验 dws 的 JSON 信封；失败时把它的错误文案透出来。
fn ensure_success(output: &Output) -> Result<(), Error> {
    let Some(value) = extract_json(&output.stdout) else {
        return Err(Error::Unexpected(format!(
            "{}{}",
            output.stdout,
            output.stderr
        )));
    };

    let ok = value.get("ok").and_then(|value| value.as_bool());
    let outcome = value.get("outcome").and_then(|value| value.as_str());
    if ok == Some(false) || outcome == Some("failure") {
        let error = value.get("error");
        let message = error
            .and_then(|error| error.get("message"))
            .and_then(|message| message.as_str())
            .map(str::to_string)
            .or_else(|| {
                value
                    .get("message")
                    .and_then(|message| message.as_str())
                    .map(str::to_string)
            })
            .unwrap_or_else(|| "dws 返回失败".to_string());
        let code = error
            .and_then(|error| error.get("exit_code"))
            .and_then(|code| code.as_i64())
            .or(output.code.map(i64::from));
        return Err(Error::Cli { code, message });
    }

    // 没有 ok 字段（老版本可能只返回 result），按退出码判断
    if output.code.unwrap_or(0) != 0 {
        return Err(Error::Cli {
            code: output.code.map(i64::from),
            message: shorten(output.stderr.trim(), 300),
        });
    }
    Ok(())
}

/// 从可能夹着日志的 stdout 里取出第一个 JSON 值。
fn extract_json(raw: &str) -> Option<serde_json::Value> {
    let start = raw.find('{')?;
    let mut stream =
        serde_json::Deserializer::from_str(&raw[start..]).into_iter::<serde_json::Value>();
    stream.next()?.ok()
}

fn drain_pipe<R: Read + Send + 'static>(mut pipe: R) -> std::thread::JoinHandle<String> {
    std::thread::spawn(move || {
        let mut buffer = Vec::new();
        let _ = pipe.read_to_end(&mut buffer);
        String::from_utf8_lossy(&buffer).to_string()
    })
}

fn join_pipe(handle: Option<std::thread::JoinHandle<String>>) -> String {
    handle
        .map(|handle| handle.join().unwrap_or_default())
        .unwrap_or_default()
}

fn shorten(text: &str, max_chars: usize) -> String {
    let trimmed = text.trim();
    if trimmed.chars().count() <= max_chars {
        return trimmed.to_string();
    }
    let mut out: String = trimmed.chars().take(max_chars).collect();
    out.push('…');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markdown_args_are_non_interactive_and_unbadged() {
        let args = markdown_args("cid123", "标题", "正文", false);
        assert_eq!(args[0], "chat");
        assert!(args.contains(&"cid123".to_string()));
        assert!(args.contains(&"--conversation-id".to_string()));
        assert!(args.contains(&"--yes".to_string()));
        assert!(args.contains(&"--ai-tag=false".to_string()), "{args:?}");
        // 内容里有换行也不能被拼进 shell：这里是参数数组，原样传递
        assert_eq!(args.iter().filter(|arg| *arg == "正文").count(), 1);
    }

    #[test]
    fn ai_tag_flag_is_explicit_both_ways() {
        assert!(markdown_args("c", "t", "b", true).contains(&"--ai-tag=true".to_string()));
        assert!(markdown_args("c", "t", "b", false).contains(&"--ai-tag=false".to_string()));
        assert!(file_args("c", Path::new("/tmp/a.zip"), true).contains(&"--ai-tag=true".to_string()));
    }

    #[test]
    fn file_args_use_msg_type_file_and_long_timeout() {
        let args = file_args("cid123", Path::new("/tmp/out/发布包.zip"), true);
        assert!(args.contains(&"--msg-type".to_string()));
        assert!(args.contains(&"file".to_string()));
        assert!(args.contains(&"/tmp/out/发布包.zip".to_string()));
        assert!(args.contains(&"--timeout".to_string()));
        assert!(args.contains(&"300".to_string()));
    }

    #[test]
    fn envelope_failure_becomes_cli_error() {
        let output = Output {
            stdout: r#"{"ok":false,"outcome":"failure","error":{"exit_code":5,"message":"未登录"}}"#
                .to_string(),
            stderr: String::new(),
            code: Some(5),
        };
        let err = ensure_success(&output).unwrap_err();
        match err {
            Error::Cli { message, code } => {
                assert_eq!(message, "未登录");
                assert_eq!(code, Some(5));
            }
            other => panic!("unexpected: {other:?}"),
        }
    }

    #[test]
    fn envelope_success_passes() {
        let output = Output {
            stdout: r#"{"ok":true,"outcome":"success","result":{"openTaskId":"t1"}}"#.to_string(),
            stderr: String::new(),
            code: Some(0),
        };
        assert!(ensure_success(&output).is_ok());
    }

    #[test]
    fn non_json_output_is_reported_not_swallowed() {
        let output = Output {
            stdout: "panic: nil pointer".to_string(),
            stderr: "boom".to_string(),
            code: Some(2),
        };
        let err = ensure_success(&output).unwrap_err();
        match err {
            Error::Unexpected(text) => assert!(text.contains("panic"), "{text}"),
            other => panic!("unexpected: {other:?}"),
        }
    }

    #[test]
    fn extract_json_skips_leading_log_lines() {
        let raw = "some log line\n{\"ok\":true}\ntrailing";
        let value = extract_json(raw).expect("应能取出 JSON");
        assert_eq!(value["ok"], true);
    }

    #[test]
    fn error_messages_are_actionable() {
        assert!(Error::NotInstalled.user_message().contains("dingtalk-workspace-cli"));
        assert!(Error::NotLoggedIn(String::new())
            .user_message()
            .contains("dws auth login"));
        assert!(Error::Timeout(360).user_message().contains("360"));
    }

/// 用一段 shell 脚本冒充 dws，验证「参数怎么传、信封怎么解、超时怎么杀」。
/// 只覆盖 unix：Windows 上跑的是 .exe，脚本替身不通用。
#[cfg(unix)]
mod fake_binary_tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn write_script(dir: &Path, body: &str) -> PathBuf {
        let path = dir.join("dws");
        std::fs::write(&path, body).unwrap();
        let mut perms = std::fs::metadata(&path).unwrap().permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&path, perms).unwrap();
        path
    }

    const AUTH_OK: &str = r#"if [ "$1" = "auth" ]; then
  echo '{"authenticated":true,"message":""}'
  exit 0
fi
"#;

    #[test]
    fn success_envelope_returns_ok() {
        let dir = tempfile::tempdir().unwrap();
        let bin = write_script(
            dir.path(),
            &format!(
                "#!/bin/sh\n{AUTH_OK}echo '{{\"ok\":true,\"outcome\":\"success\"}}'\nexit 0\n"
            ),
        );
        send_markdown(&bin, "cid", "标题", "正文", false).expect("应发送成功");
    }

    #[test]
    fn failure_envelope_surfaces_dws_message() {
        let dir = tempfile::tempdir().unwrap();
        let bin = write_script(
            dir.path(),
            &format!(
                "#!/bin/sh\n{AUTH_OK}echo '{{\"ok\":false,\"outcome\":\"failure\",\"error\":{{\"message\":\"群不存在\",\"exit_code\":7}}}}'\nexit 7\n"
            ),
        );
        let err = send_markdown(&bin, "cid", "标题", "正文", false).unwrap_err();
        match err {
            Error::Cli { message, code } => {
                assert_eq!(message, "群不存在");
                assert_eq!(code, Some(7));
            }
            other => panic!("unexpected: {other:?}"),
        }
    }

    #[test]
    fn not_logged_in_is_caught_before_sending() {
        let dir = tempfile::tempdir().unwrap();
        let bin = write_script(
            dir.path(),
            "#!/bin/sh\necho '{\"authenticated\":false,\"message\":\"未登录\"}'\nexit 0\n",
        );
        let err = send_markdown(&bin, "cid", "标题", "正文", false).unwrap_err();
        assert!(matches!(err, Error::NotLoggedIn(_)), "{err:?}");
        assert!(err.user_message().contains("dws auth login"));
    }

    #[test]
    fn hanging_binary_is_killed_on_timeout() {
        let dir = tempfile::tempdir().unwrap();
        let bin = write_script(dir.path(), "#!/bin/sh\nsleep 5\n");
        let err = run(&bin, &["whatever"], Duration::from_millis(200)).unwrap_err();
        assert!(matches!(err, Error::Timeout(_)), "{err:?}");
    }

    #[test]
    fn missing_binary_reports_not_installed() {
        let err = run(
            Path::new("/tmp/definitely-not-a-dws-binary"),
            &["version"],
            Duration::from_secs(1),
        )
        .unwrap_err();
        assert!(matches!(err, Error::NotInstalled), "{err:?}");
    }

    #[test]
    fn file_send_passes_path_through_argv() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("发布包.zip");
        std::fs::write(&file, b"zip").unwrap();
        // 脚本把收到的参数写到 argv.txt，供断言
        let argv_log = dir.path().join("argv.txt");
        let bin = write_script(
            dir.path(),
            &format!(
                "#!/bin/sh\nif [ \"$1\" = \"auth\" ]; then echo '{{\"authenticated\":true,\"message\":\"\"}}'; exit 0; fi\nprintf '%s\\n' \"$@\" > {}\necho '{{\"ok\":true}}'\nexit 0\n",
                argv_log.display()
            ),
        );
        send_file(&bin, "cid", &file, false).expect("应发送成功");
        let argv = std::fs::read_to_string(&argv_log).unwrap();
        assert!(argv.contains("--msg-type\nfile"), "{argv}");
        assert!(argv.contains("发布包.zip"), "{argv}");
    }
}


    #[test]
    fn parses_groups_from_result_array() {
        let value: serde_json::Value = serde_json::from_str(
            r#"{"ok":true,"result":[{"openConversationId":"cid1","conversationTitle":"项目冲刺群"}]}"#,
        )
        .unwrap();
        let groups = parse_groups(&value);
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].id, "cid1");
        assert_eq!(groups[0].name, "项目冲刺群");
    }

    #[test]
    fn parses_groups_from_nested_list_and_dedupes() {
        let value: serde_json::Value = serde_json::from_str(
            r#"{"data":{"list":[
                {"openConversationId":"cid2","title":"另一个群","conversationType":"INTERNAL"},
                {"openConversationId":"cid2","title":"另一个群"},
                {"conversationId":"cid3","name":"普通群"}
            ]}}"#,
        )
        .unwrap();
        let groups = parse_groups(&value);
        let ids: Vec<&str> = groups.iter().map(|group| group.id.as_str()).collect();
        assert_eq!(ids, vec!["cid2", "cid3"]);
    }

    #[test]
    fn ignores_objects_without_id_or_name() {
        let value: serde_json::Value =
            serde_json::from_str(r#"{"result":[{"openConversationId":"cid9"},{"title":"只有名字"}]}"#)
                .unwrap();
        assert!(parse_groups(&value).is_empty());
    }

    #[test]
    fn search_args_are_read_only_and_capped() {
        let args = search_args("项目");
        assert_eq!(args[0], "chat");
        assert_eq!(args[1], "search");
        assert!(args.contains(&"--limit".to_string()));
        // 搜索是只读命令，不需要 --yes
        assert!(!args.contains(&"--yes".to_string()));
    }
}
