# StatBar

윈도우 작업 표시줄의 트레이(일반 아이콘들과 입력기·네트워크·볼륨·시계 사이)에 **CPU · RAM · SSD · 온도**를 보여 주는
작은 프로그램. 맥 메뉴 막대의 Stats 앱처럼 작은 이름 위에 큰 % 를 쓴다. 게임 바(Win+G)는 쓰지 않는다.

```
 ^   CPU   RAM   SSD          V3  ☁  A  🖥  🔊   오후 10:21
     35%   56%   62%   62°                        2026-12-13
```

| 항목 | 값 | 읽는 곳 |
|---|---|---|
| CPU | 작업 관리자와 같은 사용률 | 성능 카운터 `Processor Information(_Total)\% Processor Utility` |
| RAM | (전체 − 사용 가능) / 전체 | `GlobalMemoryStatusEx` |
| SSD | 윈도우 드라이브(C:) 사용 공간 | `GetDiskFreeSpaceExW` (30초마다) |
| 온도 | ACPI 열 영역 중 가장 높은 값 | 성능 카운터 `Thermal Zone Information(*)` — 관리자·드라이버 불필요. HP 데스크톱은 `HPTZ` 가 CPU 근처 온도 |

색: 60% 미만 파랑 · 60~80% 주황 · 80% 이상 빨강 (온도는 70°/85°). 작업 표시줄의 밝은/어두운 테마에 맞춘다.
마우스를 올리면 자세한 값(GB·CPU 이름·열 영역), **클릭 = 작업 관리자**, **오른쪽 클릭 = 메뉴**(자동 실행 켜고 끄기·종료).

## 어떻게 트레이 안에 들어가나

윈도우 11 작업 표시줄은 다른 프로그램이 칸을 끼워 넣을 수 없다(탐색기에 코드를 주입해야 함 — 하지 않는다).
그래서 **투명한 알림 영역 아이콘을 위젯 너비만큼(32px × 6~7개) 등록해 자리를 잡고**, 그 사각형
(`Shell_NotifyIconGetRect`) 위에 투명 창(레이어드·항상 위·포커스 안 가져감)을 겹쳐 그린다.

- 새 아이콘은 윈도우가 트레이 맨 앞("^" 바로 옆)에 붙인다. 순서는 탐색기 메모리에 있고 `HKCU\Control Panel\NotifyIconSettings\UIOrderList`
  는 탐색기가 시작할 때만 읽는다 → StatBar 는 처음 한 번 그 목록에서 자기를 맨 뒤(시계 쪽)로 옮겨 둔다. **다음 로그인부터** 시계 쪽에 온다.
  바로 옮기려면 다른 트레이 아이콘을 StatBar 왼쪽으로 끌어다 놓으면 된다.
- 새 아이콘은 기본으로 "^" 숨김 목록에 들어가므로, 사용자가 아직 정한 적 없는 StatBar 항목만 `IsPromoted=1` 로 보이게 한다.
  설정에서 숨기면 그대로 두고, 그때는 알림 영역 바로 왼쪽에 그린다.
- 전체 화면(영상·게임)이면 숨기고, 작업 표시줄을 눌러 위로 올라오면 바로 다시 위로 (맨 앞 창 바뀜 훅 + 0.5초 타이머).
- 탐색기에 끼워 넣지 않는 까닭: 다른 프로세스 창과 부모/소유 관계를 맺으면 입력 큐가 묶여, 이 프로그램이 멈출 때 작업 표시줄도 멈출 수 있다.
- 수치는 따로 도는 스레드가 1초마다 모은다 (평상시 CPU 코어 하나의 약 0.4%, 메모리 약 25MB).

## 빌드·설치 (맥에서 교차 빌드)

```bash
cargo build --release --target x86_64-pc-windows-gnullvm     # llvm-mingw (.cargo/config.toml), 아이콘·매니페스트는 build.rs 가 windres 로
scripts/deploy-hp.sh                 # HP(ssh 별칭 windows): 빌드 → 올림 → 돌던 것 정상 종료(--quit) → C:\Program Files\StatBar → 콘솔 사용자 세션에서 실행
scripts/deploy-hp.sh --no-build
scripts/deploy-hp.sh --uninstall
python3 scripts/make-icon.py         # res/statbar.ico 다시 만들기
```

- 자동 실행: 처음 실행할 때 그 사용자의 `HKCU\...\Run\StatBar` 를 켠다 (메뉴에서 끄기).
- 로그: `%LOCALAPPDATA%\StatBar\statbar.log` (시작·자리·오류만).
- `statbar.exe --quit`: 같은 세션에서 돌고 있는 StatBar 를 정상 종료 (트레이 빈 아이콘도 지움).
