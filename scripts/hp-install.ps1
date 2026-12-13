# StatBar 설치/갱신 (관리자 ssh 에서 실행). 콘솔 사용자 세션의 StatBar 를 정상 종료 → 복사 → 그 세션에서 다시 실행.
#   powershell -File hp-install.ps1 -Staged C:\Users\Public\statbar-staging\statbar.exe
#   powershell -File hp-install.ps1 -Uninstall
param([string]$Staged = 'C:\Users\Public\statbar-staging\statbar.exe', [switch]$Uninstall)
$ErrorActionPreference = 'Stop'
$dest = 'C:\Program Files\StatBar\statbar.exe'
$user = (Get-CimInstance Win32_ComputerSystem).UserName
if (-not $user) { Write-Output '콘솔 사용자가 없음 (로그인 안 됨) — 복사만 하고 다음 로그인 때 자동 실행'; }

function Run-AsUser([string]$exe, [string]$argline, [bool]$wait) {
  $name = 'StatBarLaunch'
  $a = if ($argline) { New-ScheduledTaskAction -Execute $exe -Argument $argline } else { New-ScheduledTaskAction -Execute $exe }
  $p = New-ScheduledTaskPrincipal -UserId $user -LogonType Interactive
  $s = New-ScheduledTaskSettingsSet -ExecutionTimeLimit ([TimeSpan]::Zero) -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries
  Register-ScheduledTask -TaskName $name -Action $a -Principal $p -Settings $s -Force | Out-Null
  Start-ScheduledTask -TaskName $name
  if ($wait) {
    $t0 = Get-Date
    while (((Get-Date) - $t0).TotalSeconds -lt 15) { Start-Sleep -Milliseconds 300; if ((Get-ScheduledTask -TaskName $name).State -ne 'Running') { break } }
  } else { Start-Sleep -Seconds 2 }
  Unregister-ScheduledTask -TaskName $name -Confirm:$false
}

# 1. 돌고 있으면 정상 종료 (트레이 빈 아이콘을 지우게)
$running = Get-Process -Name statbar -ErrorAction SilentlyContinue
if ($running -and $user -and (Test-Path $dest)) {
  Run-AsUser $dest '--quit' $true
  $t0 = Get-Date
  while ((Get-Process -Name statbar -ErrorAction SilentlyContinue) -and ((Get-Date) - $t0).TotalSeconds -lt 8) { Start-Sleep -Milliseconds 300 }
}
$left = Get-Process -Name statbar -ErrorAction SilentlyContinue
if ($left) { Write-Output "정상 종료가 안 돼 강제 종료: $($left.Id -join ',')"; $left | Stop-Process -Force; Start-Sleep 1 }

if ($Uninstall) {
  Remove-Item -Recurse -Force 'C:\Program Files\StatBar' -ErrorAction SilentlyContinue
  Write-Output '제거함 (각 사용자의 자동 실행 항목은 StatBar 메뉴에서 끄거나 HKCU Run 의 StatBar 를 지우면 됨)'
  exit 0
}

# 2. 복사
New-Item -ItemType Directory -Force (Split-Path $dest) | Out-Null
Copy-Item -Force $Staged $dest
Remove-Item -Force $Staged
Write-Output ("설치: {0} ({1:N0} 바이트)" -f $dest, (Get-Item $dest).Length)

# 3. 콘솔 사용자 세션에서 실행
if ($user) {
  Run-AsUser $dest '' $false
  Start-Sleep -Seconds 2
  $p = Get-Process -Name statbar -ErrorAction SilentlyContinue | Select-Object -First 1
  if ($p) { Write-Output "실행 중: pid $($p.Id), 세션 $($p.SessionId), 사용자 $user" } else { Write-Output '실행 안 됨 — 로그 확인' }
  $sam = $user.Split('\')[-1]
  $log = "C:\Users\$sam\AppData\Local\StatBar\statbar.log"
  if (Test-Path $log) { '── 로그 (끝 12줄)'; Get-Content -Encoding utf8 $log -Tail 12 }
}
