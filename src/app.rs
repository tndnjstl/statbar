//! 창·메시지 루프·조작.
//!
//! 자리: 트레이 안의 빈 아이콘 자리([`crate::notify`]) 위 — 일반 트레이 아이콘과 입력기·네트워크·볼륨·시계 사이.
//! 그 자리를 못 읽으면(숨김 목록에 들어감 등) 알림 영역 바로 왼쪽.
//!
//! 창: `WS_POPUP` + `WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE`
//! (작업 표시줄 단추·Alt+Tab 에 안 나오고, 눌러도 지금 쓰던 창의 포커스를 뺏지 않음).
//! 갱신 시점: 새 수치(1초) · 0.5초 타이머(트레이 너비 변화·z 순서) · 맨 앞 창 바뀜(WinEvent 훅, 작업 표시줄을 누르면
//! 바로 다시 위로) · 테마/화면/DPI 변화 · 탐색기 재시작(TaskbarCreated).

use std::cell::RefCell;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use windows::core::{w, PCWSTR, PWSTR};
use windows::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS, ERROR_SUCCESS, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, RRF_RT_REG_DWORD, RRF_RT_REG_SZ};
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
use windows::Win32::UI::Controls::{
    InitCommonControlsEx, ICC_WIN95_CLASSES, INITCOMMONCONTROLSEX, TOOLTIPS_CLASSW, TTDT_AUTOPOP, TTDT_INITIAL, TTF_IDISHWND, TTF_SUBCLASS,
    TTM_ADDTOOLW, TTM_POP, TTM_SETDELAYTIME, TTM_SETMAXTIPWIDTH, TTM_UPDATETIPTEXTW, TTS_ALWAYSTIP, TTS_NOPREFIX, TTTOOLINFOW, WM_MOUSELEAVE,
};
use windows::Win32::UI::HiDpi::{SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2};
use windows::Win32::UI::Input::KeyboardAndMouse::{TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, DestroyWindow, DispatchMessageW, GetCursorPos, GetMessageW,
    LoadCursorW, LoadIconW, PostMessageW, PostQuitMessage, RegisterClassExW, RegisterWindowMessageW, SendMessageW, SetForegroundWindow,
    SetTimer, SetWindowPos, ShowWindow, TrackPopupMenu, TranslateMessage, CW_USEDEFAULT, EVENT_SYSTEM_FOREGROUND, HWND_TOPMOST, IDC_ARROW,
    MA_NOACTIVATE, MF_CHECKED, MF_SEPARATOR, MF_STRING, MF_UNCHECKED, MSG, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SW_HIDE, SW_SHOWNOACTIVATE,
    SW_SHOWNORMAL, TPM_BOTTOMALIGN, TPM_RETURNCMD, TPM_RIGHTBUTTON, WINEVENT_OUTOFCONTEXT, WM_DESTROY, WM_DISPLAYCHANGE, WM_DPICHANGED,
    WM_LBUTTONUP, WM_MOUSEACTIVATE, WM_MOUSEMOVE, WM_NULL, WM_RBUTTONUP, WM_SETTINGCHANGE, WM_TIMER, WNDCLASSEXW,
    WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

use crate::metrics::{self, Shared, Stats, WM_APP_STATS};
use crate::render::{Renderer, View};
use crate::taskbar::{self, Bar};
use crate::notify::{self, Slots, WM_APP_TRAY};
use crate::{autostart, log};

const TIMER_ID: usize = 1;
const TIMER_MS: u32 = 500;
const MENU_TASKMGR: usize = 1;
const MENU_AUTOSTART: usize = 2;
const MENU_QUIT: usize = 3;

struct App {
    hwnd: HWND,
    tip: HWND,
    renderer: Renderer,
    stats: Shared,
    light: bool,
    hover: bool,
    shown: bool,
    /// 마지막으로 그린 (x, y, w, h, 내용)
    drawn: Option<(i32, i32, i32, i32, View)>,
    tip_text: String,
    cpu_name: String,
    ticks: u32,
    /// 마지막으로 기록한 자리 ("트레이 안" / "트레이 왼쪽")
    logged_mode: &'static str,
    slots: Slots,
    /// 자리 수를 마지막으로 바꾼 때 (너무 자주 바꾸지 않게)
    last_resize: Instant,
    /// 새 아이콘을 보이게 하는 시도: 이때까지는 2초마다, 그 뒤엔 30초마다
    promote_fast_until: Instant,
    last_promote: Instant,
    /// 온도를 한 번이라도 읽었나 (그 뒤로는 온도 칸 너비를 늘 잡아 둠 → 칸 수가 들쭉날쭉하지 않게)
    temp_seen: bool,
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
    static TASKBAR_CREATED: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

/// APP 을 빌려 f 실행. 이미 빌려 쓰는 중(다른 처리 안에서 다시 불림)이면 건너뜀.
fn with_app(f: impl FnOnce(&mut App)) {
    APP.with(|a| {
        if let Ok(mut g) = a.try_borrow_mut() {
            if let Some(app) = g.as_mut() {
                f(app);
            }
        }
    });
}

fn reg_dword(root: windows::Win32::System::Registry::HKEY, key: PCWSTR, name: PCWSTR) -> Option<u32> {
    let mut v = 0u32;
    let mut size = 4u32;
    let r = unsafe { RegGetValueW(root, key, name, RRF_RT_REG_DWORD, None, Some(&mut v as *mut u32 as *mut _), Some(&mut size)) };
    (r == ERROR_SUCCESS).then_some(v)
}

fn reg_string(root: windows::Win32::System::Registry::HKEY, key: PCWSTR, name: PCWSTR) -> Option<String> {
    let mut buf = [0u16; 256];
    let mut size = (buf.len() * 2) as u32;
    let r = unsafe { RegGetValueW(root, key, name, RRF_RT_REG_SZ, None, Some(buf.as_mut_ptr() as *mut _), Some(&mut size)) };
    if r != ERROR_SUCCESS {
        return None;
    }
    let n = (size as usize / 2).saturating_sub(1).min(buf.len());
    Some(String::from_utf16_lossy(&buf[..n]).trim().to_string())
}

/// 작업 표시줄이 밝은 테마인가 (없으면 어두운 것으로)
fn taskbar_light() -> bool {
    reg_dword(HKEY_CURRENT_USER, w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"), w!("SystemUsesLightTheme"))
        .map(|v| v != 0)
        .unwrap_or(false)
}

fn cpu_name() -> String {
    reg_string(HKEY_LOCAL_MACHINE, w!("HARDWARE\\DESCRIPTION\\System\\CentralProcessor\\0"), w!("ProcessorNameString"))
        .map(|s| s.replace("(R)", "").replace("(TM)", "").replace(" CPU", "").split(" @ ").next().unwrap_or("").split_whitespace().collect::<Vec<_>>().join(" "))
        .unwrap_or_default()
}

fn gb(b: u64) -> f64 {
    b as f64 / (1u64 << 30) as f64
}

fn round_pct(v: Option<f64>) -> Option<i32> {
    v.map(|x| x.round().clamp(0.0, 100.0) as i32)
}

impl App {
    fn hide(&mut self) {
        if self.shown {
            unsafe {
                let _ = ShowWindow(self.hwnd, SW_HIDE);
                SendMessageW(self.tip, TTM_POP, None, None);
            }
            self.shown = false;
            self.hover = false;
        }
    }

    fn update(&mut self, force: bool) {
        self.ticks = self.ticks.wrapping_add(1);
        let Some(bar) = taskbar::find() else {
            self.hide();
            return;
        };
        if taskbar::fullscreen_in_front(&bar, self.hwnd) {
            self.hide();
            return;
        }
        let scale = bar.dpi as f32 / 96.0;
        if let Err(e) = self.renderer.set_scale(scale) {
            log::line(&format!("글꼴 준비 실패: {e}"));
            return;
        }
        let st: Stats = self.stats.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let view = View {
            values: [round_pct(st.cpu), round_pct(st.mem_pct()), round_pct(st.disk_pct())],
            temp: st.temp.map(|t| t.round() as i32),
            hover: self.hover,
            light: self.light,
        };
        self.temp_seen |= view.temp.is_some();
        let content = self.renderer.width(self.temp_seen);
        let h = bar.rect.bottom - bar.rect.top;
        let y = bar.rect.top;
        self.promote();
        let (x, w, mode) = match self.slot_area(&bar) {
            Some(u) => {
                let uw = u.right - u.left;
                // 수치가 몇 번 들어와 너비가 정해진 뒤에만 칸 수 조정
                if st.seq >= 3 {
                    self.fit_slots(uw, content);
                }
                let w = uw.max(content);
                (u.right - w, w, "트레이 안")
            }
            None => {
                let margin = (4.0 * scale).round() as i32;
                ((bar.anchor - content - margin).max(bar.rect.left), content, "트레이 왼쪽")
            }
        };
        let ox = ((w - content) / 2) as f32;
        let now = (x, y, w, h, view);
        if force || self.drawn != Some(now) {
            if let Err(e) = self.renderer.draw(self.hwnd, x, y, w, h, ox, &view) {
                log::line(&format!("그리기 실패: {e}"));
                return;
            }
            self.drawn = Some(now);
        }
        self.raise(&bar);
        if self.logged_mode != mode {
            self.logged_mode = mode;
            log::line(&format!(
                "표시 [{mode}]: ({x},{y}) {w}x{h} (내용 {content}), 알림 영역 {:?}, 빈 아이콘 {}개, DPI {}, {} 테마, 글꼴 {}",
                (bar.tray.left, bar.tray.right),
                self.slots.count(),
                bar.dpi,
                if self.light { "밝은" } else { "어두운" },
                self.renderer.family()
            ));
        }
        self.update_tip(&st);
    }

    /// 빈 아이콘들이 작업 표시줄 알림 영역 안에 나란히 있으면 그 합친 사각형
    fn slot_area(&self, bar: &Bar) -> Option<RECT> {
        let mut rs: Vec<RECT> = self.slots.rects().into_iter().collect::<Option<Vec<_>>>()?;
        if rs.is_empty() {
            return None;
        }
        rs.sort_by_key(|r| r.left);
        let t = &bar.tray;
        for (i, r) in rs.iter().enumerate() {
            let inside = r.left >= t.left - 1 && r.right <= t.right + 1 && r.top >= bar.rect.top - 1 && r.bottom <= bar.rect.bottom + 1 && r.right > r.left;
            if !inside || (i > 0 && (r.left - rs[i - 1].right).abs() > 2) {
                return None;
            }
        }
        Some(RECT { left: rs[0].left, top: bar.rect.top, right: rs[rs.len() - 1].right, bottom: bar.rect.bottom })
    }

    /// 빈 아이콘 수를 내용 너비에 맞추기 (모자라면 늘리고, 하나 빼도 되면 줄임). 3초에 한 번까지.
    fn fit_slots(&mut self, area_w: i32, content: i32) {
        let n = self.slots.count().max(1) as i32;
        let slot_w = (area_w / n).max(1);
        let need = ((content + slot_w - 1) / slot_w).clamp(1, notify::MAX_SLOTS as i32) as u32;
        if need != self.slots.count() && self.last_resize.elapsed() >= Duration::from_secs(3) {
            self.last_resize = Instant::now();
            let got = self.slots.resize(need);
            log::line(&format!("빈 아이콘 {n} → {got}개 (칸 {slot_w}px, 내용 {content}px)"));
            self.promote_fast_until = Instant::now() + Duration::from_secs(120);
        }
    }

    /// 새로 생긴 이 프로그램의 알림 영역 항목을 보이게 (사용자가 정한 것은 그대로)
    fn promote(&mut self) {
        let every = if Instant::now() < self.promote_fast_until { 2 } else { 30 };
        if self.last_promote.elapsed() < Duration::from_secs(every) {
            return;
        }
        self.last_promote = Instant::now();
        let n = notify::promote_new();
        if n > 0 {
            log::line(&format!("알림 영역 항목 {n}개를 작업 표시줄에 보이게 함"));
        }
        if let Some(moved) = notify::place_last_once() {
            log::line(&format!("트레이 순서: StatBar 를 맨 뒤(시계 쪽)로 {} — 탐색기가 다음에 시작될 때(다음 로그인) 적용", if moved { "옮김" } else { "이미 맨 뒤" }));
        }
    }

    /// 보이게 하고, 작업 표시줄보다 아래에 깔렸으면 다시 위로
    fn raise(&mut self, bar: &Bar) {
        unsafe {
            if !self.shown {
                let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
                let _ = SetWindowPos(self.hwnd, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
                self.shown = true;
            } else if taskbar::bar_above(bar, self.hwnd) {
                let _ = SetWindowPos(self.hwnd, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
            }
        }
    }

    fn update_tip(&mut self, st: &Stats) {
        let mut t = String::new();
        match st.cpu {
            Some(c) => t += &format!("CPU {c:.0}%"),
            None => t += "CPU --",
        }
        if !self.cpu_name.is_empty() {
            t += &format!("  ({})", self.cpu_name);
        }
        if st.mem_total > 0 {
            t += &format!("\n메모리 {:.1} / {:.1} GB ({:.0}%)", gb(st.mem_used), gb(st.mem_total), st.mem_pct().unwrap_or(0.0));
        }
        if st.disk_total > 0 {
            t += &format!("\n디스크 {} {:.0} / {:.0} GB 사용 ({:.0}%)", st.disk_name, gb(st.disk_used), gb(st.disk_total), st.disk_pct().unwrap_or(0.0));
        }
        if let Some(c) = st.temp {
            t += &format!("\n온도 {c:.1}°C (열 영역 {})", st.temp_zone);
        }
        t += "\n\n클릭: 작업 관리자 · 오른쪽 클릭: 메뉴";
        if t == self.tip_text {
            return;
        }
        self.tip_text = t;
        let mut buf: Vec<u16> = self.tip_text.encode_utf16().chain(std::iter::once(0)).collect();
        let ti = tool_info(self.hwnd, PWSTR(buf.as_mut_ptr()));
        unsafe {
            SendMessageW(self.tip, TTM_UPDATETIPTEXTW, None, Some(LPARAM(&ti as *const _ as isize)));
        }
    }
}

fn tool_info(hwnd: HWND, text: PWSTR) -> TTTOOLINFOW {
    TTTOOLINFOW {
        cbSize: std::mem::size_of::<TTTOOLINFOW>() as u32,
        uFlags: TTF_IDISHWND | TTF_SUBCLASS,
        hwnd,
        uId: hwnd.0 as usize,
        lpszText: text,
        ..Default::default()
    }
}

fn open_taskmgr(hwnd: HWND) {
    unsafe {
        ShellExecuteW(Some(hwnd), w!("open"), w!("taskmgr.exe"), PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL);
    }
}

fn show_menu(hwnd: HWND, tip: HWND) {
    let auto = autostart::enabled();
    unsafe {
        SendMessageW(tip, TTM_POP, None, None);
        let Ok(m) = CreatePopupMenu() else { return };
        let _ = AppendMenuW(m, MF_STRING, MENU_TASKMGR, w!("작업 관리자 열기"));
        let _ = AppendMenuW(m, MF_STRING | if auto { MF_CHECKED } else { MF_UNCHECKED }, MENU_AUTOSTART, w!("Windows 시작 시 자동 실행"));
        let _ = AppendMenuW(m, MF_SEPARATOR, 0, PCWSTR::null());
        let _ = AppendMenuW(m, MF_STRING, MENU_QUIT, w!("StatBar 종료"));
        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        // 메뉴 밖을 누르면 닫히도록 잠깐 앞으로 (메뉴가 끝나면 원래 창으로 돌아감)
        let _ = SetForegroundWindow(hwnd);
        let cmd = TrackPopupMenu(m, TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_BOTTOMALIGN, pt.x, pt.y, None, hwnd, None).0 as usize;
        let _ = PostMessageW(Some(hwnd), WM_NULL, WPARAM(0), LPARAM(0));
        let _ = DestroyMenu(m);
        match cmd {
            MENU_TASKMGR => open_taskmgr(hwnd),
            MENU_AUTOSTART => {
                let ok = autostart::set(!auto);
                log::line(&format!("자동 실행 {} {}", if auto { "끔" } else { "켬" }, if ok { "" } else { "(실패)" }));
            }
            MENU_QUIT => {
                log::line("메뉴에서 종료");
                let _ = DestroyWindow(hwnd);
            }
            _ => {}
        }
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_APP_STATS => with_app(|a| a.update(false)),
        WM_TIMER => with_app(|a| {
            // 테마는 가끔 다시 읽기 (WM_SETTINGCHANGE 를 놓쳐도 맞춰지게)
            if a.ticks % 60 == 0 {
                a.light = taskbar_light();
            }
            a.update(false)
        }),
        WM_SETTINGCHANGE | WM_DISPLAYCHANGE | WM_DPICHANGED => with_app(|a| {
            a.light = taskbar_light();
            a.update(true)
        }),
        WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
        WM_MOUSEMOVE => with_app(|a| {
            if !a.hover {
                a.hover = true;
                let mut tme = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: hwnd, dwHoverTime: 0 };
                let _ = TrackMouseEvent(&mut tme);
                a.update(true);
            }
        }),
        WM_MOUSELEAVE => with_app(|a| {
            a.hover = false;
            a.update(true);
        }),
        WM_LBUTTONUP => open_taskmgr(hwnd),
        WM_RBUTTONUP => {
            let mut tip = HWND::default();
            with_app(|a| tip = a.tip);
            show_menu(hwnd, tip);
        }
        WM_APP_TRAY => {
            // 오버레이가 가려졌을 때 빈 아이콘을 직접 누른 경우 (NOTIFYICON_VERSION_4: LOWORD = 이벤트)
            match (lp.0 as u32) & 0xFFFF {
                0x0202 | 0x0400 => open_taskmgr(hwnd),               // WM_LBUTTONUP | NIN_SELECT
                0x007B | 0x0205 => {                                 // WM_CONTEXTMENU | WM_RBUTTONUP
                    let mut tip = HWND::default();
                    with_app(|a| tip = a.tip);
                    show_menu(hwnd, tip);
                }
                _ => {}
            }
            return LRESULT(0);
        }
        WM_DESTROY => {
            with_app(|a| a.slots.remove_all());
            PostQuitMessage(0)
        }
        m if m != 0 && m == TASKBAR_CREATED.with(|c| c.get()) => {
            log::line("작업 표시줄이 다시 만들어짐 (탐색기 재시작) → 빈 아이콘 다시 등록");
            with_app(|a| {
                a.slots.readd();
                a.promote_fast_until = Instant::now() + Duration::from_secs(120);
                a.update(true)
            });
        }
        _ => {}
    }
    DefWindowProcW(hwnd, msg, wp, lp)
}

unsafe extern "system" fn on_foreground(_: HWINEVENTHOOK, _: u32, _: HWND, _: i32, _: i32, _: u32, _: u32) {
    with_app(|a| a.update(false));
}

/// `--quit`: 이 세션에서 돌고 있는 StatBar 를 정상 종료 (트레이 빈 아이콘도 지워짐). 업데이트용.
fn quit_running() {
    unsafe {
        if let Ok(h) = windows::Win32::UI::WindowsAndMessaging::FindWindowW(w!("StatBarWnd"), None) {
            let _ = PostMessageW(Some(h), windows::Win32::UI::WindowsAndMessaging::WM_CLOSE, WPARAM(0), LPARAM(0));
        }
    }
}

pub fn main() {
    if std::env::args().any(|a| a == "--quit") {
        quit_running();
        return;
    }
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        // 한 사용자 세션에 하나만
        let _mutex = CreateMutexW(None, true, w!("Local\\StatBar.SingleInstance"));
        if GetLastError() == ERROR_ALREADY_EXISTS {
            log::line("이미 실행 중이라 끝냄");
            return;
        }
        log::line(&format!("시작 v{} ({})", env!("CARGO_PKG_VERSION"), std::env::current_exe().map(|p| p.display().to_string()).unwrap_or_default()));
        autostart::first_run();
        let icc = INITCOMMONCONTROLSEX { dwSize: std::mem::size_of::<INITCOMMONCONTROLSEX>() as u32, dwICC: ICC_WIN95_CLASSES };
        let _ = InitCommonControlsEx(&icc);

        let hinst = GetModuleHandleW(None).unwrap_or_default();
        let cls = w!("StatBarWnd");
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(wndproc),
            hInstance: hinst.into(),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            hIcon: LoadIconW(Some(hinst.into()), PCWSTR(1 as *const u16)).unwrap_or_default(),
            lpszClassName: cls,
            ..Default::default()
        };
        if RegisterClassExW(&wc) == 0 {
            log::line("창 클래스 등록 실패");
            return;
        }
        let hwnd = match CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            cls,
            w!("StatBar"),
            WS_POPUP,
            0,
            0,
            1,
            1,
            None,
            None,
            Some(hinst.into()),
            None,
        ) {
            Ok(h) => h,
            Err(e) => {
                log::line(&format!("창 만들기 실패: {e}"));
                return;
            }
        };
        let tip = CreateWindowExW(
            WS_EX_TOPMOST,
            TOOLTIPS_CLASSW,
            PCWSTR::null(),
            WS_POPUP | windows::Win32::UI::WindowsAndMessaging::WINDOW_STYLE(TTS_ALWAYSTIP | TTS_NOPREFIX),
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            Some(hwnd),
            None,
            Some(hinst.into()),
            None,
        )
        .unwrap_or_default();
        let mut empty: Vec<u16> = "StatBar\0".encode_utf16().collect();
        let ti = tool_info(hwnd, PWSTR(empty.as_mut_ptr()));
        SendMessageW(tip, TTM_ADDTOOLW, None, Some(LPARAM(&ti as *const _ as isize)));
        SendMessageW(tip, TTM_SETMAXTIPWIDTH, None, Some(LPARAM(640)));
        SendMessageW(tip, TTM_SETDELAYTIME, Some(WPARAM(TTDT_INITIAL as usize)), Some(LPARAM(350)));
        SendMessageW(tip, TTM_SETDELAYTIME, Some(WPARAM(TTDT_AUTOPOP as usize)), Some(LPARAM(30000)));

        let scale = taskbar::find().map(|b| b.dpi as f32 / 96.0).unwrap_or(1.0);
        let renderer = match Renderer::new(scale) {
            Ok(r) => r,
            Err(e) => {
                log::line(&format!("그리기 준비 실패: {e}"));
                return;
            }
        };
        let mut slots = Slots::new(hwnd);
        let first = ((renderer.width(true) as f32) / (32.0 * scale)).ceil() as u32;
        let got = slots.resize(first);
        log::line(&format!("빈 아이콘 {got}개 등록 (예상 칸 {}px)", (32.0 * scale) as i32));
        let stats: Shared = Arc::new(Mutex::new(Stats::default()));
        let stop = Arc::new(AtomicBool::new(false));
        APP.with(|a| {
            *a.borrow_mut() = Some(App {
                hwnd,
                tip,
                renderer,
                stats: stats.clone(),
                light: taskbar_light(),
                hover: false,
                shown: false,
                drawn: None,
                tip_text: String::new(),
                cpu_name: cpu_name(),
                ticks: 0,
                logged_mode: "",
                slots,
                last_resize: Instant::now(),
                promote_fast_until: Instant::now() + Duration::from_secs(120),
                last_promote: Instant::now() - Duration::from_secs(60),
                temp_seen: false,
            })
        });
        TASKBAR_CREATED.with(|c| c.set(RegisterWindowMessageW(w!("TaskbarCreated"))));
        metrics::start(hwnd, stats, stop.clone());
        SetTimer(Some(hwnd), TIMER_ID, TIMER_MS, None);
        let hook = SetWinEventHook(EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND, None, Some(on_foreground), 0, 0, WINEVENT_OUTOFCONTEXT);

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        if !hook.is_invalid() {
            let _ = UnhookWinEvent(hook);
        }
        stop.store(true, std::sync::atomic::Ordering::Relaxed);
        APP.with(|a| a.borrow_mut().take());
        log::line("종료");
    }
}
