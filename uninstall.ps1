# PES 브리지(pes-bridge) 끄기 · 지우기 — Windows (PowerShell)
#   irm https://raw.githubusercontent.com/clazic/pes-bridge-releases/main/uninstall.ps1 | iex
# 작업 스케줄러 「PES Bridge」 · 「PES Bridge Update」 · 시작프로그램 바로가기 · 설치 폴더(%USERPROFILE%\.pes\bridge: 실행 파일 · 스크립트 · 업데이트 상태) · 작업 폴더(.pes\work)를 지운다.
# 연결 토큰(%USERPROFILE%\.config\pes-bridge)은 $env:PES_BRIDGE_PURGE='1' 일 때만 지운다. 조사 도구 · API 키 · Node.js · Claude Code 는 그대로 둔다.
# 옛 Node 판(「PES Worker」 · .pes\worker)도 함께 지운다.
try { [Console]::OutputEncoding = [Text.Encoding]::UTF8 } catch { }
$Bin = Join-Path $env:USERPROFILE ".pes\bridge\bin"
foreach ($t in @("PES Bridge", "PES Bridge Update", "PES Worker")) { Unregister-ScheduledTask -TaskName $t -Confirm:$false -ErrorAction SilentlyContinue }
foreach ($l in @("PES Bridge.lnk", "PES Worker.lnk")) { Remove-Item (Join-Path ([Environment]::GetFolderPath("Startup")) $l) -ErrorAction SilentlyContinue }
Get-CimInstance Win32_Process -Filter "Name='wscript.exe'" -ErrorAction SilentlyContinue | Where-Object { $_.CommandLine -like "*pes*run*.vbs*" } | ForEach-Object { Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }
Get-CimInstance Win32_Process -Filter "Name='node.exe'" -ErrorAction SilentlyContinue | Where-Object { $_.CommandLine -like "*worker.mjs*" } | ForEach-Object { Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }
foreach ($n in @("pes-bridge", "pes-bridge-update")) { Get-Process -Name $n -ErrorAction SilentlyContinue | Where-Object { $_.Path -like "$Bin\*" } | Stop-Process -Force -ErrorAction SilentlyContinue }
Start-Sleep -Seconds 1
foreach ($d in @(".pes\bridge", ".pes\worker", ".pes\work")) { Remove-Item (Join-Path $env:USERPROFILE $d) -Recurse -Force -ErrorAction SilentlyContinue }
if ($env:PES_BRIDGE_PURGE -eq "1") { foreach ($d in @(".config\pes-bridge", ".config\pes-worker")) { Remove-Item (Join-Path $env:USERPROFILE $d) -Recurse -Force -ErrorAction SilentlyContinue }; Write-Host "연결 토큰도 지웠어요" }
Write-Host "지웠어요. 다시 설치: irm https://raw.githubusercontent.com/clazic/pes-bridge-releases/main/install.ps1 | iex"
