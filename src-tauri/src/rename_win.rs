//! Windows M1 자동 시작 항목 이행 — 레지스트리를 winreg 로 직접 읽고 쓴다(`rename.rs` 의 `#[cfg(windows)] mod win`).
//!
//! - reg.exe 를 부르지 않는다: 그 출력은 콘솔 코드 페이지라 한글 사용자 폴더 경로가 깨졌고(리뷰 M1), 깨진 경로는 "사라진 경로"로 보여
//!   멀쩡한 항목을 다시 썼다. 값은 바이트(UTF-16LE) 그대로 받아 `reg_sz` 가 엄격하게 푼다 — 풀 수 없으면 아무것도 바꾸지 않는다.
//! - 판정·순서(꺼 둔 항목은 켜지 않음 · 다시 쓴 뒤 꺼 둔 승인 값 되돌리기)는 `rename::migrate_autostart_win` 한 곳 — 여기는
//!   [`WinRegistry`] 의 실제 구현(HKCU `Run` · `StartupApproved\Run`)뿐이다.

use std::path::Path;

use winreg::enums::{RegType, HKEY_CURRENT_USER, KEY_READ, KEY_SET_VALUE};
use winreg::{RegKey, RegValue};

use super::{migrate_autostart_win, reg_sz, Autostart, WinRegistry};

const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const APPROVED: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";

fn hkcu() -> RegKey {
    RegKey::predef(HKEY_CURRENT_USER)
}

/// 값의 바이트 그대로(없거나 키가 없으면 None)
fn raw(key: &str, name: &str) -> Option<RegValue> {
    hkcu().open_subkey_with_flags(key, KEY_READ).ok()?.get_raw_value(name).ok()
}

fn delete(key: &str, name: &str) -> std::io::Result<()> {
    match hkcu().open_subkey_with_flags(key, KEY_SET_VALUE)?.delete_value(name) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        r => r,
    }
}

/// 이 사용자(HKCU)의 레지스트리
struct Hkcu;

impl WinRegistry for Hkcu {
    /// REG_EXPAND_SZ 의 `%…%` 는 펼치지 않으면 경로가 아니다 — REG_SZ 만 읽는다
    fn run_value(&self, name: &str) -> Result<Option<String>, ()> {
        let Some(v) = raw(RUN, name) else { return Ok(None) };
        if v.vtype != RegType::REG_SZ {
            return Err(());
        }
        reg_sz(&v.bytes).map(Some).ok_or(())
    }

    fn approved_value(&self, name: &str) -> Option<Vec<u8>> {
        raw(APPROVED, name).map(|v| v.bytes)
    }

    fn set_approved(&mut self, name: &str, bytes: &[u8]) -> Result<(), String> {
        let value = RegValue { vtype: RegType::REG_BINARY, bytes: bytes.to_vec() };
        hkcu()
            .open_subkey_with_flags(APPROVED, KEY_SET_VALUE)
            .and_then(|k| k.set_raw_value(name, &value))
            .map_err(|e| e.to_string())
    }

    fn delete_run(&mut self, name: &str) -> Result<(), String> {
        delete(RUN, name).map_err(|e| e.to_string())
    }

    fn delete_approved(&mut self, name: &str) {
        let _ = delete(APPROVED, name);
    }
}

pub fn migrate_autostart(enable: impl FnOnce() -> Result<(), String>) -> Result<Autostart, String> {
    migrate_autostart_win(&mut Hkcu, |p| Path::new(p).exists(), |_| enable())
}
