//! 작업 표시줄 찾기·자리 계산·숨길 때 판단.
//!
//! - 자리: 주 작업 표시줄(`Shell_TrayWnd`)의 알림 영역(`TrayNotifyWnd`, 윈도우 11 에서도 "^" 버튼부터 시계까지의
//!   사각형을 그대로 알려 준다) 바로 왼쪽. 알림 영역을 못 찾으면 작업 표시줄 오른쪽 끝에서 300px 왼쪽.
//! - 숨김: 작업 표시줄이 없거나 안 보일 때, 자동 숨김으로 내려가 있을 때, 맨 앞 창이 화면 전체를 덮을 때
//!   (영상·게임 전체 화면 — 이때는 윈도우도 작업 표시줄을 뒤로 보낸다), 세로 작업 표시줄일 때.

use windows::core::w;
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST, MONITOR_DEFAULTTOPRIMARY};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Shell::{SHQueryUserNotificationState, QUNS_RUNNING_D3D_FULL_SCREEN};
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowExW, FindWindowW, GetClassNameW, GetForegroundWindow, GetWindow, GetWindowRect, IsWindowVisible, GW_HWNDPREV,
};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bar {
    pub hwnd: HWND,
    /// 작업 표시줄 사각형 (화면 좌표)
    pub rect: RECT,
    /// 위젯 오른쪽 끝이 올 x (알림 영역 왼쪽) — 트레이 안에 자리를 못 잡았을 때
    pub anchor: i32,
    /// 알림 영역 사각형 ("^" 버튼부터 시계·바탕 화면 보기까지). 못 찾으면 작업 표시줄 오른쪽 300px
    pub tray: RECT,
    pub dpi: u32,
}

/// 주 작업 표시줄. 없거나 숨어 있거나 세로면 None.
pub fn find() -> Option<Bar> {
    unsafe {
        let tb = FindWindowW(w!("Shell_TrayWnd"), None).ok()?;
        if !IsWindowVisible(tb).as_bool() {
            return None;
        }
        let mut rect = RECT::default();
        GetWindowRect(tb, &mut rect).ok()?;
        let (w, h) = (rect.right - rect.left, rect.bottom - rect.top);
        if w <= 0 || h <= 0 || h > w {
            return None;
        }
        // 자동 숨김으로 내려가 있으면(화면 밖으로 거의 다 나감) 숨김
        let mon = monitor_rect(tb, true)?;
        if rect.top >= mon.bottom - 4 || rect.bottom <= mon.top + 4 {
            return None;
        }
        let dpi = GetDpiForWindow(tb).max(96);
        let fallback = RECT { left: rect.right - 300 * dpi as i32 / 96, ..rect };
        let tray = match FindWindowExW(Some(tb), None, w!("TrayNotifyWnd"), None) {
            Ok(n) => {
                let mut r = RECT::default();
                if GetWindowRect(n, &mut r).is_ok() && r.left > rect.left && r.left < rect.right {
                    r
                } else {
                    fallback
                }
            }
            Err(_) => fallback,
        };
        Some(Bar { hwnd: tb, rect, anchor: tray.left, tray, dpi })
    }
}

fn monitor_rect(hwnd: HWND, primary: bool) -> Option<RECT> {
    unsafe {
        let m = MonitorFromWindow(hwnd, if primary { MONITOR_DEFAULTTOPRIMARY } else { MONITOR_DEFAULTTONEAREST });
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        GetMonitorInfoW(m, &mut mi).as_bool().then_some(mi.rcMonitor)
    }
}

fn class_of(h: HWND) -> String {
    let mut buf = [0u16; 128];
    let n = unsafe { GetClassNameW(h, &mut buf) }.max(0) as usize;
    String::from_utf16_lossy(&buf[..n])
}

/// 맨 앞 창이 작업 표시줄이 있는 화면 전체를 덮고 있나 (전체 화면 영상·게임·발표)
pub fn fullscreen_in_front(bar: &Bar, me: HWND) -> bool {
    unsafe {
        if SHQueryUserNotificationState().map(|s| s == QUNS_RUNNING_D3D_FULL_SCREEN).unwrap_or(false) {
            return true;
        }
        let fg = GetForegroundWindow();
        if fg.is_invalid() || fg == me || fg == bar.hwnd {
            return false;
        }
        if matches!(class_of(fg).as_str(), "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd") {
            return false;
        }
        let (Some(mon), Some(fmon)) = (monitor_rect(bar.hwnd, false), monitor_rect(fg, false)) else { return false };
        if mon != fmon {
            return false;
        }
        let mut r = RECT::default();
        if GetWindowRect(fg, &mut r).is_err() {
            return false;
        }
        r.left <= mon.left && r.top <= mon.top && r.right >= mon.right && r.bottom >= mon.bottom
    }
}

/// 작업 표시줄이 z 순서에서 내 창보다 위에 있나 (작업 표시줄을 누르면 위로 올라온다)
pub fn bar_above(bar: &Bar, me: HWND) -> bool {
    unsafe {
        let mut h = me;
        for _ in 0..4096 {
            match GetWindow(h, GW_HWNDPREV) {
                Ok(p) if !p.is_invalid() => {
                    if p == bar.hwnd {
                        return true;
                    }
                    h = p;
                }
                _ => return false,
            }
        }
        false
    }
}
