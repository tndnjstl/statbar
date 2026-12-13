//! 트레이 안에 자리 만들기: 투명한 알림 영역 아이콘 몇 개를 등록하고, 그 아이콘들의 사각형 위에 위젯을 겹쳐 그린다.
//!
//! 윈도우 11 작업 표시줄은 다른 프로그램이 칸을 끼워 넣을 수 없다(탐색기에 코드를 주입해야 함). 알림 영역
//! 아이콘만은 정식으로 넣을 수 있으므로, 빈 아이콘으로 위젯 너비만큼 자리를 잡는다 → 일반 트레이 아이콘들과
//! 시스템 표시(입력기·네트워크·볼륨·시계) 사이에 들어간다.
//!
//! - 아이콘 사각형은 `Shell_NotifyIconGetRect` 로 매번 읽는다 (사용자가 아이콘을 켜고 끄거나 옮겨도 따라감).
//! - 윈도우 11 은 새 아이콘을 기본으로 "^" 숨김 목록에 넣는다 → `HKCU\Control Panel\NotifyIconSettings` 에서
//!   이 프로그램 항목 중 **아직 사용자가 정한 적 없는 것**(IsPromoted 값이 없는 것)만 보이게(IsPromoted=1) 한다.
//!   사용자가 설정에서 끈 것은 건드리지 않는다.
//! - 새 아이콘은 트레이 맨 앞("^" 바로 옆)에 붙는다. 순서는 탐색기가 메모리에 들고 있고
//!   `NotifyIconSettings\UIOrderList`(아이콘 ID 8바이트씩)는 탐색기가 시작할 때만 읽는다 → 처음 한 번 StatBar 를 그 목록
//!   맨 뒤(시계 쪽)로 옮겨 두면 다음 로그인부터 일반 아이콘들 오른쪽, 입력기·네트워크·볼륨·시계 바로 앞에 온다.
//! - 탐색기가 다시 시작되면(TaskbarCreated) 다시 등록, 끝날 때 지운다.

use windows::core::{w, PCWSTR, PWSTR};
use windows::Win32::Foundation::{ERROR_SUCCESS, HWND, RECT};
use windows::Win32::Graphics::Gdi::{CreateBitmap, DeleteObject};
use windows::Win32::System::Registry::{
    RegCloseKey, RegEnumKeyExW, RegGetValueW, RegOpenKeyExW, RegSetKeyValueW, HKEY, HKEY_CURRENT_USER, KEY_READ, REG_BINARY, REG_DWORD,
    RRF_RT_REG_BINARY, RRF_RT_REG_DWORD, RRF_RT_REG_SZ,
};
use windows::Win32::UI::Shell::{
    Shell_NotifyIconGetRect, Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIM_ADD, NIM_DELETE, NIM_SETVERSION, NOTIFYICONDATAW,
    NOTIFYICONIDENTIFIER, NOTIFYICON_VERSION_4,
};
use windows::Win32::UI::WindowsAndMessaging::{CreateIconIndirect, DestroyIcon, GetSystemMetrics, HICON, ICONINFO, SM_CXSMICON, SM_CYSMICON};

/// 트레이 아이콘 콜백 메시지 (오버레이가 안 보일 때 아이콘을 직접 누른 경우)
pub const WM_APP_TRAY: u32 = windows::Win32::UI::WindowsAndMessaging::WM_APP + 2;
pub const MAX_SLOTS: u32 = 10;

pub struct Slots {
    hwnd: HWND,
    icon: HICON,
    count: u32,
}

/// 완전히 투명한 작은 아이콘
fn blank_icon() -> HICON {
    unsafe {
        let (w, h) = (GetSystemMetrics(SM_CXSMICON).max(16), GetSystemMetrics(SM_CYSMICON).max(16));
        let stride = ((w + 15) / 16 * 2) as usize; // 1비트 마스크 줄 = 16비트 단위
        let mask_bits = vec![0xFFu8; stride * h as usize];
        let color_bits = vec![0u8; (w * h * 4) as usize];
        let mask = CreateBitmap(w, h, 1, 1, Some(mask_bits.as_ptr() as *const _));
        let color = CreateBitmap(w, h, 1, 32, Some(color_bits.as_ptr() as *const _));
        let ii = ICONINFO { fIcon: true.into(), xHotspot: 0, yHotspot: 0, hbmMask: mask, hbmColor: color };
        let icon = CreateIconIndirect(&ii).unwrap_or_default();
        let _ = DeleteObject(mask.into());
        let _ = DeleteObject(color.into());
        icon
    }
}

impl Slots {
    pub fn new(hwnd: HWND) -> Self {
        Self { hwnd, icon: blank_icon(), count: 0 }
    }

    pub fn count(&self) -> u32 {
        self.count
    }

    fn data(&self, id: u32) -> NOTIFYICONDATAW {
        let mut d = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.hwnd,
            uID: id,
            uFlags: NIF_ICON | NIF_MESSAGE,
            uCallbackMessage: WM_APP_TRAY,
            hIcon: self.icon,
            ..Default::default()
        };
        d.Anonymous.uVersion = NOTIFYICON_VERSION_4;
        d
    }

    fn add(&self, id: u32) -> bool {
        let d = self.data(id);
        unsafe {
            let ok = Shell_NotifyIconW(NIM_ADD, &d).as_bool();
            if ok {
                let _ = Shell_NotifyIconW(NIM_SETVERSION, &d);
            }
            ok
        }
    }

    fn delete(&self, id: u32) {
        let d = NOTIFYICONDATAW { cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32, hWnd: self.hwnd, uID: id, ..Default::default() };
        unsafe {
            let _ = Shell_NotifyIconW(NIM_DELETE, &d);
        }
    }

    /// 아이콘 수를 n 개로 (늘리거나 줄임). 실제로 된 수를 돌려준다.
    pub fn resize(&mut self, n: u32) -> u32 {
        let n = n.min(MAX_SLOTS);
        while self.count < n {
            if !self.add(self.count + 1) {
                break;
            }
            self.count += 1;
        }
        while self.count > n {
            self.delete(self.count);
            self.count -= 1;
        }
        self.count
    }

    /// 탐색기가 다시 시작됨: 같은 수로 다시 등록
    pub fn readd(&mut self) {
        let n = self.count;
        self.count = 0;
        for id in 1..=n {
            self.delete(id);
        }
        self.resize(n);
    }

    pub fn remove_all(&mut self) {
        self.resize(0);
    }

    /// 아이콘별 화면 사각형 (못 읽으면 None)
    pub fn rects(&self) -> Vec<Option<RECT>> {
        (1..=self.count)
            .map(|id| {
                let ni = NOTIFYICONIDENTIFIER { cbSize: std::mem::size_of::<NOTIFYICONIDENTIFIER>() as u32, hWnd: self.hwnd, uID: id, ..Default::default() };
                unsafe { Shell_NotifyIconGetRect(&ni).ok() }
            })
            .collect()
    }
}

impl Drop for Slots {
    fn drop(&mut self) {
        self.remove_all();
        unsafe {
            if !self.icon.is_invalid() {
                let _ = DestroyIcon(self.icon);
            }
        }
    }
}

const BASE: PCWSTR = w!("Control Panel\\NotifyIconSettings");

/// 이 프로그램(같은 exe 이름)의 NotifyIconSettings 하위 키 이름들 (아이콘 ID 숫자 문자열)
fn own_entries() -> Vec<String> {
    let mut out = Vec::new();
    for_own(|_, name| out.push(name.to_string()));
    out
}

/// 이 프로그램의 항목마다 f(열린 상위 키, 하위 키 이름)
fn for_own(mut f: impl FnMut(HKEY, &str)) {
    let exe = std::env::current_exe().ok().and_then(|p| p.file_name().map(|f| f.to_string_lossy().to_lowercase())).unwrap_or_else(|| "statbar.exe".into());
    unsafe {
        let mut key = HKEY::default();
        if RegOpenKeyExW(HKEY_CURRENT_USER, BASE, None, KEY_READ, &mut key) != ERROR_SUCCESS {
            return;
        }
        let mut i = 0u32;
        loop {
            let mut name = [0u16; 256];
            let mut len = name.len() as u32;
            if RegEnumKeyExW(key, i, Some(PWSTR(name.as_mut_ptr())), &mut len, None, None, None, None) != ERROR_SUCCESS {
                break;
            }
            i += 1;
            let sub: Vec<u16> = name[..len as usize].iter().copied().chain(std::iter::once(0)).collect();
            let mut path = [0u16; 520];
            let mut size = (path.len() * 2) as u32;
            if RegGetValueW(key, PCWSTR(sub.as_ptr()), w!("ExecutablePath"), RRF_RT_REG_SZ, None, Some(path.as_mut_ptr() as *mut _), Some(&mut size)) != ERROR_SUCCESS {
                continue;
            }
            let n = (size as usize / 2).saturating_sub(1).min(path.len());
            let p = String::from_utf16_lossy(&path[..n]).to_lowercase();
            if !p.ends_with(&format!("\\{exe}")) {
                continue;
            }
            f(key, &String::from_utf16_lossy(&name[..len as usize]));
        }
        let _ = RegCloseKey(key);
    }
}

/// 이 프로그램의 알림 영역 항목 중 사용자가 아직 정하지 않은 것(IsPromoted 없음)을 보이게. 바꾼 수.
pub fn promote_new() -> u32 {
    let mut changed = 0;
    for_own(|key, name| unsafe {
        let sub: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
        let mut v = 0u32;
        let mut vs = 4u32;
        let has = RegGetValueW(key, PCWSTR(sub.as_ptr()), w!("IsPromoted"), RRF_RT_REG_DWORD, None, Some(&mut v as *mut u32 as *mut _), Some(&mut vs)) == ERROR_SUCCESS;
        if has {
            return;
        }
        let one = 1u32;
        if RegSetKeyValueW(key, PCWSTR(sub.as_ptr()), w!("IsPromoted"), REG_DWORD.0, Some(&one as *const u32 as *const _), 4) == ERROR_SUCCESS {
            changed += 1;
        }
    });
    changed
}

/// 처음 한 번: UIOrderList 에서 이 프로그램 항목을 맨 뒤로. 했으면 Some(옮겼나), 이미 했거나 아직 항목이 없으면 None.
/// (HKCU\Software\StatBar\OrderPlaced 로 한 번만 — 이후 사용자가 바꾼 순서는 그대로 둔다)
pub fn place_last_once() -> Option<bool> {
    let own_key = w!("Software\\StatBar");
    unsafe {
        let mut v = 0u32;
        let mut vs = 4u32;
        if RegGetValueW(HKEY_CURRENT_USER, own_key, w!("OrderPlaced"), RRF_RT_REG_DWORD, None, Some(&mut v as *mut u32 as *mut _), Some(&mut vs)) == ERROR_SUCCESS {
            return None;
        }
        let mine: Vec<u64> = own_entries().iter().filter_map(|s| s.parse().ok()).collect();
        if mine.is_empty() {
            return None;
        }
        let mut size = 0u32;
        if RegGetValueW(HKEY_CURRENT_USER, BASE, w!("UIOrderList"), RRF_RT_REG_BINARY, None, None, Some(&mut size)) != ERROR_SUCCESS || size == 0 {
            return None;
        }
        let mut buf = vec![0u8; size as usize];
        if RegGetValueW(HKEY_CURRENT_USER, BASE, w!("UIOrderList"), RRF_RT_REG_BINARY, None, Some(buf.as_mut_ptr() as *mut _), Some(&mut size)) != ERROR_SUCCESS {
            return None;
        }
        let ids: Vec<u64> = buf[..size as usize].chunks_exact(8).map(|c| u64::from_le_bytes(c.try_into().unwrap())).collect();
        if !mine.iter().all(|m| ids.contains(m)) {
            return None; // 탐색기가 아직 목록에 안 넣음 → 다음에
        }
        let mut new: Vec<u64> = ids.iter().copied().filter(|i| !mine.contains(i)).collect();
        new.extend(ids.iter().copied().filter(|i| mine.contains(i)));
        let moved = new != ids;
        if moved {
            let bytes: Vec<u8> = new.iter().flat_map(|i| i.to_le_bytes()).collect();
            if RegSetKeyValueW(HKEY_CURRENT_USER, BASE, w!("UIOrderList"), REG_BINARY.0, Some(bytes.as_ptr() as *const _), bytes.len() as u32) != ERROR_SUCCESS {
                return None;
            }
        }
        let one = 1u32;
        let _ = RegSetKeyValueW(HKEY_CURRENT_USER, own_key, w!("OrderPlaced"), REG_DWORD.0, Some(&one as *const u32 as *const _), 4);
        Some(moved)
    }
}
