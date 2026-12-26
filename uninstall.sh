#!/bin/sh
# PES 브리지(pes-bridge) 끄기 · 지우기 — macOS
#   curl -fsSL https://raw.githubusercontent.com/clazic/pes-bridge-releases/main/uninstall.sh | sh
# launchd 등록(브리지 · 업데이터)과 설치 폴더(~/.pes/bridge: 실행 파일 · 스크립트 · 업데이트 상태), 작업 폴더(~/.pes/work)를 지운다.
# 연결 토큰(~/.config/pes-bridge)은 PES_BRIDGE_PURGE=1 일 때만 지운다. 조사 도구 · API 키 · Node.js · Claude Code 는 그대로 둔다(다른 데서도 쓴다).
# 옛 Node 판(pes-worker · ~/.pes/worker)도 함께 지운다. PES_BRIDGE_TEST=1(시험): launchctl 은 부르지 않고 파일만 지운다 — 값이 꼭 1 일 때만 시험이다(0 · true · yes 는 실제로 끈다).
TEST=; [ "${PES_BRIDGE_TEST:-}" = 1 ] && TEST=1
for L in kr.seliq.pes-bridge kr.seliq.pes-bridge-update kr.seliq.pes-worker; do
  [ -n "$TEST" ] || { launchctl bootout "gui/$(id -u)/$L" 2>/dev/null && echo "껐어요: $L"; }
  rm -f "$HOME/Library/LaunchAgents/$L.plist"
done
rm -rf "$HOME/.pes/bridge" "$HOME/.pes/worker" "$HOME/.pes/work"
[ "${PES_BRIDGE_PURGE:-}" = 1 ] && rm -rf "$HOME/.config/pes-bridge" "$HOME/.config/pes-worker" && echo "연결 토큰도 지웠어요"
echo "지웠어요. 다시 설치: curl -fsSL https://raw.githubusercontent.com/clazic/pes-bridge-releases/main/install.sh | zsh"
