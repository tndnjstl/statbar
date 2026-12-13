//! 로그인할 때 자동 실행 (그 사용자만): HKCU\Software\Microsoft\Windows\CurrentVersion\Run 의 "StatBar".
//! 처음 실행하면 켜 두고(HKCU\Software\StatBar\Initialized 로 한 번만), 이후엔 메뉴로 끄고 켠다.

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::ERROR_SUCCESS;
use windows::Win32::System::Registry::{RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW, HKEY_CURRENT_USER, REG_DWORD, REG_SZ, RRF_RT_REG_DWORD, RRF_RT_REG_SZ};

const RUN: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
const NAME: PCWSTR = w!("StatBar");
const OWN: PCWSTR = w!("Software\\StatBar");

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn exe_command() -> Option<Vec<u16>> {
    let exe = std::env::current_exe().ok()?;
    Some(wide(&format!("\"{}\"", exe.display())))
}

pub fn enabled() -> bool {
    let mut size = 0u32;
    unsafe { RegGetValueW(HKEY_CURRENT_USER, RUN, NAME, RRF_RT_REG_SZ, None, None, Some(&mut size)) == ERROR_SUCCESS }
}

pub fn set(on: bool) -> bool {
    unsafe {
        if on {
            let Some(cmd) = exe_command() else { return false };
            RegSetKeyValueW(HKEY_CURRENT_USER, RUN, NAME, REG_SZ.0, Some(cmd.as_ptr() as *const _), (cmd.len() * 2) as u32) == ERROR_SUCCESS
        } else {
            let r = RegDeleteKeyValueW(HKEY_CURRENT_USER, RUN, NAME);
            r == ERROR_SUCCESS || !enabled()
        }
    }
}

/// 처음 실행이면 자동 실행을 켠다. 이미 켜져 있으면 경로를 지금 exe 로 맞춘다 (옮겨 설치한 경우).
pub fn first_run() {
    unsafe {
        let mut v = 0u32;
        let mut size = 4u32;
        let initialized =
            RegGetValueW(HKEY_CURRENT_USER, OWN, w!("Initialized"), RRF_RT_REG_DWORD, None, Some(&mut v as *mut u32 as *mut _), Some(&mut size)) == ERROR_SUCCESS;
        if !initialized {
            let ok = set(true);
            let one = 1u32;
            let _ = RegSetKeyValueW(HKEY_CURRENT_USER, OWN, w!("Initialized"), REG_DWORD.0, Some(&one as *const u32 as *const _), 4);
            crate::log::line(&format!("처음 실행: 자동 실행 {}", if ok { "켬" } else { "켜기 실패" }));
        } else if enabled() {
            set(true);
        }
    }
}
