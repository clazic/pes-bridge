# PES 브리지 (pes-bridge)

[PES(정책 연구보고서 작성 서비스)](https://pes.seliq.kr)와 **내 컴퓨터의 AI(Claude Code · Codex · OpenCode)**를 잇는 프로그램입니다. 실행 파일 하나(Rust, `pes-bridge`)로 돕니다.

PES 프로젝트의 작업 AI를 「외부 AI」로 고르면, 글쓰기·조사·채팅 답을 PES 서버가 아니라 **내 컴퓨터의 AI**가 합니다. 브리지는 컴퓨터에 조용히 떠 있다가 PES 에서 일이 생기면 알림을 받아 처리합니다. Claude 앱이나 터미널 창을 열어 둘 필요가 없습니다.

- 조사는 AI 의 셸이 아니라 브리지의 pes_local MCP 도구로 이 컴퓨터에서 합니다: 통계 **kosis**, 공간정보 **vworld**, 통계지리 **sgis**, 법령 **korean-law**, 문서 변환 **kordoc**, 원문 열기 **fetch_url**, 브라우저 **ego lite**. 받은 원본은 모두 PES 근거 기록으로 올라가고, 올리지 못한 조회는 실패로 돌려줍니다.
- 조사 도구 키는 PES 「도구」에 등록한 것을 씁니다 — 브리지가 받아 메모리에만 두고, 로컬 중계가 조사 도구 요청에 끼워 넣습니다([RELAY.md](RELAY.md)).
- 입법예고(공포 전 개정안 · 국회 발의 법률안)는 PES 서버 도구 `law_notice_search` · `law_notice_text` 로 찾고 읽습니다.
- 일하는 동안 PES 화면에 실제 상태가 보입니다. AI 출력이 3분 넘게 끊기면 신호를 멈추고, 10분 동안 응답이 없거나 한 번 실행이 상한(라운드 2시간 · 채팅 1시간 · 다듬기 20분)을 넘으면 그 실행을 끝내고 오류로 알립니다.

## 원클릭 설치

### macOS

```sh
curl -fsSL https://raw.githubusercontent.com/clazic/pes-bridge-releases/main/install.sh | zsh
```

### Windows (PowerShell)

```powershell
irm https://raw.githubusercontent.com/clazic/pes-bridge-releases/main/install.ps1 | iex
```

관리자 권한은 필요 없습니다. 다시 실행해도 됩니다 — 없는 것만 설치하고 브리지 실행 파일은 최신판으로 바꿉니다. 예전 Node 판(`worker.mjs`)이 깔려 있으면 지우고, 연결(PES 「허용」 토큰)은 그대로 옮겨 씁니다.

## 설치가 하는 일

| 단계 | macOS | Windows |
| --- | --- | --- |
| 1. 받기 | 실행 파일 `~/.pes/bridge/bin/pes-bridge`(+ 업데이터 `pes-bridge-update`), 스크립트 `~/.pes/bridge/setup/`. GitHub Releases 의 `manifest.json` 에 적힌 SHA-256 · 크기를 확인한다 | `%USERPROFILE%\.pes\bridge\bin\pes-bridge.exe` · `setup\` |
| 2. 실행 환경 | Node.js 26+ · Python · Claude Code · Codex · OpenCode 가 없으면 `~/.pes/runtime` 에 받음(`setup/bootstrap.sh`) | Git · Node.js 26+ 를 winget 으로(`setup\bootstrap.ps1`) |
| 3. Claude Code | 로그인 안 돼 있으면 로그인 창 | 없으면 공식 설치기, 로그인 창 |
| 4. 조사 도구 | kosis · vworld · sgis · korean-law · kordoc (`setup/tools.sh`) | 같은 도구 (`setup\tools.ps1`) |
| 5. 브라우저 ego lite | 없으면 설치하고 앱을 엶 | 내려받기 페이지를 엶 |
| 6. API 키 | KOSIS → VWorld → SGIS → 법령 LAW_OC 를 하나씩 물음(PES 「도구」에 넣은 키가 먼저 쓰인다) | 같음 |
| 7. 자동 실행 | launchd `kr.seliq.pes-bridge`(늘 켜 둠) · `kr.seliq.pes-bridge-update`(30분마다, 업데이터가 있을 때) | 작업 스케줄러 「PES Bridge」(창 없이 `run.vbs`, 꺼지면 5초 뒤 다시) · 「PES Bridge Update」(30분마다) |

Codex · OpenCode · korean-law · kordoc 은 Node 로 돌아서, 그 AI를 쓰는 PC 에는 Node 가 계속 필요합니다.

## 처음 한 번 직접 할 일

1. **AI 로그인** — Claude Code 는 설치 중 로그인 창이 열립니다. Codex · OpenCode 는 터미널에서 `codex login` · `opencode auth login`.
2. **PES 「허용」** — 브리지가 처음 켜지면 브라우저에 PES 「허용」 화면이 열립니다. 허용을 누르면 끝입니다(토큰은 `~/.config/pes-bridge/accounts/a1/token.json`, 0600, 스스로 갱신).
3. **ego lite** — 로그인하지 않은 새 프로필을 **「PES」** 이름으로 만들어 두면 그 프로필로만 원문을 엽니다(없으면 ego_browser 도구를 끕니다).

## 한 컴퓨터에 PES 계정 여러 개

브리지 하나가 붙은 PES 계정 모두의 일을 함께 받습니다. 계정마다 `~/.config/pes-bridge/accounts/<번호>/` 에 토큰 · 기기 키(`device.json`)를 따로 두고, 알림 연결과 라운드 · 채팅 · 다듬기 갈래를 따로 돌립니다. 각 계정은 **자기 프로젝트만** 받습니다.

```bash
~/.pes/bridge/bin/pes-bridge --add              # 계정 더하기 — 브라우저에서 붙일 계정으로 PES 에 로그인한 뒤 「허용」
~/.pes/bridge/bin/pes-bridge --add --no-open    # 브라우저를 열지 않고 「허용」 주소만 보인다(다른 계정이 로그인된 브라우저 · 프로필에서 열 때)
~/.pes/bridge/bin/pes-bridge --list             # 붙은 계정 보기
~/.pes/bridge/bin/pes-bridge --remove a2        # 계정 떼기(번호 또는 이메일)
```

- 켜져 있는 브리지가 30초 안에 새 계정을 붙이고, 뗀 계정은 연결을 끊습니다.
- **PES 는 한 사람당 외부 AI 연결 하나**입니다(새 「허용」이 예전 토큰을 끊습니다). 같은 사람을 다시 붙이면 예전 폴더를 지우고 새 연결로 바꿉니다. 같은 사람의 끊긴 폴더가 남아 있으면 켜진 브리지가 지웁니다.
- 예전 한 계정 설치의 `~/.config/pes-bridge/token.json` · `key` 는 첫 계정(`a1`)으로 옮깁니다. Node 판과 같은 파일을 쓰므로 다시 「허용」하지 않아도 됩니다.
- PES 가 연결을 받지 않으면(401) 토큰을 갱신해 보고, 안 되면 다시 붙이라고 한 번 알리고 10분마다만 확인합니다.

## 쓸 AI 고르기 — Claude Code · Codex · OpenCode

프로젝트마다 PES 에서 고른 AI로 일합니다(따로 고르지 않은 프로젝트는 계정 기본 AI). 막는 인자가 듣지 않는 옛 판 AI 에는 일을 맡기지 않고 까닭을 PES 에 알립니다(`pes-bridge --check` 로 확인).

| 갈래 | 주는 도구 |
| --- | --- |
| 라운드(조사 · 집필 · 점검) | PES MCP 전체 · pes_local(조사 도구 · 원문 열기 · kordoc · ego_browser · read_more) · 웹 검색(단서용) · 셸은 네트워크 없이 jq · grep · cat 만 |
| 채팅 답 | PES MCP 일부(pending_work · answer_chat · get_chat_file · get_project · list_items · get_item · update_item · get_skill · my_docs_search · law_notice_*). 조사 도구 · 웹 · 셸 없음 |
| 「한글로 열기」 다듬기 | pending_work · get_polish · submit_polish 만 |

채팅 답 · 다듬기는 고르지 않았으면 Claude Code 는 `sonnet`, Codex 는 `~/.codex/config.toml` 의 `model` 로 돕니다.

## 관리 명령

| 하는 일 | macOS | Windows (PowerShell) |
| --- | --- | --- |
| 로그 보기 | `tail -f ~/Library/Logs/pes-bridge.log` | `Get-Content "$env:LOCALAPPDATA\pes-bridge\bridge.log" -Wait -Tail 20` |
| 다시 켜기 | `launchctl kickstart -k gui/$(id -u)/kr.seliq.pes-bridge` | `Stop-ScheduledTask "PES Bridge"; Start-ScheduledTask "PES Bridge"` |
| 끄기 | `launchctl bootout gui/$(id -u)/kr.seliq.pes-bridge` | `Stop-ScheduledTask "PES Bridge"` |
| 준비 상태 점검 | `~/.pes/bridge/bin/pes-bridge --check` | `& "$env:USERPROFILE\.pes\bridge\bin\pes-bridge.exe" --check` |
| 밀린 일 한 번 처리 | `pes-bridge [--account a1] --once` | 같음 |
| API 키 다시 넣기 | `sh ~/.pes/bridge/setup/tools.sh keys` | `powershell -ExecutionPolicy Bypass -File "$env:USERPROFILE\.pes\bridge\setup\tools.ps1" keys` |
| 지우기 | `curl -fsSL https://raw.githubusercontent.com/clazic/pes-bridge-releases/main/uninstall.sh \| sh` | `irm https://raw.githubusercontent.com/clazic/pes-bridge-releases/main/uninstall.ps1 \| iex` |

지우기는 자동 실행 등록 · `~/.pes/bridge` · `~/.pes/work` 를 지웁니다. 조사 도구 · API 키 · Node.js · AI 는 그대로, 연결 토큰까지 지우려면 `PES_BRIDGE_PURGE=1`.

업데이트: 업데이터 `pes-bridge-update`(티켓 24)가 서명을 확인한 새 판만, 브리지가 쉴 때 바꿉니다. 업데이터가 없는 설치는 설치 명령을 다시 실행하면 최신판이 됩니다.

멈춤 감지 시간(분): `PES_BRIDGE_IDLE_MIN`(기본 10) · `PES_BRIDGE_ROUND_MAX_MIN`(120) · `PES_BRIDGE_CHAT_MAX_MIN`(60) · `PES_BRIDGE_POLISH_MAX_MIN`(20).

## 이 컴퓨터 알리기 · 허용

브리지는 계정마다 PES 알림에 붙기 전에 이 컴퓨터 정보를 PES 에 알립니다(`POST /mcp/computer`: 기기 ID(하드웨어 UUID 의 sha256 앞 32자) · 운영체제 · 브리지 판 · 깔린 AI · 계정 번호). 막혀 있으면 「이 컴퓨터는 지금 PES 를 쓸 수 없어요」를 남기고 10분마다 다시 확인합니다.

## 안전

- **조사 도구 키**: 라운드를 시작할 때 PES 에서 키를 받아(`POST /mcp/tool-keys`, 계정 기기 키로 서명, 일회용 ECDH 키로 AES-256-GCM 암호화) 메모리에만 둡니다. 조사 도구는 브리지가 직접 띄우고, 그 프로세스에만 중계 주소 · 이번 실행 토큰 · 키 수를 줍니다(AI 에는 가지 않습니다). 중계는 도구마다 정해진 기관 주소로만 보내고, 응답에 섞인 키는 자리표시로 바꿉니다. 실행이 끝나면 토큰이 죽고, 키별 호출 수를 PES 「도구」 창 사용량으로 올립니다(`POST /mcp/tool-usage`). PES 에서 키를 받지 못하면(예전 서버) 이 컴퓨터 조사 도구의 키로 돌고, 출력에 섞인 키는 지웁니다.
- 키 · 토큰은 이 컴퓨터에만 둡니다: PES 연결 토큰 · 기기 키 `~/.config/pes-bridge/`(본인만 읽기). AI 는 이 폴더 · 조사 도구 키 폴더 · AI 로그인 폴더를 읽지 못하게 막습니다(아래).
- 작업 폴더는 토큰이 없는 빈 폴더(`~/.pes/work/<계정>`)입니다. 받은 원문은 실행마다 `~/.pes/docs/<계정>/<실행>` 에 두고 끝나면 지웁니다(원본은 PES 근거 기록에 있습니다).

### Rust 브리지가 막는 것과 한계(2026-11-28)

막는 것:
- **조사 CLI**: 조회 하위 명령만 쓴다. 파일을 읽거나 쓰는 옵션(`-o` · `--output` · `--input` · `--from` · `--config` · `--db` · `--shp` · `--outputPath` 등)은 거부한다. 출력에 섞인 이 컴퓨터의 키는 지운다. PES 키 중계가 없을 때(예전 서버) 키가 없으면 까닭을 알리고 실패한다.
- **원문 열기 · ego-browser**: 이 컴퓨터 · 사설망 주소를 열지 않는다. 처음 주소 · 넘긴 주소 · 이름을 풀 때마다 본다. IPv4 대응 · NAT64 · 6to4 주소도 막고, 프록시는 쓰지 않는다. ego-browser 는 로그인 없는 「PES」 프로필이 있을 때만 켠다.
- **AI 의 읽기**: 브리지 설정 · 계정, 조사 도구 키, AI · 클라우드 로그인 폴더를 읽지 못하게 한다.
  - Claude Code: 샌드박스 `denyRead` 와 Read 권한 규칙으로 막는다.
  - Codex: 권한 프로필이 홈 폴더 읽기를 막는다.
- **실행 토큰 · 폴더**: 실행 토큰은 머리글로만 보내고 명령줄에 넣지 않는다. 받은 원문 폴더는 실행마다 따로 두고, 끝나면 지운다.
- **멈춘 AI**: 프로세스 묶음째 끝낸다.

한계:
- Windows 는 OS 샌드박스가 없다. Claude Code 는 Read 권한 규칙만 쓰고, Codex 는 홈 폴더 읽기를 막지 못한다. 셸 규칙과 감지 표시로 보완한다.
- OpenCode 는 셸을 모두 끄고(허용한 `cat` 이 작업 폴더 밖을 읽어서), code mode(`execute`)도 끈다. code mode 를 끄면 MCP 도구가 목록에 바로 실린다(실제 시험 2026-11-28).
- 실제 AI 시험(2026-11-28) 결과는 think-pes 문서 21 의 7절 「실제 시험」에 있다. Codex 의 하위 에이전트 도구는 `--disable multi_agent` 를 넣어도 남는다(같은 제한을 물려받는다 — 감지로 표시한다).

## 저장소 구성

```
bridge/                         pes-bridge(Rust) — 계정 · 알림 · 라운드 · 채팅 · 다듬기 · pes_local · 키 금고 · 로컬 중계
bridge/PES-API.md               브리지가 PES 서버에 바라는 길
bridge/tests/                   가짜 PES · 가짜 AI · 가짜 조사 도구로 실제 실행 파일을 띄우는 시험
install.sh · install.ps1        원클릭 설치(macOS · Windows)
scripts/                        release-check.sh(배포 빌드 검사) · make-manifest.sh(목록 파일) · sign-manifest.sh(서명 감싸기)
docs/RELEASE.md                 릴리스 차례(키 · 꼬리표 · 목록 · 서명 · 공개)
uninstall.sh · uninstall.ps1    끄기 · 지우기
setup/bootstrap.sh              macOS 실행 환경 준비(Node · Python · AI)
setup/tools.sh · tools.ps1      조사 도구 설치 · 키 등록 · 상태
pes-scripts/                    clazic/pes 의 scripts/ 를 그대로 옮긴 것(Windows 기본 도구 설치에 bootstrap.ps1 을 쓴다)
.github/workflows/              sync-pes-scripts · test-install(빌드 · 시험 · macOS · Windows 설치 시험)
```

## 릴리스

차례 전체는 [docs/RELEASE.md](docs/RELEASE.md). 산출물을 받은 뒤:

```sh
gh run download <run> -R clazic/pes-bridge -D ~/pes-release/0.1.0        # release build 산출물 3묶음
sh scripts/make-manifest.sh 0.1.0 ~/pes-release/0.1.0 > ~/pes-release/0.1.0/manifest.json
```

- `make-manifest.sh` 는 실행 파일 6개를 `pes-bridge-<판>-<플랫폼>` · `pes-bridge-update-<판>-<플랫폼>`(Windows 는 `.exe`) 이름으로 `<폴더>/upload` 에 복사하고, 그 SHA-256 · 크기로 manifest.json 을 표준 출력에 쓴다. 판 꼴이 틀리거나 Cargo 판과 다르거나 파일이 빠지면 아무것도 쓰지 않고 이유를 알리고 멈춘다.
- 서명은 사람이 한다(키는 저장소 밖):
  `sh scripts/sign-manifest.sh ~/.minisign/pes-bridge.key ~/.minisign/pes-bridge.pub ~/pes-release/0.1.0/manifest.json`
  — 안에서 `minisign -S … -t "pes-bridge 0.1.0 stable"` 뒤 `minisign -V` 로 확인한다.

## 개발

- `cargo clippy --all-targets -- -D warnings` · `cargo test`(Node · curl 필요 — 가짜 AI · 가짜 조사 도구). 규칙은 [AGENTS.md](AGENTS.md).
- 실제 AI · 기관 API 는 시험에서 부르지 않습니다.

## 문제 해결

- **「연결이 끊겼어요 — 다시 붙이려면」** — 다른 곳에서 같은 계정으로 「허용」했거나 연결이 취소됐습니다. `pes-bridge --add` 로 다시 붙이세요.
- **「… 이상이어야 PES 밖 조사를 막는 인자가 들어요」** — AI 를 업데이트하세요(`claude update` · `codex update` 등).
- **「PES 에 KOSIS 키가 없어요」** — PES 「도구」에서 키를 넣으세요.
- **ego-browser 를 안 씀** — 「PES」 프로필이 있는지 확인하고 브리지를 다시 켜세요(켤 때 프로필을 찾습니다).

라이선스: MIT
