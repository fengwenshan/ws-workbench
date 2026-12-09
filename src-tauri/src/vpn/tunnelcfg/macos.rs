//! macOS：接口地址与 MTU 由 vpnc shell 脚本里的 `ifconfig` 就地配置。
//!
//! 那是系统自带命令、毫秒级，没有单独一次 `netsh` 那样的进程启动开销，
//! 所以这里不做任何事 —— 保留这个文件是为了让门面在两个平台上有同一组入口。

use super::TunnelConfig;

pub fn configure(_cfg: &TunnelConfig) -> Result<(), String> {
    Ok(())
}
