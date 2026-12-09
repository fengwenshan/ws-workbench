//! macOS 侧：Chrome 把扩展目录路径按 UTF-8 字节做哈希（`FilePath::value()` 在 POSIX 上就是 UTF-8）。

use std::path::Path;

pub(super) fn path_bytes(path: &Path) -> Vec<u8> {
    path.to_string_lossy().as_bytes().to_vec()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 已知向量：/tmp/ws-ext-test 的 SHA-256 前 16 字节映射后是 kacbibmm…
    #[test]
    fn posix_path_is_hashed_as_utf8() {
        assert_eq!(
            crate::oa::id::extension_id(Path::new("/tmp/ws-ext-test")),
            "kacbibmmfkllokaioenfjinbppamcbdl"
        );
    }
}
