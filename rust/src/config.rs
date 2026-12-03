//! %APPDATA%\IsaacSync\config.json, the same file Isaac Sync 1.x used, so a 1.x login keeps working.
//! The password is DPAPI-encrypted for this Windows user (same format as .NET ProtectedData).
use base64::{engine::general_purpose::STANDARD as B64, Engine};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use windows_sys::Win32::Security::Cryptography::{CryptProtectData, CryptUnprotectData, CRYPT_INTEGER_BLOB};

pub fn dir() -> PathBuf { PathBuf::from(std::env::var("APPDATA").unwrap_or_default()).join("IsaacSync") }

#[derive(Serialize, Deserialize, Default, Clone)]
#[serde(rename_all = "PascalCase")]
pub struct Config {
    #[serde(default)]
    pub user: String,
    #[serde(default)]
    pub password_protected: String,
    #[serde(default)]
    pub game_exe: String,
    /// parts this PC doesn't sync, e.g. "run2" or "progress1" (see sync::part_of)
    #[serde(default)]
    pub skip: Vec<String>,
}

impl Config {
    pub fn load() -> Self {
        std::fs::read_to_string(dir().join("config.json")).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
    }

    pub fn save(&self) {
        let _ = std::fs::create_dir_all(dir());
        let _ = std::fs::write(dir().join("config.json"), serde_json::to_string_pretty(self).unwrap_or_default());
    }

    pub fn password(&self) -> String {
        B64.decode(&self.password_protected).ok().and_then(|b| dpapi(&b, false)).and_then(|b| String::from_utf8(b).ok()).unwrap_or_default()
    }

    pub fn set_password(&mut self, p: &str) {
        self.password_protected = dpapi(p.as_bytes(), true).map(|b| B64.encode(b)).unwrap_or_default();
    }
}

fn dpapi(data: &[u8], protect: bool) -> Option<Vec<u8>> {
    unsafe {
        let input = CRYPT_INTEGER_BLOB { cbData: data.len() as u32, pbData: data.as_ptr() as *mut u8 };
        let mut out = CRYPT_INTEGER_BLOB { cbData: 0, pbData: std::ptr::null_mut() };
        use std::ptr::null;
        let ok = if protect {
            CryptProtectData(&input, null(), null(), null(), null(), 0, &mut out)
        } else {
            CryptUnprotectData(&input, std::ptr::null_mut(), null(), null(), null(), 0, &mut out)
        };
        if ok == 0 { return None; }
        let v = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
        windows_sys::Win32::Foundation::LocalFree(out.pbData as _);
        Some(v)
    }
}
