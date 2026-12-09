//! Chrome 未打包扩展 ID：扩展目录绝对路径的 SHA-256 前 16 字节，每个半字节映射到 a-p。
//!
//! 路径参与哈希的**字节形态随平台不同**（Windows 用 UTF-16LE，POSIX 用 UTF-8），
//! 由各平台文件提供；这里只做选路和 a-p 映射。

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "windows")]
mod windows;

#[cfg(target_os = "macos")]
use macos::path_bytes;
#[cfg(target_os = "windows")]
use windows::path_bytes;

use sha2::{Digest, Sha256};

/// 由扩展目录的规范化绝对路径算出 Chrome 的未打包扩展 ID。
pub fn extension_id(canonical_path: &std::path::Path) -> String {
    map_digest(&Sha256::digest(path_bytes(canonical_path)))
}

/// SHA-256 前 16 字节的每个 nibble 映射到 a-p（Chrome 的 `crx_file::id_util::GenerateId`）。
fn map_digest(digest: &[u8]) -> String {
    let mut id = String::with_capacity(32);
    for byte in &digest[..16] {
        id.push((b'a' + (byte >> 4)) as char);
        id.push((b'a' + (byte & 0x0f)) as char);
    }
    id
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 映射规则：每字节的高半字节、低半字节各映射一个 a-p 字母
    #[test]
    fn digest_maps_nibbles_to_a_to_p() {
        assert_eq!(map_digest(&[0u8; 32]), "a".repeat(32));
        assert_eq!(map_digest(&[0xffu8; 32]), "p".repeat(32));

        let mut digest = [0u8; 32];
        digest[..8].copy_from_slice(&[0x01, 0x23, 0x45, 0x67, 0x89, 0xab, 0xcd, 0xef]);
        assert_eq!(map_digest(&digest), format!("abcdefghijklmnop{}", "a".repeat(16)));
    }
}
