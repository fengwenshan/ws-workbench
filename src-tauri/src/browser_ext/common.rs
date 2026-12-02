//! Risen OA 浏览器插件：远端清单、下载校验、托管目录与「已加载」检测。
//!
//! 扩展文件必须以明文落在浏览器能读取的目录里，因此这里不走 `crypto` 的密文信封：
//! 它是第三方发布产物，不是用户数据。路径仍走 `config::data_dir` 的标准数据仓库回退链。

use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::Serialize;

/// 资源 id，同时是托管目录名
pub const EXT_ID: &str = "risen-oa-chrome";
/// Gitee `dist` 分支上的固定包名
pub const ZIP_NAME: &str = "risen-oa-chrome.zip";
const GITEE_REPO_DEFAULT: &str = "feng_wenshan/risen-oa-chrome";
const GITEE_BRANCH_DEFAULT: &str = "dist";
const REMOTE_TTL: Duration = Duration::from_secs(5 * 60);
const MAX_FILES: usize = 512;
const MAX_TOTAL_BYTES: u64 = 64 * 1024 * 1024;
const MAX_FILE_BYTES: u64 = 32 * 1024 * 1024;
const MAX_PREFS_BYTES: u64 = 64 * 1024 * 1024;
const MAX_ICON_BYTES: u64 = 256 * 1024;

/// 探测到的一个浏览器。
#[derive(Debug, Clone, Serialize)]
pub struct BrowserInfo {
    pub id: String,
    pub name: String,
    /// `data:image/png;base64,...`
    pub icon: Option<String>,
    /// 可执行文件；不发给前端
    #[serde(skip)]
    pub program: PathBuf,
    /// 是否支持加载 Chrome 扩展（目前只有 Chrome；Safari/Firefox 只用于登录打开）
    pub supports_extensions: bool,
}

impl BrowserInfo {
    pub fn new(
        id: &str,
        name: &str,
        program: PathBuf,
        icon: Option<String>,
        supports_extensions: bool,
    ) -> Self {
        Self {
            id: id.to_string(),
            name: name.to_string(),
            icon,
            program,
            supports_extensions,
        }
    }
}

/// 扩展卡的本地状态（`installed` 只代表已下载，`loaded_in` 才是浏览器里真的加载了）。
#[derive(Debug, Clone)]
pub struct ExtensionStatus {
    pub installed: bool,
    pub loaded_in: Vec<String>,
    pub installed_version: Option<String>,
    pub latest_version: Option<String>,
    pub update_available: bool,
    pub error: Option<String>,
    pub install_path: String,
    pub icon: Option<String>,
}

#[derive(Debug, Clone)]
pub struct RemoteExtension {
    pub version: String,
    pub zip_url: String,
}

type RemoteResult = Result<RemoteExtension, String>;
static REMOTE_CACHE: Mutex<Option<(Instant, RemoteResult)>> = Mutex::new(None);

/// `build-info.txt` 里取 `version`；未知行忽略，缺失或为空报错。
pub fn parse_build_info(text: &str) -> Result<String, String> {
    for line in text.lines() {
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        if key.trim() != "version" {
            continue;
        }
        let version = value.trim().trim_start_matches('v').trim();
        if version.is_empty() {
            return Err("build-info.txt 的 version 为空".to_string());
        }
        return Ok(version.to_string());
    }
    Err("build-info.txt 缺少 version".to_string())
}

fn env_or(key: &str, default: &str) -> String {
    std::env::var(key)
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| default.to_string())
}

/// 远端清单：Gitee raw 上的 `build-info.txt` + 固定 zip 名。
pub fn fetch_remote() -> RemoteResult {
    let base = env_or("WS_EXT_GITEE_WEB", "https://gitee.com");
    let repo = env_or("WS_EXT_GITEE_REPO", GITEE_REPO_DEFAULT);
    let branch = env_or("WS_EXT_GITEE_BRANCH", GITEE_BRANCH_DEFAULT);
    let base = base.trim_end_matches('/');
    let info_url = format!("{base}/{repo}/raw/{branch}/build-info.txt");
    let text = curl_text(&info_url)?;
    let version = parse_build_info(&text)?;
    Ok(RemoteExtension {
        version,
        zip_url: format!("{base}/{repo}/raw/{branch}/{ZIP_NAME}"),
    })
}

/// 取最新版本（5 分钟缓存；`force` 忽略缓存）。
pub fn remote(force: bool) -> RemoteResult {
    let mut guard = REMOTE_CACHE.lock().unwrap();
    if !force {
        if let Some((at, cached)) = guard.as_ref() {
            if at.elapsed() < REMOTE_TTL {
                return cached.clone();
            }
        }
    }
    let result = fetch_remote();
    *guard = Some((Instant::now(), result.clone()));
    result
}

fn curl_text(url: &str) -> Result<String, String> {
    let output = crate::process::hidden("curl")
        .args(["-sSfL", "--max-time", "8", url])
        .output()
        .map_err(|err| format!("系统缺少 curl 或无法执行: {err}"))?;
    if !output.status.success() {
        let detail = String::from_utf8_lossy(&output.stderr);
        let detail = detail.trim();
        return Err(if detail.is_empty() {
            format!("请求失败: {url}")
        } else {
            format!("请求失败: {url}（{detail}）")
        });
    }
    String::from_utf8(output.stdout).map_err(|err| format!("响应不是 UTF-8: {err}"))
}

/// 下载插件包；不落临时文件（Windows `%TEMP%` 可能不可写，`curl -o` 会退出码 23）。
pub fn download_zip(url: &str) -> Result<Vec<u8>, String> {
    let output = crate::process::hidden("curl")
        .args([
            "-sSfL",
            "--max-time",
            "120",
            "--max-filesize",
            "67108864",
            url,
        ])
        .output()
        .map_err(|err| format!("系统缺少 curl 或无法执行: {err}"))?;
    if !output.status.success() {
        let detail = String::from_utf8_lossy(&output.stderr);
        let detail = detail.trim();
        return Err(if detail.is_empty() {
            format!("下载插件包失败: {url}")
        } else {
            format!("下载插件包失败: {url}（{detail}）")
        });
    }
    if output.stdout.is_empty() {
        return Err("下载到的插件包是空文件".to_string());
    }
    Ok(output.stdout)
}

pub fn managed_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("browser-extensions").join(EXT_ID)
}

pub fn local_version(dir: &Path) -> Option<String> {
    let raw = std::fs::read_to_string(dir.join("manifest.json")).ok()?;
    let value: serde_json::Value = serde_json::from_str(&raw).ok()?;
    value
        .get("version")
        .and_then(|version| version.as_str())
        .map(str::trim)
        .filter(|version| !version.is_empty())
        .map(str::to_string)
}

fn staging_dir(data_dir: &Path) -> PathBuf {
    let parent = data_dir.join("browser-extensions");
    parent.join(format!(".staging-{EXT_ID}-{}-{}", std::process::id(), nanos()))
}

fn old_dir(data_dir: &Path) -> PathBuf {
    let parent = data_dir.join("browser-extensions");
    parent.join(format!(".old-{EXT_ID}-{}-{}", std::process::id(), nanos()))
}

fn nanos() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0)
}

/// 只接受相对、用 `/` 分隔、没有 `.` / `..` / 盘符 / 反斜杠的条目名。
pub fn is_safe_entry_name(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with('/')
        && !name.contains('\\')
        && !name.contains(':')
        && name
            .split('/')
            .all(|segment| !segment.is_empty() && segment != "." && segment != "..")
}

fn extract_zip(bytes: &[u8], dest: &Path) -> Result<(), String> {
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes))
        .map_err(|err| format!("插件包损坏: {err}"))?;
    if archive.len() > MAX_FILES {
        return Err(format!(
            "插件包文件过多（{} 个，上限 {MAX_FILES} 个）",
            archive.len()
        ));
    }
    let mut total = 0u64;
    for index in 0..archive.len() {
        let mut file = archive
            .by_index(index)
            .map_err(|err| format!("读取插件包第 {index} 个文件失败: {err}"))?;
        let name = file.name().to_string();
        if file.is_dir() || name.ends_with('/') {
            continue;
        }
        if !is_safe_entry_name(&name) {
            return Err(format!("插件包里有非法路径: {name}"));
        }
        if let Some(mode) = file.unix_mode() {
            if mode & 0o170000 == 0o120000 {
                return Err(format!("插件包里有符号链接: {name}"));
            }
        }
        if file.size() > MAX_FILE_BYTES {
            return Err(format!("插件包里的 {name} 超过 32 MiB"));
        }
        total = total.saturating_add(file.size());
        if total > MAX_TOTAL_BYTES {
            return Err("插件包解压后超过 64 MiB".to_string());
        }

        let target = dest.join(&name);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|err| format!("创建目录失败 {}: {err}", parent.display()))?;
        }
        let mut out = std::fs::File::create(&target)
            .map_err(|err| format!("写入 {} 失败: {err}", target.display()))?;
        let mut limited = (&mut file).take(MAX_FILE_BYTES + 1);
        let written = std::io::copy(&mut limited, &mut out)
            .map_err(|err| format!("解压 {name} 失败: {err}"))?;
        if written > MAX_FILE_BYTES {
            return Err(format!("插件包里的 {name} 解压后超过 32 MiB"));
        }
    }
    Ok(())
}

fn validate_manifest(dir: &Path, expected: &str) -> Result<(), String> {
    let path = dir.join("manifest.json");
    let raw = std::fs::read_to_string(&path).map_err(|_| "插件包缺少 manifest.json".to_string())?;
    let value: serde_json::Value =
        serde_json::from_str(&raw).map_err(|err| format!("manifest.json 不是合法 JSON: {err}"))?;
    if value
        .get("manifest_version")
        .and_then(|version| version.as_u64())
        != Some(3)
    {
        return Err("插件包不是 Manifest V3".to_string());
    }
    let name = value
        .get("name")
        .and_then(|name| name.as_str())
        .unwrap_or("")
        .trim();
    if name.is_empty() {
        return Err("manifest.json 缺少 name".to_string());
    }
    let version = value
        .get("version")
        .and_then(|version| version.as_str())
        .unwrap_or("")
        .trim();
    if version.is_empty() {
        return Err("manifest.json 缺少 version".to_string());
    }
    if version != expected {
        return Err(format!(
            "下载到的插件版本 v{version} 与远端最新 v{expected} 不一致，请重试"
        ));
    }
    Ok(())
}

/// 解压 → 校验 → 换目录。失败回滚，旧版本保持可用。
pub fn install_zip(data_dir: &Path, bytes: &[u8], expected: &str) -> Result<(), String> {
    let parent = data_dir.join("browser-extensions");
    std::fs::create_dir_all(&parent)
        .map_err(|err| format!("创建插件目录失败 {}: {err}", parent.display()))?;
    let staging = staging_dir(data_dir);
    let _ = std::fs::remove_dir_all(&staging);
    std::fs::create_dir_all(&staging)
        .map_err(|err| format!("创建临时目录失败 {}: {err}", staging.display()))?;

    let result = (|| -> Result<(), String> {
        extract_zip(bytes, &staging)?;
        validate_manifest(&staging, expected)?;

        let dir = managed_dir(data_dir);
        let old = old_dir(data_dir);
        if dir.exists() {
            std::fs::rename(&dir, &old).map_err(|err| {
                format!("旧版本无法移动（请关闭浏览器后重试）: {err}")
            })?;
        }
        if let Err(err) = std::fs::rename(&staging, &dir) {
            if old.exists() {
                let _ = std::fs::rename(&old, &dir);
            }
            return Err(format!("安装插件目录失败（请关闭浏览器后重试）: {err}"));
        }
        let _ = std::fs::remove_dir_all(&old);
        Ok(())
    })();

    if result.is_err() {
        let _ = std::fs::remove_dir_all(&staging);
    }
    result
}

/// 删除托管目录，顺带清理崩溃残留的 staging / old。
pub fn uninstall(data_dir: &Path) -> Result<(), String> {
    let dir = managed_dir(data_dir);
    if dir.exists() {
        std::fs::remove_dir_all(&dir).map_err(|err| {
            format!(
                "删除插件目录失败（请先关闭浏览器后重试）: {}（{err}）",
                dir.display()
            )
        })?;
    }
    let parent = data_dir.join("browser-extensions");
    if let Ok(entries) = std::fs::read_dir(&parent) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            if name.starts_with(&format!(".staging-{EXT_ID}-"))
                || name.starts_with(&format!(".old-{EXT_ID}-"))
            {
                let _ = std::fs::remove_dir_all(entry.path());
            }
        }
    }
    Ok(())
}

/// 确保托管目录是最新版本；已经是就跳过下载。返回最新远端信息。
pub fn ensure_latest(data_dir: &Path) -> Result<RemoteExtension, String> {
    let remote = remote(false)?;
    let dir = managed_dir(data_dir);
    if local_version(&dir).as_deref() == Some(remote.version.as_str()) {
        return Ok(remote);
    }
    let bytes = download_zip(&remote.zip_url)?;
    install_zip(data_dir, &bytes, &remote.version)?;
    Ok(remote)
}

/// 从 manifest 的 icons 里取最大一张，转 data URL；只允许托管目录内的相对路径。
pub fn icon_data_url(dir: &Path) -> Option<String> {
    use base64::Engine as _;

    let raw = std::fs::read_to_string(dir.join("manifest.json")).ok()?;
    let value: serde_json::Value = serde_json::from_str(&raw).ok()?;
    let icons = value.get("icons")?.as_object()?;
    let (_, relative) = icons
        .iter()
        .filter_map(|(size, path)| {
            let size = size.parse::<u64>().ok()?;
            let path = path.as_str()?;
            Some((size, path))
        })
        .max_by_key(|(size, _)| *size)?;
    if !is_safe_entry_name(relative) {
        return None;
    }
    let root = std::fs::canonicalize(dir).ok()?;
    let path = std::fs::canonicalize(dir.join(relative)).ok()?;
    if !path.starts_with(&root) {
        return None;
    }
    let meta = std::fs::metadata(&path).ok()?;
    if meta.len() > MAX_ICON_BYTES {
        return None;
    }
    let bytes = std::fs::read(&path).ok()?;
    let mime = match path
        .extension()
        .and_then(|extension| extension.to_str())
        .unwrap_or("")
        .to_ascii_lowercase()
        .as_str()
    {
        "jpg" | "jpeg" => "image/jpeg",
        _ => "image/png",
    };
    Some(format!(
        "data:{mime};base64,{}",
        base64::engine::general_purpose::STANDARD.encode(bytes)
    ))
}

fn canonical_or_self(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

fn same_path(raw: &str, target: &Path, case_insensitive: bool) -> bool {
    let left = canonical_or_self(Path::new(raw));
    let left = left.to_string_lossy();
    let right = target.to_string_lossy();
    if case_insensitive {
        left.eq_ignore_ascii_case(&right)
    } else {
        left == right
    }
}

/// 单个 Preferences JSON 里是否有「解压加载且未禁用」的目标目录。
fn prefs_json_has_extension(text: &str, target: &Path, case_insensitive: bool) -> bool {
    let Ok(value) = serde_json::from_str::<serde_json::Value>(text) else {
        return false;
    };
    let Some(settings) = value
        .get("extensions")
        .and_then(|extensions| extensions.get("settings"))
        .and_then(|settings| settings.as_object())
    else {
        return false;
    };
    for entry in settings.values() {
        if entry.get("location").and_then(|location| location.as_u64()) != Some(4) {
            continue;
        }
        let disabled = entry
            .get("disable_reasons")
            .and_then(|reasons| reasons.as_array())
            .map(|reasons| !reasons.is_empty())
            .unwrap_or(false);
        if disabled {
            continue;
        }
        let Some(path) = entry.get("path").and_then(|path| path.as_str()) else {
            continue;
        };
        if same_path(path, target, case_insensitive) {
            return true;
        }
    }
    false
}

/// 在若干浏览器 profile 根目录里找「已加载」记录。
pub fn profile_contains_path(roots: &[PathBuf], managed: &Path, case_insensitive: bool) -> bool {
    let target = canonical_or_self(managed);
    for root in roots {
        let Ok(entries) = std::fs::read_dir(root) else {
            continue;
        };
        for entry in entries.flatten() {
            let dir = entry.path();
            if !dir.is_dir() {
                continue;
            }
            for name in ["Preferences", "Secure Preferences"] {
                let file = dir.join(name);
                let Ok(meta) = std::fs::metadata(&file) else {
                    continue;
                };
                if !meta.is_file() || meta.len() > MAX_PREFS_BYTES {
                    continue;
                }
                let Ok(text) = std::fs::read_to_string(&file) else {
                    continue;
                };
                if prefs_json_has_extension(&text, &target, case_insensitive) {
                    return true;
                }
            }
        }
    }
    false
}

/// 组装扩展状态；`is_loaded(browser_id, managed_dir)` 由平台层提供。
pub fn extension_status(
    data_dir: &Path,
    browsers: &[BrowserInfo],
    force: bool,
    is_loaded: &dyn Fn(&str, &Path) -> bool,
) -> ExtensionStatus {
    let dir = managed_dir(data_dir);
    let installed_version = local_version(&dir);
    let installed = installed_version.is_some();
    let (latest_version, error) = match remote(force) {
        Ok(remote) => (Some(remote.version), None),
        Err(err) => (None, Some(err)),
    };
    let update_available = match (&installed_version, &latest_version) {
        (Some(local), Some(latest)) => crate::commands::resources::version_newer(latest, local),
        _ => false,
    };
    let loaded_in = if installed {
        browsers
            .iter()
            .filter(|browser| is_loaded(&browser.id, &dir))
            .map(|browser| browser.id.clone())
            .collect()
    } else {
        Vec::new()
    };
    ExtensionStatus {
        installed,
        loaded_in,
        installed_version,
        latest_version,
        update_available,
        error,
        install_path: dir.to_string_lossy().into_owned(),
        icon: if installed { icon_data_url(&dir) } else { None },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn test_root(name: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!(
            "ws-bext-{name}-{}-{}",
            std::process::id(),
            nanos()
        ));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        root
    }

    fn zip_with(entries: &[(&str, &[u8])]) -> Vec<u8> {
        use zip::write::SimpleFileOptions;
        let mut buffer = std::io::Cursor::new(Vec::new());
        {
            let mut writer = zip::ZipWriter::new(&mut buffer);
            let options = SimpleFileOptions::default().unix_permissions(0o644);
            for (name, bytes) in entries {
                writer.start_file(*name, options).unwrap();
                writer.write_all(bytes).unwrap();
            }
            writer.finish().unwrap();
        }
        buffer.into_inner()
    }

    fn manifest(version: &str) -> String {
        format!(
            r#"{{"manifest_version":3,"name":"Risen oa chrome","version":"{version}","icons":{{"128":"icon128.png"}}}}"#
        )
    }

    fn package(version: &str) -> Vec<u8> {
        zip_with(&[
            ("manifest.json", manifest(version).as_bytes()),
            ("icon128.png", b"\x89PNG\r\n\x1a\nicon"),
            ("static/background/index.js", b"console.log('ok')"),
        ])
    }

    #[test]
    fn parse_build_info_reads_version() {
        let text = "commit:   abc\nbranch:   main\nversion:  0.0.2\nbuilt_at: 2026-11-27\n";
        assert_eq!(parse_build_info(text).unwrap(), "0.0.2");
        assert_eq!(
            parse_build_info("  version :  v1.2.3  \n").unwrap(),
            "1.2.3"
        );
        assert_eq!(parse_build_info("version: 0.0.1").unwrap(), "0.0.1");
    }

    #[test]
    fn parse_build_info_rejects_missing_or_empty() {
        assert!(parse_build_info("commit: abc\n").unwrap_err().contains("缺少"));
        assert!(parse_build_info("version:   \n").unwrap_err().contains("为空"));
    }

    #[test]
    fn safe_entry_names() {
        assert!(is_safe_entry_name("manifest.json"));
        assert!(is_safe_entry_name("static/background/index.js"));
        for bad in ["../evil", "/abs", "C:/x", "a\\b", "a//b", "", "./x", "a/./b"] {
            assert!(!is_safe_entry_name(bad), "应拒绝 {bad:?}");
        }
    }

    #[test]
    fn install_update_and_uninstall() {
        let root = test_root("install");
        install_zip(&root, &package("0.0.1"), "0.0.1").unwrap();
        let dir = managed_dir(&root);
        assert!(dir.join("manifest.json").is_file());
        assert!(dir.join("static/background/index.js").is_file());
        assert_eq!(local_version(&dir).as_deref(), Some("0.0.1"));
        assert!(icon_data_url(&dir).unwrap().starts_with("data:image/png;base64,"));

        install_zip(&root, &package("0.0.2"), "0.0.2").unwrap();
        assert_eq!(local_version(&dir).as_deref(), Some("0.0.2"));

        let leftovers: Vec<_> = std::fs::read_dir(root.join("browser-extensions"))
            .unwrap()
            .flatten()
            .map(|entry| entry.file_name().to_string_lossy().to_string())
            .filter(|name| name.starts_with(".staging-") || name.starts_with(".old-"))
            .collect();
        assert!(leftovers.is_empty(), "不应留下临时目录: {leftovers:?}");

        uninstall(&root).unwrap();
        assert!(!dir.exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn install_rejects_version_mismatch_without_touching_existing() {
        let root = test_root("mismatch");
        install_zip(&root, &package("0.0.1"), "0.0.1").unwrap();
        let error = install_zip(&root, &package("0.0.1"), "0.0.2").unwrap_err();
        assert!(error.contains("版本"), "{error}");
        assert_eq!(local_version(&managed_dir(&root)).as_deref(), Some("0.0.1"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn install_rejects_traversal_zip() {
        let root = test_root("traversal");
        let bytes = zip_with(&[
            ("manifest.json", manifest("0.0.1").as_bytes()),
            ("../evil.js", b"x"),
        ]);
        let error = install_zip(&root, &bytes, "0.0.1").unwrap_err();
        assert!(error.contains("非法路径"), "{error}");
        assert!(!managed_dir(&root).exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn install_rejects_non_mv3() {
        let root = test_root("mv2");
        let bytes = zip_with(&[(
            "manifest.json",
            br#"{"manifest_version":2,"name":"x","version":"0.0.1"}"#,
        )]);
        let error = install_zip(&root, &bytes, "0.0.1").unwrap_err();
        assert!(error.contains("Manifest V3"), "{error}");
        let _ = std::fs::remove_dir_all(&root);
    }

    fn write_prefs(root: &Path, dir: &str, file: &str, body: &str) {
        let profile = root.join(dir);
        std::fs::create_dir_all(&profile).unwrap();
        std::fs::write(profile.join(file), body).unwrap();
    }

    #[test]
    fn profile_detection_matches_unpacked_extension() {
        let root = test_root("prefs");
        let managed = root.join("managed");
        std::fs::create_dir_all(&managed).unwrap();
        let managed_json = managed.to_string_lossy().to_string();
        let body = format!(
            r#"{{"extensions":{{"settings":{{"abc":{{"path":"{managed_json}","location":4,"disable_reasons":[]}}}}}}}}"#
        );
        let profiles = root.join("Chrome");
        write_prefs(&profiles, "Default", "Secure Preferences", &body);
        assert!(profile_contains_path(&[profiles.clone()], &managed, false));
        // 没有对应 profile 根目录时为 false
        assert!(!profile_contains_path(&[root.join("Nope")], &managed, false));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn profile_detection_ignores_store_and_disabled() {
        let root = test_root("prefs2");
        let managed = root.join("managed");
        std::fs::create_dir_all(&managed).unwrap();
        let managed_json = managed.to_string_lossy().to_string();
        let store = format!(
            r#"{{"extensions":{{"settings":{{"a":{{"path":"{managed_json}","location":5}}}}}}}}"#
        );
        let disabled = format!(
            r#"{{"extensions":{{"settings":{{"a":{{"path":"{managed_json}","location":4,"disable_reasons":[1]}}}}}}}}"#
        );
        let profiles = root.join("Chrome");
        write_prefs(&profiles, "Default", "Preferences", &store);
        write_prefs(&profiles, "Profile 1", "Preferences", &disabled);
        assert!(!profile_contains_path(&[profiles], &managed, false));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    #[ignore = "访问 Gitee 真实发布包，手动跑"]
    fn real_gitee_package_smoke() {
        let remote = fetch_remote().expect("读取 Gitee build-info 失败");
        assert!(!remote.version.is_empty());
        let bytes = download_zip(&remote.zip_url).expect("下载插件包失败");
        let root = test_root("real");
        install_zip(&root, &bytes, &remote.version).expect("安装插件包失败");
        let dir = managed_dir(&root);
        assert_eq!(
            local_version(&dir).as_deref(),
            Some(remote.version.as_str())
        );
        assert!(dir.join("manifest.json").is_file());
        assert!(icon_data_url(&dir).unwrap().starts_with("data:image/png;base64,"));

        // 模拟 Chrome 把托管目录写进 Secure Preferences（路径按 Chrome 的规范化形式）
        let profiles = root.join("Chrome");
        let canonical = std::fs::canonicalize(&dir)
            .unwrap()
            .to_string_lossy()
            .to_string();
        let body = format!(
            r#"{{"extensions":{{"settings":{{"abc":{{"path":"{canonical}","location":4,"disable_reasons":[]}}}}}}}}"#
        );
        write_prefs(&profiles, "Default", "Secure Preferences", &body);
        assert!(profile_contains_path(&[profiles], &dir, false));

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn profile_detection_is_case_insensitive_on_windows() {
        let root = test_root("prefs3");
        // 目录故意不创建：macOS 大小写不敏感文件系统会把 canonicalize 还原成真实大小写，
        // 这里要验证的是「不存在的 Windows 路径」的大小写比较分支。
        let managed = root.join("Managed");
        let upper = managed.to_string_lossy().to_uppercase();
        let body = format!(
            r#"{{"extensions":{{"settings":{{"a":{{"path":"{upper}","location":4,"disable_reasons":[]}}}}}}}}"#
        );
        let profiles = root.join("Chrome");
        write_prefs(&profiles, "Default", "Secure Preferences", &body);
        let roots = [profiles];
        assert!(profile_contains_path(&roots, &managed, true));
        assert!(!profile_contains_path(&roots, &managed, false));
        let _ = std::fs::remove_dir_all(&root);
    }
}
