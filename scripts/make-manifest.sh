#!/bin/sh
# 목록 파일(manifest.json) 만들기 — 릴리스 차례 U6, 설계 research/24 4-3.
# release-build.yml 산출물 3묶음(gh run download 로 받은 폴더)에서 실행 파일 6개를 릴리스 이름으로 복사하고,
# 복사본의 SHA-256 · 크기로 manifest.json 을 표준 출력에 쓴다. 서명은 하지 않는다(scripts/sign-manifest.sh, docs/RELEASE.md).
#
# 쓰는 법: sh scripts/make-manifest.sh <판> <받은 산출물 폴더> [<올릴 파일 폴더>] > manifest.json
#   <판>          0.1.0 꼴(semver, 앞에 v 없이). bridge/Cargo.toml · update/Cargo.toml 의 판과 같아야 한다
#   <받은 산출물>  <폴더>/pes-bridge-<플랫폼>/pes-bridge[.exe] · pes-bridge-update[.exe]
#                 (gh run download <run> -R clazic/pes-bridge -D <폴더> 의 꼴)
#   <올릴 폴더>    이름 바꾼 복사본을 둘 곳. 없으면 <받은 산출물>/upload
# 고를 수 있는 값(환경 변수, 없으면 기본값):
#   PES_NOTES_KO="한 줄 설명"   notes_ko(한 줄, 따옴표 · 역빗금은 이스케이프)
#   PES_UPDATER_MIN=0.1.0       updater_min(이보다 낮은 업데이터는 브리지가 먼저 업데이터를 바꾼다). 기본 빈값
#   PES_NEEDS_REINSTALL=1       needs_reinstall true(자동 업데이트로 깔지 않고 설치 명령을 다시 실행하게). 기본 false
# 잘못된 입력(판 꼴 · Cargo 판과 다름 · 빠진 파일 · 빈 파일)은 아무것도 출력하지 않고 이유를 알리고 멈춘다(종료 코드 1, 쓰는 법 틀림 2).
set -eu

die() {
  printf '멈춤: %s\n' "$*" >&2
  exit 1
}

if [ "$#" -lt 2 ] || [ "$#" -gt 3 ]; then
  echo "쓰는 법: sh scripts/make-manifest.sh <판> <받은 산출물 폴더> [<올릴 파일 폴더>] > manifest.json" >&2
  exit 2
fi

ver=$1
src=$2
out=${3:-$src/upload}
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/.." && pwd)

# semver 「주.부.수」 — 숫자만, 앞자리 0 없음(0 자체는 됨), 날짜 판(주 2000 이상)은 업데이터가 판으로 치지 않으니 거절
check_semver() {
  v=$1
  case "$v" in
    '' | *[!0-9.]* | .* | *. | *..*) return 1 ;;
  esac
  rest=$v
  n=0
  while :; do
    part=${rest%%.*}
    case "$part" in 0?*) return 1 ;; esac
    n=$((n + 1))
    if [ "$part" = "$rest" ]; then break; fi
    rest=${rest#*.}
  done
  [ "$n" -eq 3 ] || return 1
  major=${v%%.*}
  [ "${#major}" -le 4 ] && [ "$major" -lt 2000 ]
}

check_semver "$ver" || die "판 꼴이 틀려요: '$ver' — 0.1.0 꼴(앞에 v 없이, 숫자 셋)로 주세요"

for c in bridge/Cargo.toml update/Cargo.toml; do
  [ -f "$root/$c" ] || die "$c 를 찾지 못했어요($root)"
  cv=$(sed -n 's/^version = "\(.*\)"$/\1/p' "$root/$c" | head -n 1)
  [ "$cv" = "$ver" ] || die "$c 의 판($cv)과 준 판($ver)이 달라요 — 꼬리표를 단 커밋의 판으로 만드세요"
done

notes=${PES_NOTES_KO:-}
case "$notes" in
  *[[:cntrl:]]*) die "PES_NOTES_KO 는 한 줄이어야 해요(줄바꿈 · 탭 · 제어 문자 없이)" ;;
esac
notes=$(printf '%s' "$notes" | sed 's/\\/\\\\/g; s/"/\\"/g')

umin=${PES_UPDATER_MIN:-}
if [ -n "$umin" ]; then
  check_semver "$umin" || die "PES_UPDATER_MIN 꼴이 틀려요: '$umin' — 0.1.0 꼴로 주세요"
fi

case "${PES_NEEDS_REINSTALL:-}" in
  '' | 0) reinstall=false ;;
  1) reinstall=true ;;
  *) die "PES_NEEDS_REINSTALL 은 1 또는 0 이어야 해요: '${PES_NEEDS_REINSTALL}'" ;;
esac

[ -d "$src" ] || die "받은 산출물 폴더가 없어요: $src"

if command -v sha256sum >/dev/null 2>&1; then
  sha() { sha256sum "$1" | awk '{print $1}'; }
elif command -v shasum >/dev/null 2>&1; then
  sha() { shasum -a 256 "$1" | awk '{print $1}'; }
else
  die "sha256sum · shasum 이 없어요 — SHA-256 을 셀 수 없어요"
fi

# 빠진 파일은 복사하기 전에 모두 찾아 한 번에 알린다
missing=""
for plat in macos-aarch64 macos-x86_64 windows-x86_64; do
  case "$plat" in windows-*) exe=".exe" ;; *) exe="" ;; esac
  for base in pes-bridge pes-bridge-update; do
    f="$src/pes-bridge-$plat/$base$exe"
    if [ ! -f "$f" ]; then
      missing="$missing $f"
    elif [ ! -s "$f" ]; then
      die "빈 파일이에요: $f"
    fi
  done
done
[ -z "$missing" ] || die "산출물에 파일이 없어요:$missing (release-build 3묶음을 모두 받았는지 보세요)"

for d in "$src"/*; do
  [ -d "$d" ] || continue
  case "${d##*/}" in
    pes-bridge-macos-aarch64 | pes-bridge-macos-x86_64 | pes-bridge-windows-x86_64) ;;
    "${out##*/}") ;;
    *) echo "알림: 모르는 폴더는 쓰지 않아요: $d" >&2 ;;
  esac
done

mkdir -p "$out" || die "올릴 폴더를 만들지 못했어요: $out"

# 한 플랫폼의 bridge · updater 묶음(JSON 조각). 해시 · 크기는 복사본에서 잰다(올리는 파일 그대로)
entry() {
  plat=$1
  exe=$2
  body=""
  for kind in bridge updater; do
    case "$kind" in bridge) base=pes-bridge ;; *) base=pes-bridge-update ;; esac
    in="$src/pes-bridge-$plat/$base$exe"
    name="$base-$ver-$plat$exe"
    cp "$in" "$out/$name.tmp" || die "복사하지 못했어요: $in"
    chmod 755 "$out/$name.tmp"
    mv -f "$out/$name.tmp" "$out/$name" || die "이름을 바꾸지 못했어요: $out/$name"
    sum=$(sha "$out/$name")
    size=$(wc -c <"$out/$name" | tr -d ' ')
    case "$sum" in *[!0-9a-f]* | '') die "SHA-256 을 세지 못했어요: $out/$name" ;; esac
    [ "${#sum}" -eq 64 ] || die "SHA-256 을 세지 못했어요: $out/$name"
    eval "sum_$kind=\$sum"
    [ -n "$body" ] && body="$body,
"
    body="$body      \"$kind\": { \"file\": \"$name\", \"sha256\": \"$sum\", \"size\": $size }"
  done
  # 같은 파일을 두 번 받은 실수(브리지 자리에 업데이터 등)를 막는다
  [ "$sum_bridge" != "$sum_updater" ] || die "$plat 의 브리지와 업데이터가 같은 파일이에요 — 산출물을 다시 보세요"
  printf '    "%s": {\n%s\n    }' "$plat" "$body"
}

a1=$(entry macos-aarch64 "")
a2=$(entry macos-x86_64 "")
a3=$(entry windows-x86_64 ".exe")
at=$(date -u +%Y-%m-%dT%H:%M:%SZ)

# 모두 끝난 뒤에만 출력한다(도중에 멈추면 표준 출력은 비어 있다)
cat <<EOF
{
  "schema": 1,
  "channel": "stable",
  "version": "$ver",
  "released_at": "$at",
  "needs_reinstall": $reinstall,
  "updater_min": "$umin",
  "notes_ko": "$notes",
  "artifacts": {
$a1,
$a2,
$a3
  }
}
EOF
echo "만듦: 실행 파일 6개 → $out (manifest.json 은 표준 출력)" >&2
