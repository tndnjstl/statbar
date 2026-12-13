#!/bin/bash
# HP 윈도우(ssh 별칭 windows)에 StatBar 빌드·설치·실행.
#   scripts/deploy-hp.sh              빌드 → 올림 → 설치(돌던 것 정상 종료) → 콘솔 사용자 세션에서 실행 → 로그
#   scripts/deploy-hp.sh --no-build
#   scripts/deploy-hp.sh --uninstall
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
HOST="${STATBAR_HOST:-windows}"
TARGET=x86_64-pc-windows-gnullvm
EXE="$ROOT/target-win/$TARGET/release/statbar.exe"
MODE="${1:-}"
export DEVELOPER_DIR=/Library/Developer/CommandLineTools
[ -f "$HOME/.cargo/env" ] && source "$HOME/.cargo/env"

# PowerShell 5 가 한글을 읽도록 BOM 붙여 올림
TMP="$(mktemp -d)"; trap 'rm -rf "$TMP"' EXIT
{ printf '\xEF\xBB\xBF'; cat "$ROOT/scripts/hp-install.ps1"; } > "$TMP/hp-install.ps1"
ssh "$HOST" 'New-Item -ItemType Directory -Force C:\Users\Public\statbar-staging | Out-Null' >/dev/null
scp -q "$TMP/hp-install.ps1" "$HOST:C:/Users/Public/statbar-staging/hp-install.ps1"

if [ "$MODE" = "--uninstall" ]; then
  ssh "$HOST" 'powershell -NoProfile -ExecutionPolicy Bypass -File C:\Users\Public\statbar-staging\hp-install.ps1 -Uninstall; Remove-Item -Recurse -Force C:\Users\Public\statbar-staging' | iconv -f cp949 -t utf-8 -c
  exit 0
fi
if [ "$MODE" != "--no-build" ]; then
  echo "▶ 빌드"
  (cd "$ROOT" && CARGO_TARGET_DIR=target-win cargo build --release --target "$TARGET" 2>&1 | grep -E "^(warning|error)|Finished" || true)
fi
[ -f "$EXE" ] || { echo "✗ $EXE 없음"; exit 1; }
echo "▶ 올림 → $HOST"
scp -q "$EXE" "$HOST:C:/Users/Public/statbar-staging/statbar.exe"
echo "▶ 설치·실행"
ssh "$HOST" 'powershell -NoProfile -ExecutionPolicy Bypass -File C:\Users\Public\statbar-staging\hp-install.ps1; Remove-Item -Recurse -Force C:\Users\Public\statbar-staging' | iconv -f cp949 -t utf-8 -c
