#!/bin/sh
# 배포 전 검사(티켓 24 리뷰 2) — 내보낼 실행 파일마다 --build-info 를 보고,
# 시험 빌드(trust=test — debug 빌드, 시험 키 PES_UPDATE_TEST_PUBKEY 를 믿음)나 운영 공개 키가 0개인 빌드면 멈춘다.
# 배포 파일은 반드시 `cargo build --release -p pes-bridge -p pes-bridge-update` 로만 만든다(시험을 돌린 target/debug 의 것을 쓰지 않는다).
# 쓰는 법: sh scripts/release-check.sh target/release/pes-bridge target/release/pes-bridge-update
# POSIX sh(dash) 에는 pipefail 이 없다 — 아래 파이프는 출력이 비었는지로 거른다
set -eu
if [ "$#" -eq 0 ]; then
  echo "쓰는 법: sh scripts/release-check.sh <실행 파일>..." >&2
  exit 2
fi
bad=0
for exe in "$@"; do
  # 답하지 않거나 실패하는 실행 파일도 아래에서 거부한다(set -e 로 여기서 끝나지 않게)
  # 파이프 없이 받아 실행 파일의 종료 코드를 본다(POSIX sh 에는 pipefail 이 없다) — 실패하면 첫 줄이 있어도 거부
  info=$("$exe" --build-info 2>/dev/null) || info=""
  info=$(printf '%s\n' "$info" | head -n 1)
  if [ -z "$info" ]; then
    echo "거부: $exe — --build-info 에 답하지 않아요" >&2
    bad=1
    continue
  fi
  case " $info " in
    *" trust=production "*) ;;
    *)
      echo "거부: $exe — 시험 빌드예요($info). cargo build --release -p 로 다시 만드세요" >&2
      bad=1
      continue
      ;;
  esac
  keys=$(printf '%s\n' "$info" | sed -n 's/.*production_keys=\([0-9][0-9]*\).*/\1/p')
  if [ -z "$keys" ] || [ "$keys" -lt 1 ]; then
    echo "거부: $exe — 운영 공개 키가 없어요(production_keys=${keys:-?}). 이 빌드는 어떤 업데이트도 믿지 않아요" >&2
    bad=1
    continue
  fi
  echo "확인: $exe — $info"
done
exit $bad
