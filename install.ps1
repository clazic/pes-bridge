# PES 브리지(pes-bridge, Rust) 원클릭 설치 — Windows (PowerShell)
#   irm https://raw.githubusercontent.com/clazic/pes-bridge-releases/main/install.ps1 | iex
#
# 하는 일(다시 실행해도 된다 — 없는 것만 설치하고, 브리지 실행 파일은 최신판으로 바꾼다)
#   1. 실행 환경 · 조사 도구 스크립트(저장소 setup\ · pes-scripts\bootstrap.ps1)를 %USERPROFILE%\.pes\bridge\setup 에,
#      실행 파일(pes-bridge.exe · pes-bridge-update.exe)을 %USERPROFILE%\.pes\bridge\bin 에 받는다
#      (GitHub Releases 의 manifest.json 에 적힌 SHA-256 · 크기를 확인한다. 서명 확인은 업데이터 pes-bridge-update 가 한다)
#   2. Git(Git Bash) · Node.js 26+ 가 없으면 winget 으로 설치한다 — Codex · OpenCode · 조사 도구(korean-law · kordoc)는 Node 로 돈다
#   3. Claude Code 가 없으면 공식 설치기(https://claude.ai/install.ps1)로 받고, 로그인이 안 돼 있으면 로그인 창을 연다
#   4. 조사 도구(kosis · vworld · sgis · korean-law · kordoc)를 설치한다(setup\tools.ps1)
#   5. 브라우저 ego lite 가 없으면 내려받기 페이지를 연다(Windows 는 설치 스크립트가 없다)
#   6. API 키(KOSIS · VWorld · SGIS · LAW_OC)를 단계별로 묻는다(처음 · 빠진 키가 있을 때)
#   7. 옛 Node 브리지(worker.mjs · 「PES Worker」)를 지우고, 작업 스케줄러에 「PES Bridge」(로그인하면 창 없이 켜고, 꺼지면 5초 뒤 다시)와
#      「PES Bridge Update」(30분마다)를 등록한다
# 연결: 예전 연결(%USERPROFILE%\.config\pes-bridge · pes-worker)은 그대로 옮겨 쓴다 — 다시 「허용」하지 않아도 된다
# 환경변수: PES_BRIDGE_REPO(기본 clazic/pes-bridge-releases) · PES_BRIDGE_SRC(스크립트를 받지 않고 이 폴더를 쓴다 — 시험용)
#           PES_BRIDGE_REF(setup\ 을 받을 가지 · 꼬리표, 기본 main — 병합 전 시험 설치 · 되돌리기용. 실행 파일은 늘 최신 릴리스)
#           PES_BRIDGE_BIN · PES_BRIDGE_UPDATE_BIN(실행 파일을 받지 않고 이 파일을 쓴다 — 시험 · 직접 빌드)
#           PES_BRIDGE_TEST=1(시험: 로그인 · 키 · ego lite · 작업 등록을 건너뛴다 — 값이 꼭 1 일 때만 시험이다. 0 · true · yes · 빈 값은 실제 설치)
#           PES_BRIDGE_CLAUDE_INSTALLER(시험 모드만: 공식 Claude 설치기 대신 돌릴 .ps1 — 자식 PowerShell 로)
$ErrorActionPreference = "Continue"
try { [Console]::OutputEncoding = [Text.Encoding]::UTF8 } catch { }
[Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12
$Repo = if ($env:PES_BRIDGE_REPO) { $env:PES_BRIDGE_REPO } else { "clazic/pes-bridge-releases" }
$Ref = if ($env:PES_BRIDGE_REF) { $env:PES_BRIDGE_REF } else { "refs/heads/main" }
if ($Ref -notmatch '^[A-Za-z0-9._/-]+$') { Write-Host "PES_BRIDGE_REF 가 맞지 않아요: $Ref" -ForegroundColor Red; return }
$Dest = Join-Path $env:USERPROFILE ".pes\bridge"
$Bin = Join-Path $Dest "bin"
$Setup = Join-Path $Dest "setup"
$Test = ($env:PES_BRIDGE_TEST -eq "1")  # 꼭 1 일 때만 — [bool]"0" 은 $true 라 끄려고 0 을 넣으면 시험 모드가 됐다
$Interactive = (-not $Test) -and (-not $env:CI) -and [Environment]::UserInteractive
$PsExe = (Get-Process -Id $PID).Path
function Step($n, $t) { Write-Host "`n[$n/7] $t" -ForegroundColor Cyan }
function Ok($t) { Write-Host "  OK  $t" -ForegroundColor Green }
function Warn($t) { Write-Host "  !!  $t" -ForegroundColor Yellow }
function Fail($t) { Write-Host "  XX  $t" -ForegroundColor Red }
# 실행 파일 찾기 — 없으면 $null. Get-Command 결과를 받은 뒤에만 .Source 를 읽는다(엄격 모드에서 $null.Source 는 오류, FIX-bridge-ci-1)
function Find-Exe($n) { $c = Get-Command $n -ErrorAction SilentlyContinue | Select-Object -First 1; if ($c) { $c.Source } else { $null } }
function Stop-Install { if ($PSCommandPath) { exit 1 } }  # irm | iex 로 돌면 창을 닫지 않게 return 만
function Refresh-Path {
  $m = [Environment]::GetEnvironmentVariable("Path", "Machine")
  $u = [Environment]::GetEnvironmentVariable("Path", "User")
  $env:Path = "$env:USERPROFILE\.local\bin;$env:USERPROFILE\.pes\runtime\node;$env:APPDATA\npm;C:\Program Files\nodejs;C:\Program Files\Git\cmd;$m;$u"
}
function Show($line) {
  if ($line -like "OK *" -or $line -like "INSTALLED *") { Ok $line } elseif ($line -like "FAIL *" -or $line -like "MISSING *") { Fail $line } elseif ($line -like "USER *") { Warn $line } elseif ($line -like "KEY *") { Warn $line } else { Write-Host "  $line" }
}
# 돌고 있는 브리지 · 업데이터 · 옛 Node 판을 끈다 — Windows 는 돌고 있는 exe 를 바꿀 수 없다
function Stop-Bridge {
  Get-CimInstance Win32_Process -Filter "Name='wscript.exe'" -ErrorAction SilentlyContinue | Where-Object { $_.CommandLine -like "*pes*run*.vbs*" } | ForEach-Object { Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }
  Get-CimInstance Win32_Process -Filter "Name='node.exe'" -ErrorAction SilentlyContinue | Where-Object { $_.CommandLine -like "*worker.mjs*" } | ForEach-Object { Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }
  foreach ($n in @("pes-bridge", "pes-bridge-update")) { Get-Process -Name $n -ErrorAction SilentlyContinue | Where-Object { $_.Path -like "$Bin\*" } | Stop-Process -Force -ErrorAction SilentlyContinue }
}
# 실행 파일 넣기: 같은 폴더 임시 이름 → 이름 바꾸기
function Put-Bin($src, $name) {
  $tmp = Join-Path $Bin ".$name.new"
  Copy-Item $src $tmp -Force -ErrorAction Stop
  Move-Item $tmp (Join-Path $Bin $name) -Force -ErrorAction Stop
}
# 1단계에서 옛 판을 끈 뒤 설치가 멈출 때(바꾸기 실패 · 2 · 3단계 실패) 꺼 둔 판을 다시 켠다 — 작업 스케줄러(「PES Bridge」 · 옛 「PES Worker」), 없으면 run.vbs
function Start-OldBridge {
  foreach ($t in @("PES Bridge", "PES Worker")) {
    if (Get-ScheduledTask -TaskName $t -ErrorAction SilentlyContinue) { Start-ScheduledTask -TaskName $t -ErrorAction SilentlyContinue; Warn "옛 판을 다시 켰어요: 작업 「$t」"; return }
  }
  $v = Join-Path $Dest "run.vbs"
  if (Test-Path $v) { Start-Process wscript.exe -ArgumentList "`"$v`""; Warn "옛 판을 다시 켰어요: $v"; return }
  Warn "다시 켤 옛 판을 찾지 못했어요 — 설치 명령을 다시 실행해 주세요"
}

& {
Write-Host "PES 브리지(pes-bridge) 설치 ($Repo)" -ForegroundColor Cyan

Step 1 "받기 → $Dest"
New-Item -ItemType Directory -Force -Path $Bin, $Setup | Out-Null
$src = $null; $tmp = $null
if ($env:PES_BRIDGE_SRC) { $src = $env:PES_BRIDGE_SRC } else {
  $zip = Join-Path $env:TEMP "pes-bridge-$(Get-Random).zip"; $tmp = Join-Path $env:TEMP "pes-bridge-$(Get-Random)"
  try {
    Invoke-WebRequest "https://codeload.github.com/$Repo/zip/$Ref" -OutFile $zip -UseBasicParsing
    Expand-Archive $zip -DestinationPath $tmp -Force
    $src = (Get-ChildItem $tmp -Directory | Select-Object -First 1).FullName
  } catch { Fail "받지 못했어요: $($_.Exception.Message)"; Stop-Install; return }
  finally { Remove-Item $zip -Force -ErrorAction SilentlyContinue }
}
Copy-Item -Path (Join-Path $src "setup\*") -Destination $Setup -Recurse -Force
Copy-Item -Path (Join-Path $src "pes-scripts\bootstrap.ps1") -Destination $Setup -Force
if ($tmp) { Remove-Item $tmp -Recurse -Force -ErrorAction SilentlyContinue }
if (-not (Test-Path (Join-Path $Setup "tools.ps1"))) { Fail "setup\tools.ps1 이 없어요 ($Setup)"; Stop-Install; return }
# 받기 · SHA-256 · 크기 · --version 확인을 임시 폴더에서 모두 마친 뒤에만 돌던 판을 끄고 바꾼다 —
# 하나라도 실패하면 아무것도 끄지 않아 옛 판(옛 Node 판 · 앞 Rust 판)이 계속 돈다. 바꾸다 실패하면 옛 실행 파일을 되돌리고 옛 판을 다시 켠다
$dl = Join-Path $env:TEMP "pes-bridge-dl-$(Get-Random)"; New-Item -ItemType Directory -Force -Path $dl | Out-Null
try {
  if ($env:PES_BRIDGE_BIN) {
    Copy-Item $env:PES_BRIDGE_BIN (Join-Path $dl "pes-bridge.exe") -Force -ErrorAction Stop
    if ($env:PES_BRIDGE_UPDATE_BIN) { Copy-Item $env:PES_BRIDGE_UPDATE_BIN (Join-Path $dl "pes-bridge-update.exe") -Force -ErrorAction Stop }
  } else {
    $plat = "windows-x86_64"  # Windows ARM 은 x64 에뮬레이션으로 돈다
    $rel = "https://github.com/$Repo/releases/latest/download"
    $man = Invoke-RestMethod "$rel/manifest.json" -UseBasicParsing
    foreach ($k in @(@{ kind = "bridge"; name = "pes-bridge.exe" }, @{ kind = "updater"; name = "pes-bridge-update.exe" })) {
      $a = $man.artifacts.$plat.($k.kind)
      if (-not $a -or -not $a.file -or -not $a.sha256) { if ($k.kind -eq "bridge") { throw "릴리스에 이 컴퓨터($plat)용 브리지가 없어요" } else { Warn "업데이터가 릴리스에 없어 건너뛰어요"; continue } }
      if ($a.file -match '[\\/]') { throw "릴리스 목록의 파일 이름이 맞지 않아요: $($a.file)" }
      $f = Join-Path $dl $k.name
      Invoke-WebRequest "$rel/$($a.file)" -OutFile $f -UseBasicParsing
      if ((Get-FileHash $f -Algorithm SHA256).Hash.ToLower() -ne "$($a.sha256)".ToLower()) { throw "$($k.name) 의 SHA-256 이 목록과 달라요 — 설치하지 않아요" }
      if ($a.size -and (Get-Item $f).Length -ne [int64]$a.size) { throw "$($k.name) 의 크기가 목록과 달라요 — 설치하지 않아요" }
    }
  }
} catch { Fail "실행 파일을 받지 못했어요: $($_.Exception.Message) (있던 판은 그대로 둬요)"; Remove-Item $dl -Recurse -Force -ErrorAction SilentlyContinue; Stop-Install; return }
$ver = & (Join-Path $dl "pes-bridge.exe") --version 2>$null
if ($LASTEXITCODE -ne 0 -or -not $ver) { Fail "받은 브리지가 뜨지 않아요(--version) — 설치를 멈춰요(있던 판은 그대로 둬요)"; Remove-Item $dl -Recurse -Force -ErrorAction SilentlyContinue; Stop-Install; return }
# 여기서부터 바꾼다 — Windows 는 돌고 있는 exe 를 바꿀 수 없어 먼저 끈다. 바꾸기 전 실행 파일은 $dl\old 에 둔다(실패하면 되돌린다)
$old = Join-Path $dl "old"; New-Item -ItemType Directory -Force -Path $old | Out-Null
Stop-Bridge
try {
  foreach ($n in @("pes-bridge.exe", "pes-bridge-update.exe")) {
    $have = Join-Path $Bin $n
    if (Test-Path $have) { Copy-Item $have (Join-Path $old $n) -Force -ErrorAction Stop }
    $new = Join-Path $dl $n
    if (Test-Path $new) { Put-Bin $new $n }
  }
} catch {
  Fail "실행 파일을 바꾸지 못했어요: $($_.Exception.Message) — 옛 판으로 되돌려요"
  foreach ($n in @("pes-bridge.exe", "pes-bridge-update.exe")) { $o = Join-Path $old $n; if (Test-Path $o) { try { Put-Bin $o $n } catch { Warn "$n 을 되돌리지 못했어요: $($_.Exception.Message)" } } }
  Start-OldBridge
  Remove-Item $dl -Recurse -Force -ErrorAction SilentlyContinue; Stop-Install; return
}
Remove-Item $dl -Recurse -Force -ErrorAction SilentlyContinue
$Exe = Join-Path $Bin "pes-bridge.exe"
Ok "pes-bridge $ver"

Step 2 "기본 도구 (Git · Node.js 26 이상)"
$nodeCmd = $null
& $PsExe -NoProfile -ExecutionPolicy Bypass -File (Join-Path $Setup "bootstrap.ps1") | ForEach-Object {
  $l = "$_"
  if ($l -like "NODE *") { $nodeCmd = $l.Substring(5).Trim() }
  elseif ($l -like "FAIL node*") { Warn "winget 으로 Node.js 를 설치하지 못했어요 — nodejs.org 공식 파일로 받아요" }
  else { Show $l }
}
Refresh-Path
# winget 이 없거나 실패하면 nodejs.org 공식 zip 을 받아 %USERPROFILE%\.pes\runtime\node 에 둔다(관리자 권한 없이 · SHA-256 확인)
function Node-Ok { $v = & node --version 2>$null; return ($v -match '^v(\d+)\.' -and [int]$Matches[1] -ge 26) }
if (-not (Node-Ok)) {
  $ar = if ($env:PROCESSOR_ARCHITECTURE -eq "ARM64") { "arm64" } else { "x64" }
  $D = "https://nodejs.org/dist/latest-v26.x"
  try {
    $sums = (Invoke-WebRequest "$D/SHASUMS256.txt" -UseBasicParsing).Content -split "`n"
    $line = $sums | Where-Object { $_ -match "node-v[\d.]+-win-$ar\.zip$" } | Select-Object -First 1
    $sha, $file = ($line.Trim() -split '\s+')
    $zip = Join-Path $env:TEMP $file
    Invoke-WebRequest "$D/$file" -OutFile $zip -UseBasicParsing
    if ((Get-FileHash $zip -Algorithm SHA256).Hash.ToLower() -ne $sha.ToLower()) { throw "SHA-256 이 맞지 않아요" }
    $rt = Join-Path $env:USERPROFILE ".pes\runtime"; New-Item -ItemType Directory -Force -Path $rt | Out-Null
    Remove-Item (Join-Path $rt "node") -Recurse -Force -ErrorAction SilentlyContinue
    Expand-Archive $zip -DestinationPath $rt -Force
    Rename-Item (Join-Path $rt ($file -replace '\.zip$', '')) "node"
    Remove-Item $zip -ErrorAction SilentlyContinue
    $u = [Environment]::GetEnvironmentVariable("Path", "User"); $nd = Join-Path $rt "node"
    if ($u -notlike "*$nd*") { [Environment]::SetEnvironmentVariable("Path", "$nd;$u", "User") }  # 새 창 · npm 전역 도구가 찾게
    Refresh-Path
    if (Node-Ok) { Ok "INSTALLED node $(& node --version) ($nd)" }
  } catch { Fail "Node.js 를 받지 못했어요: $($_.Exception.Message)" }
}
$Node = Find-Exe node
if (-not $Node -or -not (Node-Ok)) { Fail "Node.js 26 이상이 필요해요 — https://nodejs.org 에서 설치한 뒤 새 PowerShell 창에서 다시 실행해 주세요"; Start-OldBridge; Stop-Install; return }
if (-not (Get-Command git -ErrorAction SilentlyContinue)) { Warn "Git 이 없어요 — Claude Code 가 Git Bash 를 써요. https://git-scm.com/download/win 에서 설치해 주세요" }

Step 3 "AI (Claude Code · Codex · OpenCode)"
# >>> step3 — 시험(bridge/tests/install.rs, Windows)이 이 사이를 떼어 가짜 설치기 · 빈 PATH 로 돌린다
$Claude = Find-Exe claude
if (-not $Claude) {
  Warn "Claude Code 가 없어 공식 설치기로 받아요 (https://claude.ai/install.ps1)"
  # 자식 PowerShell 로 — 같은 범위에서 irm | iex 로 돌리면 공식 설치기의 Set-StrictMode -Version Latest · $ErrorActionPreference = "Stop" · exit 가
  # 이 설치에 남는다(CI 첫 실행: 3단계 codex 찾기에서 PropertyNotFoundStrict 로 멈춤, FIX-bridge-ci-1). 시험 모드는 PES_BRIDGE_CLAUDE_INSTALLER(가짜 설치기 파일)를 쓸 수 있다
  if ($Test -and $env:PES_BRIDGE_CLAUDE_INSTALLER) { & $PsExe -NoProfile -ExecutionPolicy Bypass -File $env:PES_BRIDGE_CLAUDE_INSTALLER }
  else { & $PsExe -NoProfile -ExecutionPolicy Bypass -Command "[Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12; irm https://claude.ai/install.ps1 | iex" }
  if ($LASTEXITCODE -ne 0) { Fail "Claude Code 설치기가 실패로 끝났어요(끝 코드 $LASTEXITCODE)" }
  Refresh-Path
  $Claude = Find-Exe claude
}
if (-not $Claude) { Fail "claude 를 찾지 못했어요 — 새 PowerShell 창에서 다시 실행해 주세요"; if (-not $Test) { Start-OldBridge; Stop-Install; return } }
else {
  Ok "claude $(& $Claude --version 2>$null)"
  $st = & $Claude auth status 2>$null | Out-String
  if ($st -match '"loggedIn":\s*true') { Ok "로그인돼 있어요" }
  elseif ($Interactive) { Warn "로그인 창을 열어요 — 브라우저에서 로그인을 마쳐 주세요(브리지가 이 로그인으로 일해요)"; & $Claude auth login }
  else { Warn "로그인이 필요해요 — PowerShell 에서 claude 를 한 번 실행해 로그인해 주세요" }
}

# Codex · OpenCode — PES 「외부 AI」에서 쓸 AI로 고르면 이것으로 일한다. 없으면 npm 전역(%APPDATA%\npm)으로 받는다
foreach ($e in @(@{ n = "codex"; pkg = "@openai/codex"; login = "codex login" }, @{ n = "opencode"; pkg = "opencode-ai"; login = "opencode auth login" })) {
  $b = Find-Exe $e.n
  if ($b) { Ok "$($e.n) $(& $b --version 2>$null | Select-Object -First 1)"; continue }
  $npm = Find-Exe npm
  if (-not $npm) { Warn "$($e.n): npm 이 없어 받지 못했어요"; continue }
  Warn "$($e.n) 가 없어 받아요 (npm install -g $($e.pkg))"
  & $npm install -g $e.pkg 2>&1 | Out-Null
  Refresh-Path
  if (Get-Command $e.n -ErrorAction SilentlyContinue) { Ok "INSTALLED $($e.n) — 이 AI로 일하려면 PowerShell 에서 한 번 로그인해 주세요: $($e.login)" } else { Fail "$($e.n) 설치하지 못했어요 — npm install -g $($e.pkg)" }
}
# <<< step3

Step 4 "조사 도구 (kosis · vworld · sgis · korean-law · kordoc)"
& $PsExe -NoProfile -ExecutionPolicy Bypass -File (Join-Path $Setup "tools.ps1") install | ForEach-Object { Show "$_" }

Step 5 "브라우저 (ego lite)"
if ($Interactive) { & $PsExe -NoProfile -ExecutionPolicy Bypass -File (Join-Path $Setup "tools.ps1") ego | ForEach-Object { Show "$_" } } else { Write-Host "  건너뜀" }

Step 6 "API 키"
if ($Interactive) {
  $missing = & $PsExe -NoProfile -ExecutionPolicy Bypass -File (Join-Path $Setup "tools.ps1") check | Where-Object { "$_" -like "KEY *" }
  if (-not (Test-Path "$env:USERPROFILE\.pes\worker-keys-asked") -or $missing) { & $PsExe -NoProfile -ExecutionPolicy Bypass -File (Join-Path $Setup "tools.ps1") keys } else { Ok "모두 등록돼 있어요" }
} else { Write-Host "  건너뜀 — 나중에: powershell -ExecutionPolicy Bypass -File `"$Setup\tools.ps1`" keys" }

Step 7 "옛 Node 브리지 지우기 · 자동 실행 (작업 스케줄러 「PES Bridge」 · 「PES Bridge Update」)"
# 예전 이름(pes-worker · 「PES Worker」)으로 설치돼 있으면 정리한다 — 연결 토큰은 새 폴더로 옮겨 다시 「허용」하지 않아도 되게
Unregister-ScheduledTask -TaskName "PES Worker" -Confirm:$false -ErrorAction SilentlyContinue
Remove-Item (Join-Path ([Environment]::GetFolderPath("Startup")) "PES Worker.lnk") -ErrorAction SilentlyContinue
# 예전 설치가 작업 스케줄러 대신 시작프로그램에 넣은 바로 가기 — 작업으로 등록하면 둘이 함께 떠서 지운다(등록이 실패하면 아래에서 다시 만든다)
Remove-Item (Join-Path ([Environment]::GetFolderPath("Startup")) "PES Bridge.lnk") -ErrorAction SilentlyContinue
$OldCfg = Join-Path $env:USERPROFILE ".config\pes-worker"; $NewCfg = Join-Path $env:USERPROFILE ".config\pes-bridge"
if ((Test-Path $OldCfg) -and -not (Test-Path (Join-Path $NewCfg "token.json")) -and -not (Test-Path (Join-Path $NewCfg "key")) -and -not (Get-ChildItem (Join-Path $NewCfg "accounts") -ErrorAction SilentlyContinue)) { New-Item -ItemType Directory -Force -Path $NewCfg | Out-Null; Copy-Item -Path (Join-Path $OldCfg "*") -Destination $NewCfg -Force -ErrorAction SilentlyContinue; Ok "연결 토큰을 새 폴더로 옮겼어요" }
# 옛 Node 판 파일(설치 폴더 바로 아래의 저장소 복사본 · .pes\worker). 연결 설정은 건드리지 않는다
foreach ($f in @("worker", "bridge", "pes-scripts", ".github", "README.md", "RELAY.md", "LICENSE", "install.sh", "install.ps1", "uninstall.sh", "uninstall.ps1", ".rev", ".gitignore", "AGENTS.md", "Cargo.toml", "Cargo.lock")) {
  $p = Join-Path $Dest $f; if (Test-Path $p) { Remove-Item $p -Recurse -Force -ErrorAction SilentlyContinue; Ok "옛 Node 판 파일을 지웠어요: $f" }
}
if (-not $Test) { Remove-Item (Join-Path $env:USERPROFILE ".pes\worker") -Recurse -Force -ErrorAction SilentlyContinue }
# 창 없이 pes-bridge.exe 를 돌리는 VBScript — 끝나면(업데이트 뒤 포함) 5초 뒤 다시 켠다. 로그는 %LOCALAPPDATA%\pes-bridge\bridge.log
$LogDir = Join-Path $env:LOCALAPPDATA "pes-bridge"; New-Item -ItemType Directory -Force -Path $LogDir | Out-Null
function Write-Vbs($path, $exe, $log, $loop) {
  $cmd = "cmd /c chcp 65001 >nul & `"`"$exe`"`" >> `"`"$log`"`" 2>&1"
  $body = if ($loop) { "Do`r`n  sh.Run `"$cmd`", 0, True`r`n  WScript.Sleep 5000`r`nLoop" } else { "sh.Run `"$cmd`", 0, True" }
  $vb = "' PES 브리지(pes-bridge) — 창 없이 실행 (install.ps1 이 만든다)`r`nSet sh = CreateObject(`"WScript.Shell`")`r`n$body`r`n"
  [IO.File]::WriteAllText($path, $vb, (New-Object Text.UnicodeEncoding($false, $true)))
}
$Vbs = Join-Path $Dest "run.vbs"
Write-Vbs $Vbs $Exe (Join-Path $LogDir "bridge.log") $true
$UExe = Join-Path $Bin "pes-bridge-update.exe"
$UVbs = Join-Path $Dest "run-update.vbs"
if (Test-Path $UExe) { Write-Vbs $UVbs $UExe (Join-Path $LogDir "update.log") $false }
if ($Test) { Write-Host "  건너뜀(PES_BRIDGE_TEST) — $Vbs 만 만들었어요"; & $Exe --check | ForEach-Object { Write-Host "  $_" }; Write-Host "`n완료(시험)"; return }
$User = "$env:USERDOMAIN\$env:USERNAME"
$settings = New-ScheduledTaskSettingsSet -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries -StartWhenAvailable -ExecutionTimeLimit ([TimeSpan]::Zero) -MultipleInstances IgnoreNew
$principal = New-ScheduledTaskPrincipal -UserId $User -LogonType Interactive -RunLevel Limited
try {
  Register-ScheduledTask -TaskName "PES Bridge" -Action (New-ScheduledTaskAction -Execute "wscript.exe" -Argument "`"$Vbs`"") -Trigger (New-ScheduledTaskTrigger -AtLogOn -User $User) -Settings $settings -Principal $principal -Description "PES 브리지(pes-bridge) — https://github.com/$Repo" -Force -ErrorAction Stop | Out-Null
  Start-ScheduledTask -TaskName "PES Bridge" -ErrorAction Stop
  Ok "작업 스케줄러에 등록하고 켰어요: PES Bridge"
  if (Test-Path $UExe) {
    $t1 = New-ScheduledTaskTrigger -AtLogOn -User $User
    $t2 = New-ScheduledTaskTrigger -Once -At (Get-Date).AddMinutes(30) -RepetitionInterval (New-TimeSpan -Minutes 30)
    Register-ScheduledTask -TaskName "PES Bridge Update" -Action (New-ScheduledTaskAction -Execute "wscript.exe" -Argument "`"$UVbs`"") -Trigger @($t1, $t2) -Settings $settings -Principal $principal -Description "PES 브리지 업데이터(pes-bridge-update) — 30분마다" -Force -ErrorAction Stop | Out-Null
    Ok "작업 스케줄러에 등록했어요: PES Bridge Update(30분마다)"
  }
} catch {
  # 작업 스케줄러를 쓸 수 없으면(회사 정책 등) 시작프로그램 폴더에 넣는다(업데이터는 브리지가 부른다 — 티켓 24)
  $lnk = Join-Path ([Environment]::GetFolderPath("Startup")) "PES Bridge.lnk"
  $ws = New-Object -ComObject WScript.Shell; $s = $ws.CreateShortcut($lnk); $s.TargetPath = "wscript.exe"; $s.Arguments = "`"$Vbs`""; $s.WorkingDirectory = $Dest; $s.Save()
  Start-Process wscript.exe -ArgumentList "`"$Vbs`""
  Warn "작업 스케줄러에 등록하지 못해 시작프로그램에 넣고 켰어요: $lnk"
}
if (-not ((Test-Path "$env:USERPROFILE\.config\pes-bridge\key") -or (Test-Path "$env:USERPROFILE\.config\pes-bridge\token.json") -or (Get-ChildItem "$env:USERPROFILE\.config\pes-bridge\accounts" -ErrorAction SilentlyContinue))) { Warn "곧 브라우저에 PES 「허용」 화면이 열려요 — 허용을 누르면 PES 브리지가 스스로 연결해요." }
Write-Host "`n완료. 로그: Get-Content `"$LogDir\bridge.log`" -Wait -Tail 20   (「PES 알림에 붙었어요」가 보이면 연결된 거예요)" -ForegroundColor Cyan
Write-Host "PES 계정을 더 붙이려면: & `"$Exe`" --add   (보기 --list · 떼기 --remove <번호|이메일> · 다른 브라우저에서 허용 --add --no-open)"
}
