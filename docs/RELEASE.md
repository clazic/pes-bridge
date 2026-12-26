# pes-bridge 릴리스 차례

첫 Rust 판(`v0.1.0`)을 기준으로 쓴 차례다. 결정 근거: think-pes `docs/adr/0010-node-to-rust-bridge-migration.md`(순서), 설계 `research/24-bridge-updater-design.md` 4-3(목록 파일) · 6절(서명), 릴리스 계획 `reports/bridge-release-plan.md`.

- **저장소 두 개**: 소스는 비공개 `clazic/pes-bridge`, 산출물은 공개 `clazic/pes-bridge-releases`(릴리스 파일 · 설치 스크립트). 사용자 설치 명령 · 설치기 · 업데이터는 공개 저장소만 본다.
- 「판」은 모두 **브리지 판**(`bridge/Cargo.toml` 의 semver, 브리지 · 업데이터 같은 판)이다.
- **[승인]** 이 붙은 단계는 바깥에 쓰거나 사용자에게 닿는 일이라 단계마다 따로 승인을 받고 사람이 한다.
- 서명 키는 **두 개**다: 운영 키(평소 서명) + 다음 키(운영 키를 잃거나 샜을 때 넘어갈 키). 두 공개 키를 첫 판부터 실행 파일에 박는다.
- 비밀 키는 저장소 · m1 · 클라우드 동기화 폴더에 두지 않는다. 저장소는 두 겹으로 막는다: `.gitignore` 가 비밀 키 파일 이름(`minisign -G` 가 만드는 `*.key` · 기본 이름 `minisign.key`, 덧막이로 잘못 붙인 확장자 `*.minisign`)을 빼고, 이름과 상관없이 시험 `repo_no_secret_key`(`update/tests/update.rs`, CI 의 `cargo test` 에서 돎)가 비밀 키 파일 첫 줄 꼴이 저장소 파일에 있으면 실패한다. 서명 파일 `.minisig` 는 비밀이 아니라 막지 않는다.

## (가) 키 만들기 — [승인 · 사람] 저장소 밖에서, 한 번

ADR 0010 대로 키 만들기는 사람이 직접 하는 단계다. 에이전트는 키를 만들거나 키 파일을 열지 않고, 공개 키 둘째 줄 두 개만 받는다.

```sh
brew install minisign
# 저장소가 아닌 폴더에서. -W(암호 없음)는 쓰지 않는다. 암호를 두 번 묻는다
mkdir -p ~/.minisign && chmod 700 ~/.minisign
minisign -G -s ~/.minisign/pes-bridge.key -p ~/.minisign/pes-bridge.pub
# 다음 키는 처음부터 다른 오프라인 저장 장치에서 만든다(개발 Mac 에 남기지 않는다)
minisign -G -s /Volumes/<오프라인2>/pes-bridge-next.key -p /Volumes/<오프라인2>/pes-bridge-next.pub
```

- 두 암호는 비밀번호 관리자에 따로 적는다. 키 파일과 같은 장치에 적지 않는다.
- 운영 비밀 키 사본 하나를 암호화된 오프라인 저장 장치(다음 키와 다른 장치)에 둔다.
- 백업 확인: 사본으로 아무 파일이나 서명하고 `minisign -V -p ~/.minisign/pes-bridge.pub -m <파일>` 로 확인한다(해마다 한 번 더).
- 확인: `git status --ignored` 에 키 파일이 보이지 않아야 한다.

## (나) 공개 키를 PRODUCTION_KEYS 에 넣는 커밋 — [승인]

1. 각 `.pub` 의 **둘째 줄**(`RW` 로 시작하는 base64)만 가져온다. 공개 키는 비밀이 아니다.
2. `update-core/src/trust.rs`:
   ```rust
   pub const PRODUCTION_KEYS: &[&str] = &["RW…운영 키…", "RW…다음 키…"];
   ```
   같은 자리 주석의 「아직 운영 키를 만들지 않았다」 줄도 고친다.
3. `cargo fmt` · `cargo clippy --workspace --all-targets -- -D warnings` · `cargo test --workspace`(시험 `production_keys_are_minisign_public_keys_at_most_two` 가 꼴을 본다).
4. `cargo build --release -p pes-bridge -p pes-bridge-update` 뒤 `sh scripts/release-check.sh target/release/pes-bridge target/release/pes-bridge-update` 가 `production_keys=2` 로 통과.
5. [승인] 커밋 push → CI `test install` 초록. Actions 가 돌지 않으면(아래 「Actions 가 돌지 않을 때」) Mac 과 Windows PC 에서 `cargo test --workspace` 와 시험 설치를 직접 돌려 대신한다.

순서 주의: `release-build.yml` 의 검사가 `production_keys>=1` 을 요구하므로, 이 커밋 **전에** 꼬리표를 달면 빌드가 「운영 공개 키가 없어요」로 실패한다(안전장치).

## (다) 꼬리표 → 배포 빌드 산출물 받기 — [승인]

```sh
git tag -a v0.1.0 -m "pes-bridge 0.1.0"     # 공개 키를 넣은 커밋 위에
git push origin v0.1.0                       # [승인]
```

- `release build` 워크플로가 macOS arm64 · macOS x86_64 · Windows x86_64 에서 `cargo build --release --locked` 와 `release-check.sh` 를 돌리고 산출물 3묶음(`pes-bridge-<플랫폼>`)을 남긴다. 릴리스는 만들지 않는다.
- 받기: `gh run download <run> -R clazic/pes-bridge -D ~/pes-release/0.1.0`
- 맥 두 가지는 `sh scripts/release-check.sh ~/pes-release/0.1.0/pes-bridge-macos-*/pes-bridge*` 로 다시 본다(받은 파일에 실행 권한이 없으면 `chmod +x` 먼저). Windows 것은 Windows PC 에서 `pes-bridge.exe --build-info`.

### Actions 가 돌지 않을 때 — 로컬 빌드

비공개 저장소의 GitHub Actions 는 결제 문제로 시작하지 못할 수 있다(2026-12-21 `pes-humanize` 에서 확인). 그때는 꼬리표를 단 커밋에서 직접 빌드해 (다)의 산출물 폴더 꼴로 모은다. 그 다음 (라)는 같다.

```sh
git switch --detach v0.1.0     # 소스 작업 폴더, 고친 것 없이
rustup target add aarch64-apple-darwin x86_64-apple-darwin x86_64-pc-windows-gnu   # 처음 한 번
export CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER=x86_64-w64-mingw32-gcc            # brew install mingw-w64
OUT=~/pes-release/0.1.0
for p in macos-aarch64:aarch64-apple-darwin: macos-x86_64:x86_64-apple-darwin: windows-x86_64:x86_64-pc-windows-gnu:.exe; do
  plat=${p%%:*}; rest=${p#*:}; target=${rest%%:*}; exe=${rest#*:}
  cargo build --release --locked -p pes-bridge -p pes-bridge-update --target "$target" || break
  mkdir -p "$OUT/pes-bridge-$plat"
  cp "target/$target/release/pes-bridge$exe" "target/$target/release/pes-bridge-update$exe" "$OUT/pes-bridge-$plat/"
done
sh scripts/release-check.sh "$OUT"/pes-bridge-macos-*/pes-bridge*
```

- Intel Mac 것을 Apple Silicon 에서 검사하려면 Rosetta 가 필요하다(없으면 `release-check.sh` 가 「--build-info 에 답하지 않아요」로 거부한다). 설치: `softwareupdate --install-rosetta`.
- Windows 것은 Mac 에서 실행할 수 없다. 공개하기 전에 Windows PC 에서 `pes-bridge.exe --build-info` · `pes-bridge-update.exe --build-info` 가 `trust=production` · `production_keys>=1` 인지 본다.
- CI 는 MSVC 로 만들고 이 길은 GNU(mingw)로 만든다. 처음 이 길로 낼 때는 (바) 시험 PC 설치에서 Windows 를 빠뜨리지 않는다. GNU 빌드에 문제가 있으면 Windows PC 에서 `cargo build --release --locked -p pes-bridge -p pes-bridge-update` 로 만든다.
- 로컬 빌드로는 `cargo test` 가 Windows 에서 돌지 않는다. Windows PC 에서 따로 돌린다.

## (라) 목록 파일 만들기 → 서명

```sh
# 1. 이름 바꾼 복사본 6개 + manifest.json
sh scripts/make-manifest.sh 0.1.0 ~/pes-release/0.1.0 > ~/pes-release/0.1.0/manifest.json
# 2. 서명(운영 키). 암호는 minisign 이 묻는다. 서명 뒤 minisign -V 로 확인까지 한다
sh scripts/sign-manifest.sh ~/.minisign/pes-bridge.key ~/.minisign/pes-bridge.pub ~/pes-release/0.1.0/manifest.json
```

`make-manifest.sh`:
- 입력은 판과 받은 산출물 폴더(`<폴더>/pes-bridge-<플랫폼>/pes-bridge[.exe]` · `pes-bridge-update[.exe]`), 셋째 인자로 복사본 폴더(기본 `<폴더>/upload`).
- 파일 이름: `pes-bridge-<판>-<플랫폼>` · `pes-bridge-update-<판>-<플랫폼>`, Windows 는 끝에 `.exe`. 플랫폼은 `macos-aarch64` · `macos-x86_64` · `windows-x86_64`(업데이터의 `platform_key()` 와 설치기가 보는 열쇠).
- 목록은 설계 4-3 꼴: `schema 1` · `channel stable` · `version` · `released_at`(UTC) · `needs_reinstall` · `updater_min` · `notes_ko` · `artifacts.<플랫폼>.{bridge,updater}.{file,sha256,size}`. 해시 · 크기는 복사본에서 잰다.
- 고를 수 있는 값: `PES_NOTES_KO="한 줄 설명"`, `PES_UPDATER_MIN=0.1.0`(기본 빈값), `PES_NEEDS_REINSTALL=1`(기본 false).
- 멈추는 경우(아무것도 출력하지 않음): 판 꼴이 `0.1.0` 꼴이 아님(`v` 붙임 · 숫자 둘 · 뒤꼬리 등), `bridge/Cargo.toml` · `update/Cargo.toml` 판과 다름, 파일 빠짐 · 빈 파일, 한 플랫폼의 브리지와 업데이터가 같은 파일.

`sign-manifest.sh`:
- `minisign -S -s <비밀 키> -m manifest.json -x manifest.json.minisig -t "pes-bridge <판> stable"` 를 부르고 `minisign -V -p <공개 키>` 로 확인, 서명의 셋째 줄(믿을 수 있는 주석)까지 본다. 실패하면 서명 파일을 지운다.
- 거절: minisign 없음(`brew install minisign` 안내), 비밀 키가 이 저장소 안 · 다른 git 작업 폴더 안 · 어떤 저장소의 `.git` 폴더 안(심볼릭 링크는 끝까지 풀어 실제 자리로 봄), 공개 키가 `update-core/src/trust.rs` 의 `PRODUCTION_KEYS` 배열 안에 없음(주석 · 다른 상수에 같은 글자가 있어도 치지 않음), 목록의 channel 이 stable 이 아님.
- 이 스크립트는 비밀 키 파일을 열지 않는다(경로만 minisign 에 넘김).
- **다음 키로 서명하는 길**(운영 키를 잃거나 샜을 때): 오프라인 장치를 꽂고 `sh scripts/sign-manifest.sh /Volumes/<오프라인2>/pes-bridge-next.key /Volumes/<오프라인2>/pes-bridge-next.pub manifest.json`. 이 판은 반드시 **판을 올려** 내고, 같은 판에서 `PRODUCTION_KEYS` 를 「다음 키 + 새로 만든 다음 키」로 바꾼다. 샜을 때는 최소 브리지 판(PES 서버 `MIN_BRIDGE_VERSION`)도 그 판으로 올린다 — [승인 · 배포].
- 서명한 뒤 `manifest.json` 을 한 글자도 고치지 않는다(고치면 다시 서명).

리허설(공개 전, 권함): 맥 배포 빌드의 `pes-bridge-update` 를 임시 폴더로 돌린다 — `PES_UPDATE_HOME=<임시> PES_UPDATE_URL=http://127.0.0.1:<포트>/manifest.json`. 목록 · 서명 · 실행 파일을 그 로컬 서버에서 주고 로그에 서명 확인 통과가 남는지 본다(minisign 기본 서명 꼴이 업데이터와 맞는지 여기서 처음 확인된다).
- 리허설에서 볼 것: 진짜 minisign 의 기본 서명이 **미리 해시한 꼴**인지 — 업데이터가 `verify(.., false)` 로 옛 꼴을 받지 않으므로, 서명 확인 통과가 로그에 남으면 맞는 것이다. 옛 꼴이면 업데이터가 「서명 실패」로 거부한다(그때는 공개하지 않고 서명 명령을 고친다).

## (마) 릴리스 올리기 · 공개 — [승인 · 바깥 쓰기]

먼저 **설치 파일과 꼬리표를 공개 저장소에 올린다.** 설치기는 `setup/` · `pes-scripts/bootstrap.ps1` 을 공개 저장소에서 받고, `gh release create --verify-tag` 는 그 저장소에 꼬리표가 있어야 한다. (아) 전에는 공개 저장소의 `main` 이 Node 판 설치 파일이므로 `main` 이 아니라 가지 `rust` 에 올린다.

```sh
SRC=~/projects/pes/pes-bridge            # 소스 저장소(꼬리표 v0.1.0 이 있는 곳)
cd ~/projects/pes/pes-bridge-releases    # 공개 저장소, 고친 것 없이
git switch rust 2>/dev/null || git switch -c rust main
git rm -rq --ignore-unmatch worker setup pes-scripts     # Node 판 파일 · 앞 판 파일을 비우고 다시 넣는다
git -C "$SRC" archive v0.1.0 -- install.sh install.ps1 uninstall.sh uninstall.ps1 LICENSE setup pes-scripts/bootstrap.ps1 | tar -x
git add -A && git commit -m "pes-bridge 0.1.0 설치 파일"
git tag -a v0.1.0 -m "pes-bridge 0.1.0"
git push origin rust v0.1.0              # [승인]
git switch main
```

- README 는 복사하지 않는다(소스 저장소의 README 에는 개발 내용이 있다). 공개 저장소의 사용자용 README 를 Rust 판 명령에 맞게 `rust` 가지에서 손으로 고친다.
- 소스 코드 · 문서 · CI 는 공개 저장소에 넣지 않는다.

그 다음 릴리스를 만든다.

```sh
cd ~/pes-release/0.1.0
gh release create v0.1.0 -R clazic/pes-bridge-releases --draft --verify-tag --title "pes-bridge 0.1.0" --notes-file notes.md \
  upload/pes-bridge-0.1.0-* upload/pes-bridge-update-0.1.0-* manifest.json manifest.json.minisig
# 초안 화면에서 파일 8개 · 크기를 본 뒤
gh release edit v0.1.0 -R clazic/pes-bridge-releases --draft=false --latest
```

- `notes.md` 는 릴리스 담당(사람, 또는 주 대화가 초안을 써 사람이 확인)이 `~/pes-release/<판>/notes.md` 에 손으로 쓴다: 바뀐 점 몇 줄 + 설치 명령 두 줄(맥 · Windows) + 서명 확인용 공개 키 두 줄. 저장소에는 커밋하지 않는다.
- pre-release 로 올리지 않는다 — 설치기(`install.sh` · `install.ps1`)와 업데이터가 `releases/latest/download/manifest.json` 을 본다.
- 확인: `curl -fsSIL https://github.com/clazic/pes-bridge-releases/releases/latest/download/manifest.json` 이 200, `curl -fsSL …/manifest.json.minisig | sed -n 3p` 이 `trusted comment: pes-bridge 0.1.0 stable`.

## (바) 시험 PC 설치 — [승인]

main 병합 전이라 설치 스크립트 · `setup/` 은 공개 저장소의 꼬리표에서 받는다((마)에서 올린 것).

- macOS: `curl -fsSL https://raw.githubusercontent.com/clazic/pes-bridge-releases/v0.1.0/install.sh | PES_BRIDGE_REF=v0.1.0 zsh`
- Windows: `$env:PES_BRIDGE_REF='v0.1.0'; irm https://raw.githubusercontent.com/clazic/pes-bridge-releases/v0.1.0/install.ps1 | iex`
- 볼 것: 판 `rust-0.1.0`, 예전 계정이 `pes-bridge --list` 에 모두, PES 「내 컴퓨터」 붙어 있음, 조사 · 채팅 · 다듬기, 옛 Node 판이 꺼짐, 30분 뒤 업데이터 로그 「새 판 없음」, Gatekeeper · Defender · SmartScreen 경고.
- Windows 에서 더 볼 것: `claude.cmd` 로 부를 때 빈 인자 `--setting-sources ""` 가 빈 값 그대로 넘어가는지(`.cmd` 를 거치며 빈 인자가 사라지면 Claude 가 다음 인자를 값으로 읽는다).
- 맥 · Windows 공통: (라) 리허설에서 본 서명 꼴(미리 해시)이 실제 릴리스에서도 업데이터 로그에 「서명 확인」 통과로 남는지.

## (사) Node 마지막 판 안내 — [승인 · main 쓰기]

- main 의 Node 판에 「설치 명령을 다시 실행해 Rust 판으로 옮기세요」 안내를 하루 한 번 띄우는 마지막 판을 넣고 꼬리표 `node-final`. 자동 설치는 하지 않는다(ADR 0010).
- 깔린 Node 브리지는 **공개 저장소의 `main`** 을 따라가므로, 이 마지막 판의 `worker/` · 설치 파일을 공개 저장소 `main` 에도 올려야 닿는다.
- 올리기 전에 마지막 판의 `worker/worker.mjs` 안 `REPO` 기본값과 안내에 띄우는 설치 명령, `install.*` 의 기본 저장소가 모두 `clazic/pes-bridge-releases` 인지 본다. 옛 주소가 남으면 그 판을 받은 브리지는 더는 업데이트를 받지 못하고, 안내한 명령도 실패한다.
- 관리자 「PES 브리지 컴퓨터」의 브리지 판이 마지막 Node 판 또는 `rust-…` 만 남으면 다음 단계.

## (아) main 병합 — [승인 · main 쓰기]

- bridge-int 를 main 에 합친다. 직후 CI `test install`(돌지 않으면 로컬 시험).
- 공개 저장소의 가지 `rust` 를 `main` 에 반영해 push 한다. **사용자에게는 이 순간이 전환이다.** 직후 깨끗한 임시 HOME 에서 README 설치 명령이 `--version` 까지 가는지 본다. 아직 옮기지 않은 Node 브리지는 새 `main` 을 「받기 거절」하고 깔린 판으로 계속한다(ADR 0010).
- 같은 날 사용자 안내(계정 더하기는 이제 `~/.pes/bridge/bin/pes-bridge --add`).
- 마지막으로 PES 서버의 최소 브리지 판(`MIN_BRIDGE_VERSION`)을 정하는 일은 따로 [승인 · 배포] — Node 판이 0 대가 된 뒤.

## 다음 판(0.1.1 …)

(다)~(마)만 되풀이한다: Cargo 판 올림 커밋 → 꼬리표 → 산출물 → `make-manifest.sh <새 판>` → `sign-manifest.sh` → 공개 저장소에 설치 파일 · 꼬리표 → 초안 → 공개. (아) 뒤에는 설치 파일을 가지 `rust` 대신 공개 저장소 `main` 에 올린다. 업데이터는 깔린 판보다 높은 판만 깔므로 공개한 판을 같은 판으로 다시 내지 않는다(고칠 것이 있으면 판을 올린다).
