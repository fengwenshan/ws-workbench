//! Windows 侧：Chrome 把扩展目录路径按 **UTF-16LE** 字节做哈希。
//!
//! 这一点和 macOS 不同，也是 Windows 上 bridge 页打不开的原因：按 UTF-8 算出来的 ID
//! 与 Chrome 实际注册的 ID 不一致，`chrome-extension://<id>/tabs/bridge.html` 直接 404。
//! 实测本机：路径 `C:\...\browser-extensions\risen-oa-chrome` 的 UTF-16LE 哈希
//! 得到 Chrome Preferences 里记录的 ID，UTF-8 哈希得到另一个值。

use std::path::Path;

pub(super) fn path_bytes(path: &Path) -> Vec<u8> {
    path.to_string_lossy()
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 已知向量：C:\tmp\ws-ext-test 的 SHA-256 前 16 字节映射后是 dljjmpno…
    #[test]
    fn windows_path_is_hashed_as_utf16_le() {
        assert_eq!(
            crate::oa::id::extension_id(Path::new(r"C:\tmp\ws-ext-test")),
            "dljjmpnoaedondjbkdjjphigablhiapo"
        );
    }

    /// 同一路径按 UTF-16LE 与按 UTF-8 必须得到不同结果，防止以后再退回 UTF-8
    #[test]
    fn utf16_and_utf8_seeds_differ_on_windows() {
        let path = Path::new(r"C:\tmp\ws-ext-test");
        let utf8: Vec<u8> = path.to_string_lossy().as_bytes().to_vec();
        assert_ne!(path_bytes(path), utf8);
    }

    /// 实机自检：用本机 Chrome Preferences 里每条未打包扩展（location=4）的路径，
    /// 算出来的 ID 必须等于 Chrome 记录的 ID——这是能直接抓住「UTF-8 / UTF-16 用错」的断言。
    #[test]
    #[ignore = "读本机 Chrome 配置，手动跑"]
    fn computed_id_matches_chrome_preferences() {
        let Some(profiles) = std::env::var_os("LOCALAPPDATA") else {
            return;
        };
        let root = Path::new(&profiles).join(r"Google\Chrome\User Data");
        let mut checked = 0usize;
        for name in ["Secure Preferences", "Preferences"] {
            for entry in std::fs::read_dir(&root).into_iter().flatten().flatten() {
                let text = match std::fs::read_to_string(entry.path().join(name)) {
                    Ok(text) => text,
                    Err(_) => continue,
                };
                let Ok(value) = serde_json::from_str::<serde_json::Value>(&text) else {
                    continue;
                };
                let Some(settings) = value
                    .get("extensions")
                    .and_then(|extensions| extensions.get("settings"))
                    .and_then(|settings| settings.as_object())
                else {
                    continue;
                };
                for (recorded_id, config) in settings {
                    if config.get("location").and_then(|v| v.as_u64()) != Some(4) {
                        continue;
                    }
                    let Some(path) = config.get("path").and_then(|v| v.as_str()) else {
                        continue;
                    };
                    let computed = crate::oa::id::extension_id(Path::new(path));
                    assert_eq!(
                        computed, *recorded_id,
                        "扩展路径 {path} 算出的 ID 与 Chrome 记录的不一致"
                    );
                    checked += 1;
                }
            }
        }
        eprintln!("[oa] 已对齐 {checked} 条未打包扩展 ID");
        assert!(checked > 0, "本机应至少加载过一个未打包扩展");
    }
}
