//! StatBar — 윈도우 작업 표시줄의 트레이(아이콘들과 시계 사이)에 CPU·RAM·SSD·온도를 보여 준다 (맥 Stats 앱처럼).
//!
//! - 트레이에 빈 아이콘으로 자리를 잡고 그 위에 투명 창(레이어드, 항상 위, 포커스 안 가져감)을 겹친다. 탐색기에 끼워 넣지 않는다
//!   (탐색기와 입력 큐가 묶이면 이 프로그램이 멈출 때 작업 표시줄도 멈출 수 있어서).
//! - 수치는 따로 도는 스레드가 1초마다 모은다 → 화면 스레드는 그리기만.
//! - 클릭 = 작업 관리자, 오른쪽 클릭 = 메뉴(자동 실행·종료), 마우스를 올리면 자세한 값.
#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(windows)]
mod app;
#[cfg(windows)]
mod autostart;
#[cfg(windows)]
mod log;
#[cfg(windows)]
mod metrics;
#[cfg(windows)]
mod notify;
#[cfg(windows)]
mod render;
#[cfg(windows)]
mod taskbar;

fn main() {
    #[cfg(windows)]
    app::main();
    #[cfg(not(windows))]
    eprintln!("StatBar 는 윈도우 전용입니다 (cargo build --target x86_64-pc-windows-gnullvm)");
}
