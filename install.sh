#!/bin/zsh
# PES 브리지(pes-bridge, Rust) 원클릭 설치 — macOS
#   curl -fsSL https://raw.githubusercontent.com/clazic/pes-bridge-releases/main/install.sh | zsh
#
# 하는 일(다시 실행해도 된다 — 없는 것만 설치하고, 브리지 실행 파일은 최신판으로 바꾼다)
#   1. 실행 환경 · 조사 도구 스크립트(저장소 setup/)를 ~/.pes/bridge/setup 에, 실행 파일을 ~/.pes/bridge/bin 에 받는다
#      (GitHub Releases 의 manifest.json 에 적힌 SHA-256 · 크기를 확인한다. 서명 확인은 업데이터 pes-bridge-update 가 한다)
#   2. Node.js 26+ · Python 3.10+ · Claude Code · Codex · OpenCode 가 없으면 ~/.pes/runtime 에 받는다(sudo · Homebrew 없이, setup/bootstrap.sh)
#      — Codex · OpenCode · 조사 도구(korean-law · kordoc)는 Node 로 돈다
#   3. Claude Code 로그인이 안 돼 있으면 로그인 창을 연다
#   4. 조사 도구(kosis · vworld · sgis · korean-law · kordoc)를 설치한다(setup/tools.sh)
#   5. 브라우저 ego lite 가 없으면 설치하고 앱을 연다
#   6. API 키(KOSIS · VWorld · SGIS · LAW_OC)를 단계별로 묻는다(처음 · 빠진 키가 있을 때)
#   7. 옛 Node 브리지(worker.mjs · pes-worker)를 지우고, launchd 에 브리지(늘 켜 둠)와 업데이터(30분마다)를 등록한다
# 연결: 예전 연결(~/.config/pes-bridge/accounts · token.json · key, ~/.config/pes-worker)은 그대로 옮겨 쓴다 — 다시 「허용」하지 않아도 된다
# 환경변수: PES_BRIDGE_REPO(기본 clazic/pes-bridge-releases) · PES_BRIDGE_SRC(스크립트를 받지 않고 이 폴더를 쓴다 — 시험용)
#           PES_BRIDGE_REF(setup/ 을 받을 가지 · 꼬리표, 기본 main — 병합 전 시험 설치 · 되돌리기용. 실행 파일은 늘 최신 릴리스)
#           PES_BRIDGE_BIN · PES_BRIDGE_UPDATE_BIN(실행 파일을 받지 않고 이 파일을 쓴다 — 시험 · 직접 빌드)
#           PES_BRIDGE_TEST=1(시험: 로그인 · 키 · ego lite · launchctl 을 건너뛴다. plist 는 만든다 — 값이 꼭 1 일 때만 시험이다. 0 · true · yes · 빈 값은 실제 설치)
#           PES_BRIDGE_SKIP_RUNTIME=1(시험: 실행 환경 · 조사 도구 설치를 건너뛴다)
set -e
[[ "$(uname -s)" == Darwin ]] || { echo "이 스크립트는 macOS 용이에요. Windows 는 install.ps1 을 쓰세요(README 참고)."; exit 1; }
REPO=${PES_BRIDGE_REPO:-clazic/pes-bridge-releases}
REF=${PES_BRIDGE_REF:-refs/heads/main}
[[ $REF =~ '^[A-Za-z0-9._/-]+$' ]] || { echo "PES_BRIDGE_REF 가 맞지 않아요: $REF"; exit 1; }
DEST="$HOME/.pes/bridge"
LABEL=kr.seliq.pes-bridge
ULABEL=kr.seliq.pes-bridge-update
AGENTS="$HOME/Library/LaunchAgents"
PLIST="$AGENTS/$LABEL.plist"
UPLIST="$AGENTS/$ULABEL.plist"
TEST=; [[ ${PES_BRIDGE_TEST:-} == 1 ]] && TEST=1 # 시험 모드는 PES_BRIDGE_TEST 가 꼭 1 일 때만(끄려고 0 을 넣었는데 시험 모드가 되면 안 된다)
SKIP_RT=${PES_BRIDGE_SKIP_RUNTIME:-}
tty_ok() { [[ -z $TEST ]] && ( : < /dev/tty ) 2>/dev/null; } # 터미널을 실제로 열 수 있을 때만 묻는다(curl | zsh 여도 /dev/tty 로 묻는다)
case "$(uname -m)" in arm64) PLAT=macos-aarch64 ;; x86_64) PLAT=macos-x86_64 ;; *) echo "지원하지 않는 CPU 예요: $(uname -m)"; exit 1 ;; esac

echo "[1/7] 받기 → $DEST"
mkdir -p "$DEST/bin" "$DEST/setup"
if [[ -n ${PES_BRIDGE_SRC:-} ]]; then
  rsync -a --delete "$PES_BRIDGE_SRC/setup/" "$DEST/setup/"
else
  T=$(mktemp -d)
  curl -fsSL "https://codeload.github.com/$REPO/tar.gz/$REF" | tar -xz -C "$T" --strip-components 1
  [[ -d "$T/setup" ]] || { echo "  받은 저장소($REF)에 setup/ 이 없어요 — Rust 판이 아니에요"; rm -rf "$T"; exit 1; }
  rsync -a --delete "$T/setup/" "$DEST/setup/"
  rm -rf "$T"
fi
HERE="$DEST/setup"
[[ -f "$HERE/tools.sh" ]] || { echo "  setup/tools.sh 가 없어요 ($HERE)"; exit 1; }
# 실행 파일 넣기: 같은 폴더 임시 이름 → 이름 바꾸기(돌고 있는 옛 판은 옛 파일을 그대로 쓴다)
put_bin() { # $1 원본 파일 $2 이름
  cp "$1" "$DEST/bin/.$2.new" && chmod 755 "$DEST/bin/.$2.new" && mv -f "$DEST/bin/.$2.new" "$DEST/bin/$2"
}
# 받기 · 확인을 모두 마친 뒤에만 바꾼다 — 받기 · SHA-256 · 크기 · --version 중 하나라도 실패하면 있던 실행 파일을 그대로 두어
# 돌던 판(옛 Node 판 · 앞 Rust 판)이 계속 돈다. 옛 판 끄기는 7단계(launchd 다시 등록)에서
T=$(mktemp -d)
if [[ -n ${PES_BRIDGE_BIN:-} ]]; then
  cp "$PES_BRIDGE_BIN" "$T/pes-bridge" || { echo "  PES_BRIDGE_BIN($PES_BRIDGE_BIN)을 복사하지 못했어요 — 경로를 확인해 주세요(있던 판은 그대로 둬요)"; rm -rf "$T"; exit 1; }
  if [[ -n ${PES_BRIDGE_UPDATE_BIN:-} ]]; then
    cp "$PES_BRIDGE_UPDATE_BIN" "$T/pes-bridge-update" || { echo "  PES_BRIDGE_UPDATE_BIN($PES_BRIDGE_UPDATE_BIN)을 복사하지 못했어요 — 경로를 확인해 주세요(있던 판은 그대로 둬요)"; rm -rf "$T"; exit 1; }
  fi
else
  REL="https://github.com/$REPO/releases/latest/download"
  curl -fsSL "$REL/manifest.json" -o "$T/manifest.json" || { echo "  릴리스 목록(manifest.json)을 받지 못했어요 — 네트워크를 확인하거나 PES_BRIDGE_BIN 으로 실행 파일을 주세요."; rm -rf "$T"; exit 1; }
  for kind in bridge updater; do
    name=$([[ $kind == bridge ]] && echo pes-bridge || echo pes-bridge-update)
    file=$(/usr/bin/plutil -extract "artifacts.$PLAT.$kind.file" raw -o - "$T/manifest.json" 2>/dev/null || true)
    sum=$(/usr/bin/plutil -extract "artifacts.$PLAT.$kind.sha256" raw -o - "$T/manifest.json" 2>/dev/null || true)
    size=$(/usr/bin/plutil -extract "artifacts.$PLAT.$kind.size" raw -o - "$T/manifest.json" 2>/dev/null || true)
    if [[ -z $file || -z $sum ]]; then [[ $kind == bridge ]] && { echo "  릴리스에 이 컴퓨터($PLAT)용 브리지가 없어요."; rm -rf "$T"; exit 1; }; echo "  업데이터가 릴리스에 없어 건너뛰어요"; continue; fi
    [[ $file == */* ]] && { echo "  릴리스 목록의 파일 이름이 맞지 않아요: $file"; rm -rf "$T"; exit 1; }
    curl -fsSL "$REL/$file" -o "$T/$name" || { echo "  $name 을 받지 못했어요 — 설치하지 않아요"; rm -rf "$T"; exit 1; }
    got=$(shasum -a 256 "$T/$name" | awk '{print $1}')
    [[ $got == $sum ]] || { echo "  $name 의 SHA-256 이 목록과 달라요 — 설치하지 않아요"; rm -rf "$T"; exit 1; }
    [[ -z $size || $(stat -f %z "$T/$name") == $size ]] || { echo "  $name 의 크기가 목록과 달라요 — 설치하지 않아요"; rm -rf "$T"; exit 1; }
  done
fi
chmod 755 "$T/pes-bridge"
VER=$("$T/pes-bridge" --version 2>/dev/null) && [[ -n $VER ]] || { echo "  받은 브리지가 뜨지 않아요(--version) — 설치를 멈춰요(있던 판은 그대로 둬요)"; rm -rf "$T"; exit 1; }
put_bin "$T/pes-bridge" pes-bridge
[[ -f "$T/pes-bridge-update" ]] && put_bin "$T/pes-bridge-update" pes-bridge-update
rm -rf "$T"
echo "  pes-bridge $VER"

echo "[2/7] 실행 환경(Node.js · Python · Claude Code · Codex · OpenCode)"
if [[ -n $SKIP_RT ]]; then
  echo "  건너뜀(PES_BRIDGE_SKIP_RUNTIME)"; WPATH="$HOME/.pes/runtime/bin:$HOME/.pes/runtime/node/bin:$HOME/.local/bin:/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin"
else
  OUT="$(sh "$HERE/bootstrap.sh")"
  print -r -- "$OUT" | grep -v '^PATH ' | sed 's/^/  /'
  WPATH="$(print -r -- "$OUT" | sed -n 's/^PATH //p')"
fi
CLAUDE="$(PATH="$WPATH" command -v claude || true)"

echo "[3/7] Claude Code 로그인"
if [[ -z $CLAUDE ]]; then echo "  claude 를 찾지 못했어요 — https://claude.com/claude-code 에서 설치한 뒤 다시 실행해 주세요."; [[ -n $TEST ]] || exit 1
elif PATH="$WPATH" "$CLAUDE" auth status 2>/dev/null | grep -q '"loggedIn": *true'; then echo "  로그인돼 있어요"
elif tty_ok; then echo "  로그인 창을 열어요 — 브라우저에서 로그인을 마쳐 주세요(브리지가 이 로그인으로 일해요)"; PATH="$WPATH" "$CLAUDE" auth login < /dev/tty > /dev/tty 2>&1 || echo "  로그인을 마치지 못했어요 — 나중에 터미널에서 claude 를 실행해 로그인해 주세요"
else echo "  로그인이 필요해요 — 터미널에서 claude 를 한 번 실행해 로그인해 주세요"; fi

echo "[4/7] 조사 도구"
if [[ -n $SKIP_RT ]]; then echo "  건너뜀(PES_BRIDGE_SKIP_RUNTIME)"; else PATH="$WPATH" sh "$HERE/tools.sh" install | sed 's/^/  /'; fi

echo "[5/7] 브라우저(ego lite)"
if tty_ok; then PATH="$WPATH" sh "$HERE/tools.sh" ego | sed 's/^/  /'; else echo "  건너뜀(터미널이 아니에요)"; fi

echo "[6/7] API 키"
if tty_ok; then
  if [[ ! -f "$HOME/.pes/worker-keys-asked" ]] || PATH="$WPATH" sh "$HERE/tools.sh" check | grep -q '^KEY '; then PATH="$WPATH" sh "$HERE/tools.sh" keys; else echo "  모두 등록돼 있어요"; fi
else echo "  건너뜀 — 나중에: sh \"$HERE/tools.sh\" keys"; fi

echo "[7/7] 옛 Node 브리지 지우기 · 자동 실행(launchd) 등록"
# 예전 이름(pes-worker)으로 설치돼 있으면 정리한다 — 연결 토큰은 새 폴더로 옮겨 다시 「허용」하지 않아도 되게
OLD=kr.seliq.pes-worker
if [[ -f "$AGENTS/$OLD.plist" ]]; then [[ -n $TEST ]] || launchctl bootout "gui/$(id -u)/$OLD" 2>/dev/null || true; rm -f "$AGENTS/$OLD.plist"; echo "  예전 등록(pes-worker)을 지웠어요"; fi
if [[ -d "$HOME/.config/pes-worker" && ! -s "$HOME/.config/pes-bridge/token.json" && ! -s "$HOME/.config/pes-bridge/key" && -z "$(ls "$HOME/.config/pes-bridge/accounts" 2>/dev/null)" ]]; then mkdir -p "$HOME/.config/pes-bridge"; cp -p "$HOME/.config/pes-worker/"* "$HOME/.config/pes-bridge/" 2>/dev/null || true; chmod 600 "$HOME/.config/pes-bridge/"* 2>/dev/null || true; echo "  연결 토큰을 새 폴더로 옮겼어요"; fi
# 옛 Node 판 파일(~/.pes/bridge 바로 아래의 저장소 복사본 · ~/.pes/worker). 연결 설정(~/.config/pes-bridge)은 건드리지 않는다
for f in worker bridge pes-scripts .github README.md RELAY.md LICENSE install.sh install.ps1 uninstall.sh uninstall.ps1 .rev .gitignore AGENTS.md Cargo.toml Cargo.lock; do
  [[ -e "$DEST/$f" ]] && rm -rf "$DEST/$f" && echo "  옛 Node 판 파일을 지웠어요: $f"
done
rm -rf "$HOME/.pes/worker"
mkdir -p "$AGENTS" "$HOME/.config/pes-bridge" "$HOME/Library/Logs"
cat > "$PLIST" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>Label</key><string>$LABEL</string>
  <key>ProgramArguments</key><array><string>$DEST/bin/pes-bridge</string></array>
  <key>RunAtLoad</key><true/>
  <key>KeepAlive</key><true/>
  <key>ThrottleInterval</key><integer>10</integer>
  <key>EnvironmentVariables</key><dict><key>PATH</key><string>$WPATH</string></dict>
  <key>StandardOutPath</key><string>$HOME/Library/Logs/pes-bridge.log</string>
  <key>StandardErrorPath</key><string>$HOME/Library/Logs/pes-bridge.log</string>
</dict></plist>
EOF
if [[ -x "$DEST/bin/pes-bridge-update" ]]; then
cat > "$UPLIST" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>Label</key><string>$ULABEL</string>
  <key>ProgramArguments</key><array><string>$DEST/bin/pes-bridge-update</string></array>
  <key>RunAtLoad</key><true/>
  <key>StartInterval</key><integer>1800</integer>
  <key>StandardOutPath</key><string>$HOME/Library/Logs/pes-bridge-update.log</string>
  <key>StandardErrorPath</key><string>$HOME/Library/Logs/pes-bridge-update.log</string>
</dict></plist>
EOF
fi
/usr/bin/plutil -lint "$PLIST" >/dev/null || { echo "  launchd 등록 파일이 맞지 않아요: $PLIST"; exit 1; }
[[ -f "$UPLIST" ]] && { /usr/bin/plutil -lint "$UPLIST" >/dev/null || { echo "  launchd 등록 파일이 맞지 않아요: $UPLIST"; exit 1; }; }
if [[ -n $TEST ]]; then echo "  launchctl 은 건너뜀(PES_BRIDGE_TEST) — $PLIST"; "$DEST/bin/pes-bridge" --check | sed 's/^/  /'; echo "완료(시험)"; exit 0; fi
for L in $LABEL $ULABEL; do
  P="$AGENTS/$L.plist"; [[ -f $P ]] || continue
  launchctl bootout "gui/$(id -u)/$L" 2>/dev/null || true
  launchctl bootstrap "gui/$(id -u)" "$P" 2>/dev/null || { sleep 2; launchctl bootstrap "gui/$(id -u)" "$P"; }
  echo "  등록했어요: $L"
done
[[ -s "$HOME/.config/pes-bridge/key" || -s "$HOME/.config/pes-bridge/token.json" || -n "$(ls "$HOME/.config/pes-bridge/accounts" 2>/dev/null)" ]] || echo "  곧 브라우저에 PES 「허용」 화면이 열려요 — 허용을 누르면 PES 브리지가 스스로 연결해요."
echo ""
echo "완료. 로그: tail -f ~/Library/Logs/pes-bridge.log   (「PES 알림에 붙었어요」가 보이면 연결된 거예요)"
echo "PES 계정을 더 붙이려면: ~/.pes/bridge/bin/pes-bridge --add   (보기 --list · 떼기 --remove <번호|이메일> · 다른 브라우저에서 허용 --add --no-open)"
