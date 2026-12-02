//! Risen OA 多账号：加密落盘、增删改、登录时间。
//!
//! 账号密码是用户隐私数据，整份 JSON 走 `crypto` 的 `v1.` 信封加密；
//! 前端只能拿到 [`OaAccountPublic`]，密码不出后端。

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use tauri::AppHandle;

const FILE_NAME: &str = "oa-accounts.json";
const STORE_VERSION: u32 = 1;

/// 后端内部账号（含密码），不实现 Debug，避免误打印。
#[derive(Clone, Serialize, Deserialize)]
pub struct OaAccount {
    pub id: String,
    pub username: String,
    pub password: String,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub last_login_at: Option<String>,
}

/// 给前端的账号信息，不含密码。
#[derive(Debug, Clone, Serialize)]
pub struct OaAccountPublic {
    pub id: String,
    pub username: String,
    pub label: String,
    pub last_login_at: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct OaAccountInput {
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default)]
    pub username: String,
    /// 编辑时留空表示不修改
    #[serde(default)]
    pub password: Option<String>,
    #[serde(default)]
    pub label: Option<String>,
}

#[derive(Serialize, Deserialize, Default)]
struct StoreFile {
    #[serde(default)]
    version: u32,
    #[serde(default)]
    accounts: Vec<OaAccount>,
}

fn store_path(app: &AppHandle) -> Result<PathBuf, String> {
    Ok(crate::config::data_dir(app)?.join(FILE_NAME))
}

fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let tmp = path.with_file_name(format!(".{FILE_NAME}.{}.tmp", std::process::id()));
    std::fs::write(&tmp, bytes).map_err(|err| format!("写入账号文件失败: {err}"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600));
    }
    std::fs::rename(&tmp, path).map_err(|err| {
        let _ = std::fs::remove_file(&tmp);
        format!("保存账号文件失败: {err}")
    })
}

pub fn load(app: &AppHandle) -> Result<Vec<OaAccount>, String> {
    let path = store_path(app)?;
    if !path.exists() {
        return Ok(Vec::new());
    }
    let envelope = std::fs::read_to_string(&path)
        .map_err(|err| format!("读取账号文件失败: {err}"))?;
    let plain = crate::crypto::decrypt_str(app, envelope.trim())
        .map_err(|err| format!("解密账号文件失败（主密钥变化或文件损坏）: {err}"))?;
    let file: StoreFile =
        serde_json::from_str(&plain).map_err(|err| format!("账号文件格式非法: {err}"))?;
    Ok(file.accounts)
}

pub fn save(app: &AppHandle, accounts: &[OaAccount]) -> Result<(), String> {
    let file = StoreFile {
        version: STORE_VERSION,
        accounts: accounts.to_vec(),
    };
    let plain = serde_json::to_string(&file).map_err(|err| format!("序列化账号失败: {err}"))?;
    let envelope = crate::crypto::encrypt_str(app, &plain)
        .map_err(|err| format!("加密账号文件失败: {err}"))?;
    write_atomic(&store_path(app)?, envelope.as_bytes())
}

pub fn public(accounts: &[OaAccount]) -> Vec<OaAccountPublic> {
    accounts
        .iter()
        .map(|account| OaAccountPublic {
            id: account.id.clone(),
            username: account.username.clone(),
            label: account.label.clone(),
            last_login_at: account.last_login_at.clone(),
        })
        .collect()
}

pub fn find(app: &AppHandle, id: &str) -> Result<OaAccount, String> {
    load(app)?
        .into_iter()
        .find(|account| account.id == id)
        .ok_or_else(|| "账号不存在".to_string())
}

pub fn upsert(app: &AppHandle, input: &OaAccountInput) -> Result<Vec<OaAccountPublic>, String> {
    let mut accounts = load(app)?;
    apply_input(&mut accounts, input)?;
    save(app, &accounts)?;
    Ok(public(&accounts))
}

pub fn delete(app: &AppHandle, id: &str) -> Result<Vec<OaAccountPublic>, String> {
    let mut accounts = load(app)?;
    let before = accounts.len();
    accounts.retain(|account| account.id != id);
    if accounts.len() == before {
        return Err("账号不存在".to_string());
    }
    save(app, &accounts)?;
    Ok(public(&accounts))
}

pub fn mark_logged_in(app: &AppHandle, id: &str) -> Result<(), String> {
    let mut accounts = load(app)?;
    let account = accounts
        .iter_mut()
        .find(|account| account.id == id)
        .ok_or_else(|| "账号不存在".to_string())?;
    account.last_login_at = Some(crate::util::time::now_local_rfc3339());
    save(app, &accounts)
}

/// 纯逻辑：新增/编辑账号并做校验。
fn apply_input(accounts: &mut Vec<OaAccount>, input: &OaAccountInput) -> Result<(), String> {
    let username = input.username.trim();
    if username.is_empty() {
        return Err("账号不能为空".to_string());
    }
    let label = input.label.as_deref().unwrap_or("").trim().to_string();
    let editing = input.id.as_deref().map(str::trim).filter(|id| !id.is_empty());

    if let Some(id) = editing {
        let index = accounts
            .iter()
            .position(|account| account.id == id)
            .ok_or_else(|| "账号不存在".to_string())?;
        if accounts
            .iter()
            .enumerate()
            .any(|(other, account)| other != index && account.username == username)
        {
            return Err(format!("账号 {username} 已存在"));
        }
        let account = &mut accounts[index];
        account.username = username.to_string();
        if let Some(password) = input.password.as_deref() {
            if !password.is_empty() {
                account.password = password.to_string();
            }
        }
        account.label = label;
    } else {
        if accounts
            .iter()
            .any(|account| account.username == username)
        {
            return Err(format!("账号 {username} 已存在"));
        }
        let password = input
            .password
            .as_deref()
            .filter(|password| !password.is_empty())
            .ok_or_else(|| "密码不能为空".to_string())?;
        accounts.push(OaAccount {
            id: uuid::Uuid::new_v4().to_string(),
            username: username.to_string(),
            password: password.to_string(),
            label,
            last_login_at: None,
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input(username: &str, password: Option<&str>, id: Option<&str>) -> OaAccountInput {
        OaAccountInput {
            id: id.map(str::to_string),
            username: username.to_string(),
            password: password.map(str::to_string),
            label: Some("备注".to_string()),
        }
    }

    #[test]
    fn add_requires_password_and_unique_username() {
        let mut accounts = Vec::new();
        apply_input(&mut accounts, &input("alice", Some("p1"), None)).unwrap();
        assert_eq!(accounts.len(), 1);
        assert!(apply_input(&mut accounts, &input("alice", Some("p2"), None)).is_err());
        assert!(apply_input(&mut accounts, &input("bob", None, None)).is_err());
        assert!(apply_input(&mut accounts, &input("  ", Some("p"), None)).is_err());
    }

    #[test]
    fn edit_keeps_password_when_blank() {
        let mut accounts = Vec::new();
        apply_input(&mut accounts, &input("alice", Some("p1"), None)).unwrap();
        let id = accounts[0].id.clone();
        apply_input(&mut accounts, &input("alice2", Some(""), Some(&id))).unwrap();
        assert_eq!(accounts[0].username, "alice2");
        assert_eq!(accounts[0].password, "p1");
        apply_input(&mut accounts, &input("alice2", Some("p2"), Some(&id))).unwrap();
        assert_eq!(accounts[0].password, "p2");
    }

    #[test]
    fn edit_rejects_duplicate_and_missing_id() {
        let mut accounts = Vec::new();
        apply_input(&mut accounts, &input("alice", Some("p1"), None)).unwrap();
        apply_input(&mut accounts, &input("bob", Some("p1"), None)).unwrap();
        let bob_id = accounts[1].id.clone();
        assert!(apply_input(&mut accounts, &input("alice", Some("p"), Some(&bob_id))).is_err());
        assert!(apply_input(&mut accounts, &input("alice", Some("p"), Some("missing"))).is_err());
    }

    #[test]
    fn public_never_contains_password() {
        let mut accounts = Vec::new();
        apply_input(&mut accounts, &input("alice", Some("secret"), None)).unwrap();
        let json = serde_json::to_string(&public(&accounts)).unwrap();
        assert!(!json.contains("secret"));
        assert!(!json.contains("password"));
        assert!(json.contains("alice"));
    }
}
