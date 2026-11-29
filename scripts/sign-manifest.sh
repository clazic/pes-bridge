#!/bin/sh
# 목록 파일 서명 — 사람이 개발 Mac 에서 손으로 돌린다(설계 research/24 6-4, docs/RELEASE.md (라)).
# minisign -S 로 manifest.json 에 서명하고(믿을 수 있는 주석 「pes-bridge <판> <채널>」), 곧바로 공개 키로 minisign -V 확인까지 한다.
# 이 스크립트는 비밀 키 파일을 열지 않는다 — 경로만 minisign 에 넘기고, 암호는 minisign 이 직접 묻는다.
#
# 쓰는 법: sh scripts/sign-manifest.sh <비밀 키> <공개 키> [<manifest.json>]
#   <비밀 키>  예: ~/.minisign/pes-bridge.key(운영 키) 또는 오프라인 장치의 pes-bridge-next.key(다음 키)
#              저장소 안 · 다른 git 작업 폴더 안 경로는 거절한다
#   <공개 키>  그 비밀 키의 짝 .pub. 둘째 줄(base64)이 update-core/src/trust.rs PRODUCTION_KEYS 에 있어야 한다
#              (박히지 않은 키로 서명하면 어떤 업데이터도 믿지 않는다)
#   <manifest.json> 없으면 지금 폴더의 manifest.json. 서명은 같은 폴더의 manifest.json.minisig
# 시험용: PES_SIGN_TRUST_FILE 로 PRODUCTION_KEYS 를 읽을 파일을 바꿀 수 있다(기본 저장소의 update-core/src/trust.rs).
set -eu

die() {
  printf '멈춤: %s\n' "$*" >&2
  exit 1
}

if [ "$#" -lt 2 ] || [ "$#" -gt 3 ]; then
  echo "쓰는 법: sh scripts/sign-manifest.sh <비밀 키> <공개 키> [<manifest.json>]" >&2
  exit 2
fi
key=$1
pub=$2
man=${3:-manifest.json}
here=$(cd "$(dirname "$0")" && pwd -P)
root=$(cd "$here/.." && pwd -P)
trust=${PES_SIGN_TRUST_FILE:-$root/update-core/src/trust.rs}

command -v minisign >/dev/null 2>&1 || die "minisign 이 없어요 — brew install minisign 으로 설치한 뒤 다시 돌려 주세요"

# 목록 본문의 판 · 채널(make-manifest.sh 가 쓴 꼴: 한 줄에 칸 하나)
[ -f "$man" ] || die "목록 파일이 없어요: $man"
ver=$(sed -n 's/^  "version": "\([^"]*\)",*$/\1/p' "$man" | head -n 1)
chan=$(sed -n 's/^  "channel": "\([^"]*\)",*$/\1/p' "$man" | head -n 1)
[ -n "$ver" ] || die "목록에서 version 을 읽지 못했어요: $man (scripts/make-manifest.sh 로 만든 파일인지 보세요)"
[ "$chan" = "stable" ] || die "목록의 channel 이 stable 이 아니에요('$chan') — 업데이터는 stable 만 받아요"
comment="pes-bridge $ver $chan"

# 비밀 키 경로: 저장소 안이면 거절(커밋 · 복사 사고를 막는다). 파일 내용은 보지 않는다
# 심볼릭 링크는 끝까지 풀어 실제 파일 자리로 본다(저장소 밖 링크가 저장소 안 파일을 가리키는 경우)
real=$key
hops=0
while [ -L "$real" ]; do
  hops=$((hops + 1))
  [ "$hops" -le 40 ] || die "비밀 키 심볼릭 링크가 너무 깊어요: $key"
  l=$(readlink "$real") || die "비밀 키 심볼릭 링크를 읽지 못했어요: $real"
  case "$l" in
    /*) real=$l ;;
    *) real=$(dirname "$real")/$l ;;
  esac
done
kdir=$(cd "$(dirname "$real")" 2>/dev/null && pwd -P) || die "비밀 키 폴더가 없어요: $real"
case "$kdir/" in
  "$root"/*) die "비밀 키가 이 저장소 안에 있어요($kdir) — 저장소 밖(예: ~/.minisign)으로 옮기세요" ;;
esac
# --git-dir 는 작업 폴더 안과 .git 폴더 안 둘 다에서 답한다(--is-inside-work-tree 는 .git 안에서 false)
if command -v git >/dev/null 2>&1 && git -C "$kdir" rev-parse --git-dir >/dev/null 2>&1; then
  die "비밀 키가 git 저장소(작업 폴더 또는 .git) 안에 있어요($kdir) — 저장소가 아닌 곳으로 옮기세요"
fi
[ -f "$real" ] || die "비밀 키 파일이 없어요: $key"

# 공개 키가 실행 파일에 박힌 키인지(PRODUCTION_KEYS — 운영 키 · 다음 키 둘 중 하나)
[ -f "$pub" ] || die "공개 키 파일이 없어요: $pub"
pk=$(sed -n '2p' "$pub" | tr -d ' \r')
case "$pk" in
  RW* ) ;;
  *) die "공개 키 꼴이 아니에요: $pub (둘째 줄이 RW 로 시작하는 base64 여야 해요)" ;;
esac
case "$pk" in *[!A-Za-z0-9+/=]*) die "공개 키 꼴이 아니에요: $pub" ;; esac
[ -f "$trust" ] || die "PRODUCTION_KEYS 파일이 없어요: $trust"
# PRODUCTION_KEYS 배열 안(선언 줄부터 첫 「];」까지)만 본다 — 주석 · 다른 상수의 같은 글자는 치지 않는다.
# 배열 안의 주석 줄(// 로 시작)은 뺀다. 줄 끝 주석은 자르지 않는다(base64 키에 // 가 들어갈 수 있다)
keys=$(awk '/^[[:space:]]*pub const PRODUCTION_KEYS/ { on = 1 } on && !/^[[:space:]]*\/\// { print } on && /\];/ { exit }' "$trust")
printf '%s\n' "$keys" | grep -F "\"$pk\"" >/dev/null 2>&1 ||
  die "이 공개 키가 PRODUCTION_KEYS($trust)에 없어요 — 박히지 않은 키의 서명은 업데이터가 믿지 않아요. docs/RELEASE.md (나) 를 먼저 하세요"

sig="$man.minisig"
rm -f "$sig"
echo "서명: $man — 믿을 수 있는 주석 「$comment」 (암호는 minisign 이 물어요)" >&2
minisign -S -s "$key" -m "$man" -x "$sig" -t "$comment" || {
  rm -f "$sig"
  die "minisign 서명이 실패했어요"
}
if ! minisign -V -p "$pub" -m "$man" -x "$sig" >/dev/null; then
  rm -f "$sig"
  die "서명 확인(minisign -V)이 실패했어요 — 서명 파일을 지웠어요. 비밀 키와 공개 키가 짝인지 보세요"
fi
got=$(sed -n '3p' "$sig")
if [ "$got" != "trusted comment: $comment" ]; then
  rm -f "$sig"
  die "서명의 믿을 수 있는 주석이 달라요('$got') — 서명 파일을 지웠어요"
fi
echo "확인: $sig — $comment. 이제 $man 을 한 글자도 고치지 마세요" >&2
