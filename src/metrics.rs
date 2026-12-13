//! 수치 모으기 (따로 도는 스레드, 1초마다): CPU·메모리·디스크·온도.
//!
//! - CPU: 성능 카운터 `Processor Information(_Total)\% Processor Utility` — 작업 관리자와 같은 값
//!   (없으면 `Processor(_Total)\% Processor Time`). 영어 카운터 이름으로 추가하므로 한국어 윈도우에서도 된다.
//! - 메모리: `GlobalMemoryStatusEx` (전체 − 사용 가능).
//! - 디스크: 윈도우가 깔린 드라이브(C:)의 사용 공간 비율 — 맥 Stats 의 SSD 와 같은 뜻. 30초마다.
//! - 온도: 성능 카운터 `Thermal Zone Information(*)` (ACPI 열 영역, 관리자·드라이버 불필요) 중 가장 높은 값.
//!   HP 데스크톱은 `HPTZ` 영역이 CPU 근처 온도를 따른다. 열 영역이 없으면 온도는 비운다.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
use windows::Win32::System::Performance::{
    PdhAddEnglishCounterW, PdhCloseQuery, PdhCollectQueryData, PdhGetFormattedCounterArrayW, PdhGetFormattedCounterValue,
    PdhOpenQueryW, PDH_CSTATUS_NEW_DATA, PDH_CSTATUS_VALID_DATA, PDH_FMT_COUNTERVALUE, PDH_FMT, PDH_FMT_COUNTERVALUE_ITEM_W, PDH_FMT_DOUBLE,
    PDH_HCOUNTER, PDH_HQUERY, PDH_MORE_DATA,
};
use windows::Win32::System::SystemInformation::{GetWindowsDirectoryW, GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

/// 새 수치가 나왔다고 창에 알리는 메시지
pub const WM_APP_STATS: u32 = windows::Win32::UI::WindowsAndMessaging::WM_APP + 1;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Stats {
    /// CPU 사용률 (%)
    pub cpu: Option<f64>,
    pub mem_used: u64,
    pub mem_total: u64,
    /// 예 "C:"
    pub disk_name: String,
    pub disk_used: u64,
    pub disk_total: u64,
    /// 섭씨
    pub temp: Option<f64>,
    /// 온도를 읽은 열 영역 이름 (예 "HPTZ")
    pub temp_zone: String,
    /// 몇 번째 수집인지 (1부터)
    pub seq: u64,
}

impl Stats {
    pub fn mem_pct(&self) -> Option<f64> {
        (self.mem_total > 0).then(|| self.mem_used as f64 * 100.0 / self.mem_total as f64)
    }
    pub fn disk_pct(&self) -> Option<f64> {
        (self.disk_total > 0).then(|| self.disk_used as f64 * 100.0 / self.disk_total as f64)
    }
}

pub type Shared = Arc<Mutex<Stats>>;

/// 100% 를 넘는 값도 그대로 (Processor Utility 는 터보 때 100 을 넘을 수 있어 직접 자른다). windows 크레이트에 없는 상수
const PDH_FMT_NOCAP100: u32 = 0x0000_8000;

fn valid(status: u32) -> bool {
    status == PDH_CSTATUS_VALID_DATA || status == PDH_CSTATUS_NEW_DATA
}

struct Pdh {
    query: PDH_HQUERY,
    cpu: Option<PDH_HCOUNTER>,
    /// 0.1 K 단위 (윈도우 10 이후)
    temp_hp: Option<PDH_HCOUNTER>,
    /// K 단위
    temp: Option<PDH_HCOUNTER>,
}

impl Pdh {
    fn open() -> Option<Self> {
        unsafe {
            let mut q = PDH_HQUERY::default();
            if PdhOpenQueryW(PCWSTR::null(), 0, &mut q) != 0 {
                return None;
            }
            let add = |path: PCWSTR| {
                let mut c = PDH_HCOUNTER::default();
                (PdhAddEnglishCounterW(q, path, 0, &mut c) == 0).then_some(c)
            };
            let cpu = add(w!("\\Processor Information(_Total)\\% Processor Utility"))
                .or_else(|| add(w!("\\Processor(_Total)\\% Processor Time")));
            let temp_hp = add(w!("\\Thermal Zone Information(*)\\High Precision Temperature"));
            let temp = add(w!("\\Thermal Zone Information(*)\\Temperature"));
            PdhCollectQueryData(q);
            Some(Self { query: q, cpu, temp_hp, temp })
        }
    }

    fn collect(&self) {
        unsafe {
            PdhCollectQueryData(self.query);
        }
    }

    fn cpu(&self) -> Option<f64> {
        let c = self.cpu?;
        let mut v = PDH_FMT_COUNTERVALUE::default();
        unsafe {
            if PdhGetFormattedCounterValue(c, PDH_FMT(PDH_FMT_DOUBLE.0 | PDH_FMT_NOCAP100), None, &mut v) != 0 || !valid(v.CStatus) {
                return None;
            }
            Some(v.Anonymous.doubleValue.clamp(0.0, 100.0))
        }
    }

    /// 가장 높은 열 영역 온도 (섭씨, 이름)
    fn temp(&self) -> Option<(f64, String)> {
        let pick = |c: PDH_HCOUNTER, to_c: fn(f64) -> f64| -> Option<(f64, String)> {
            read_array(c)
                .into_iter()
                .map(|(name, v)| (to_c(v), name))
                .filter(|(t, _)| (5.0..125.0).contains(t))
                .max_by(|a, b| a.0.total_cmp(&b.0))
        };
        self.temp_hp
            .and_then(|c| pick(c, |v| v / 10.0 - 273.15))
            .or_else(|| self.temp.and_then(|c| pick(c, |v| v - 273.15)))
            .map(|(t, name)| (t, zone_name(&name)))
    }
}

impl Drop for Pdh {
    fn drop(&mut self) {
        unsafe {
            PdhCloseQuery(self.query);
        }
    }
}

/// "\_TZ.HPTZ" → "HPTZ"
fn zone_name(raw: &str) -> String {
    raw.rsplit(['.', '\\']).next().unwrap_or(raw).to_string()
}

/// 와일드카드 카운터의 인스턴스별 값
fn read_array(c: PDH_HCOUNTER) -> Vec<(String, f64)> {
    unsafe {
        let mut size = 0u32;
        let mut count = 0u32;
        if PdhGetFormattedCounterArrayW(c, PDH_FMT_DOUBLE, &mut size, &mut count, None) != PDH_MORE_DATA || size == 0 {
            return Vec::new();
        }
        // 항목에 f64 가 있으므로 8바이트 정렬 버퍼
        let mut buf = vec![0u64; (size as usize).div_ceil(8) + 1];
        let items = buf.as_mut_ptr() as *mut PDH_FMT_COUNTERVALUE_ITEM_W;
        if PdhGetFormattedCounterArrayW(c, PDH_FMT_DOUBLE, &mut size, &mut count, Some(items)) != 0 {
            return Vec::new();
        }
        std::slice::from_raw_parts(items, count as usize)
            .iter()
            .filter(|it| valid(it.FmtValue.CStatus))
            .map(|it| (it.szName.to_string().unwrap_or_default(), it.FmtValue.Anonymous.doubleValue))
            .collect()
    }
}

fn memory() -> (u64, u64) {
    let mut m = MEMORYSTATUSEX { dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
    unsafe {
        if GlobalMemoryStatusEx(&mut m).is_err() {
            return (0, 0);
        }
    }
    (m.ullTotalPhys.saturating_sub(m.ullAvailPhys), m.ullTotalPhys)
}

/// 윈도우가 깔린 드라이브 ("C:\")
fn system_drive() -> Vec<u16> {
    let mut buf = [0u16; 260];
    let n = unsafe { GetWindowsDirectoryW(Some(&mut buf)) } as usize;
    if n >= 3 && buf[1] == b':' as u16 {
        vec![buf[0], b':' as u16, b'\\' as u16, 0]
    } else {
        "C:\\\0".encode_utf16().collect()
    }
}

fn disk(root: &[u16]) -> (u64, u64) {
    let (mut total, mut free) = (0u64, 0u64);
    unsafe {
        if GetDiskFreeSpaceExW(PCWSTR(root.as_ptr()), None, Some(&mut total), Some(&mut free)).is_err() {
            return (0, 0);
        }
    }
    (total.saturating_sub(free), total)
}

/// 수집 스레드 시작. 창이 없어지면(PostMessage 실패) 또는 stop 이 켜지면 끝난다.
pub fn start(hwnd: HWND, shared: Shared, stop: Arc<AtomicBool>) {
    let hwnd_raw = hwnd.0 as isize;
    std::thread::Builder::new()
        .name("statbar-metrics".into())
        .spawn(move || {
            let hwnd = HWND(hwnd_raw as *mut core::ffi::c_void);
            let pdh = Pdh::open();
            if pdh.is_none() {
                crate::log::line("성능 카운터를 열 수 없음 — CPU·온도 없이 계속");
            }
            let root = system_drive();
            let disk_name: String = String::from_utf16_lossy(&root[..2]);
            let mut last_disk: Option<Instant> = None;
            let (mut du, mut dt) = (0, 0);
            let mut logged_temp = false;
            let mut seq = 0u64;
            // 첫 CPU 값은 두 번 모아야 나오므로 잠깐 쉬고 시작
            std::thread::sleep(Duration::from_millis(400));
            loop {
                if stop.load(Ordering::Relaxed) {
                    break;
                }
                let t0 = Instant::now();
                if last_disk.is_none_or(|t| t.elapsed() >= Duration::from_secs(30)) {
                    (du, dt) = disk(&root);
                    last_disk = Some(Instant::now());
                }
                let (mu, mt) = memory();
                let (cpu, temp) = match &pdh {
                    Some(p) => {
                        p.collect();
                        (p.cpu(), p.temp())
                    }
                    None => (None, None),
                };
                if !logged_temp {
                    logged_temp = true;
                    match &temp {
                        Some((t, z)) => crate::log::line(&format!("온도: 열 영역 {z} {t:.1}°C")),
                        None => crate::log::line("온도: 읽을 수 있는 열 영역 없음"),
                    }
                }
                seq += 1;
                let s = Stats {
                    seq,
                    cpu,
                    mem_used: mu,
                    mem_total: mt,
                    disk_name: disk_name.clone(),
                    disk_used: du,
                    disk_total: dt,
                    temp: temp.as_ref().map(|t| t.0),
                    temp_zone: temp.map(|t| t.1).unwrap_or_default(),
                };
                *shared.lock().unwrap_or_else(|e| e.into_inner()) = s;
                if unsafe { PostMessageW(Some(hwnd), WM_APP_STATS, WPARAM(0), LPARAM(0)) }.is_err() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(1000).saturating_sub(t0.elapsed()));
            }
        })
        .expect("수집 스레드");
}
