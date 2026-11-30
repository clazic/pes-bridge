//! 설치 스크립트 시험 — macOS install.sh 는 시험 모드(PES_BRIDGE_TEST)로 실제로 돌리고(가짜 HOME),
//! Windows install.ps1 은 글로 확인하고, Windows 에서는 3단계(AI)를 떼어 가짜 설치기로 실제로 돌린다.
use std::path::{Path, PathBuf};

type R<T> = Result<T, Box<dyn std::error::Error>>;

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..")
}

/// install.ps1: 작업 스케줄러에 등록하기 전에 옛 시작프로그램 「PES Bridge.lnk」를 지운다(두 개가 함께 뜨지 않게)
#[test]
fn ps1_removes_old_startup_link_before_task() -> R<()> {
    let s = std::fs::read_to_string(repo().join("install.ps1"))?;
    let reg = s
        .find("Register-ScheduledTask -TaskName \"PES Bridge\"")
        .ok_or("작업 등록 줄이 없어요")?;
    let rm = s
        .lines()
        .scan(0usize, |at, l| {
            let start = *at;
            *at += l.len() + 1;
            Some((start, l))
        })
        .find(|(_, l)| l.contains("Remove-Item") && l.contains("\"PES Bridge.lnk\""))
        .map(|(at, _)| at)
        .ok_or("「PES Bridge.lnk」를 지우는 줄이 없어요")?;
    assert!(rm < reg, "작업 등록 전에 옛 바로 가기를 지워요");
    Ok(())
}

/// install.ps1: 옛 설치 폴더의 저장소 복사본 지울 목록에 bridge/ 도 있다
#[test]
fn ps1_old_copy_list_has_bridge() -> R<()> {
    let s = std::fs::read_to_string(repo().join("install.ps1"))?;
    let l = s
        .lines()
        .find(|l| l.contains("foreach ($f in @(\"worker\""))
        .ok_or("옛 파일 목록 줄이 없어요")?;
    assert!(l.contains("\"bridge\""), "{l}");
    Ok(())
}

/// (FIX-bridge-ci-1) install.ps1: 없는 명령의 결과에서 .Source 를 바로 읽지 않는다 — 엄격 모드(Set-StrictMode)가 켜져 있으면
/// $null.Source 가 PropertyNotFoundStrict 로 설치를 멈춘다(CI 첫 실행, 공식 Claude 설치기가 엄격 모드를 켠 채 남김)
#[test]
fn ps1_does_not_read_source_of_missing_command() -> R<()> {
    let s = std::fs::read_to_string(repo().join("install.ps1"))?;
    let bad: Vec<&str> = s
        .lines()
        .filter(|l| l.contains("Select-Object -First 1).Source"))
        .collect();
    assert!(bad.is_empty(), "Find-Exe 로: {bad:?}");
    Ok(())
}

/// (FIX-bridge-ci-1) install.ps1: 바깥 설치기(공식 Claude 설치기)는 자식 PowerShell 로 돌린다 —
/// 같은 범위에서 irm | iex 로 돌리면 그 설치기의 Set-StrictMode · $ErrorActionPreference = "Stop" · exit 가 이 설치에 남는다
#[test]
fn ps1_runs_outside_installer_in_child_powershell() -> R<()> {
    let s = std::fs::read_to_string(repo().join("install.ps1"))?;
    let inline: Vec<&str> = s
        .lines()
        .filter(|l| !l.trim_start().starts_with('#'))
        .filter(|l| l.contains("claude.ai/install.ps1"))
        .filter(|l| !l.contains("-Command"))
        .filter(|l| l.contains("Invoke-Expression") || l.contains("| iex"))
        .collect();
    assert!(inline.is_empty(), "자식 PowerShell 로: {inline:?}");
    assert!(
        !s.lines().any(|l| l.contains("Set-StrictMode -Off")),
        "엄격 모드를 덮어 끄지 않고 (가)(나)로 푼다"
    );
    Ok(())
}

/// (FIX-bridge-ci-1) Windows: install.ps1 3단계(AI)를 떼어 CI 와 같은 꼴로 돌린다 — Claude 없음 → 가짜 공식 설치기
/// (Set-StrictMode -Version Latest · $ErrorActionPreference = "Stop" 를 걸고 claude 를 놓음) → codex · opencode 없음.
/// 진짜 설치기 · 진짜 npm 은 부르지 않는다(Invoke-RestMethod 는 가짜 설치기를 돌려주는 함수로 가리고, PATH 는 시험 폴더 · 시스템만)
#[cfg(windows)]
#[test]
fn ps1_step3_survives_strict_outside_installer() -> R<()> {
    let s = std::fs::read_to_string(repo().join("install.ps1"))?;
    let a = s.find("# >>> step3").ok_or("step3 시작 표시가 없어요")?;
    let b = s.find("# <<< step3").ok_or("step3 끝 표시가 없어요")?;
    let block = s.get(a..b).ok_or("step3 자르기")?;
    let find_exe = s
        .lines()
        .find(|l| l.starts_with("function Find-Exe"))
        .unwrap_or_default();
    let d = tempfile::tempdir()?;
    let bin = d.path().join("bin");
    std::fs::create_dir_all(&bin)?;
    // 가짜 npm: 아무것도 깔지 않는다(진짜 npm install -g 를 막음)
    std::fs::write(bin.join("npm.cmd"), "@exit /b 0\r\n")?;
    let fake = d.path().join("fake-claude-install.ps1");
    std::fs::write(
        &fake,
        format!(
            "Set-StrictMode -Version Latest\r\n$ErrorActionPreference = \"Stop\"\r\nSet-Content -Path '{}' -Value '@echo 9.9.9 (Claude Code)'\r\n",
            bin.join("claude.cmd").display()
        ),
    )?;
    let harness = format!(
        "$ErrorActionPreference = \"Continue\"\r\n\
         $Test = $true; $Interactive = $false; $PsExe = (Get-Process -Id $PID).Path\r\n\
         function Step($n, $t) {{ Write-Host \"[$n] $t\" }}\r\n\
         function Ok($t) {{ Write-Host \"  OK  $t\" }}\r\n\
         function Warn($t) {{ Write-Host \"  !!  $t\" }}\r\n\
         function Fail($t) {{ Write-Host \"  XX  $t\" }}\r\n\
         function Stop-Install {{ exit 1 }}\r\n\
         function Start-OldBridge {{ }}\r\n\
         function Refresh-Path {{ }}\r\n\
         function Invoke-RestMethod {{ Get-Content -Raw $env:PES_BRIDGE_CLAUDE_INSTALLER }}\r\n\
         {find_exe}\r\n\
         & {{\r\n{block}\r\nWrite-Host \"STEP3-DONE\"\r\n}}\r\n"
    );
    let h = d.path().join("harness.ps1");
    // UTF-8 BOM — Windows PowerShell 5.1 이 한글을 바르게 읽게
    let mut bytes = vec![0xEF, 0xBB, 0xBF];
    bytes.extend_from_slice(harness.as_bytes());
    std::fs::write(&h, bytes)?;
    let sys = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".to_string());
    let path = format!(
        "{};{sys}\\System32;{sys};{sys}\\System32\\WindowsPowerShell\\v1.0",
        bin.display()
    );
    let out = std::process::Command::new("powershell")
        .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"])
        .arg(&h)
        .env("Path", &path)
        .env("PES_BRIDGE_TEST", "1")
        .env("PES_BRIDGE_CLAUDE_INSTALLER", &fake)
        .output()?;
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(!text.contains("PropertyNotFound"), "{text}");
    assert!(
        text.contains("STEP3-DONE"),
        "3단계를 지나지 못했어요: {text}"
    );
    assert!(
        text.contains("9.9.9"),
        "가짜 설치기가 놓은 claude 를 찾아요: {text}"
    );
    assert!(out.status.success(), "{text}");
    Ok(())
}

/// install.sh(시험 모드): 옛 설치 폴더의 저장소 복사본(bridge/ · worker/)을 지우고, 새 실행 파일 · setup 은 남긴다
#[cfg(target_os = "macos")]
#[test]
fn sh_removes_old_bridge_folder() -> R<()> {
    let home = tempfile::tempdir()?;
    let dest = home.path().join(".pes/bridge");
    for d in ["bridge/src", "worker"] {
        std::fs::create_dir_all(dest.join(d))?;
    }
    std::fs::write(dest.join("bridge/src/main.rs"), "// 옛 복사본")?;
    let out = std::process::Command::new("zsh")
        .arg(repo().join("install.sh"))
        .env("HOME", home.path())
        .env("PES_BRIDGE_SRC", repo())
        .env("PES_BRIDGE_BIN", env!("CARGO_BIN_EXE_pes-bridge"))
        .env("PES_BRIDGE_TEST", "1")
        .env("PES_BRIDGE_SKIP_RUNTIME", "1")
        .env_remove("PES_BRIDGE_CONF")
        .output()?;
    let text =
        String::from_utf8_lossy(&out.stdout).into_owned() + &String::from_utf8_lossy(&out.stderr);
    assert!(
        out.status.success() && text.contains("완료(시험)"),
        "{text}"
    );
    assert!(!dest.join("worker").exists(), "{text}");
    assert!(
        !dest.join("bridge").exists(),
        "옛 bridge/ 도 지워요: {text}"
    );
    assert!(dest.join("bin/pes-bridge").is_file() && dest.join("setup/tools.sh").is_file());
    Ok(())
}

/// install.sh(시험 모드): 받은 브리지가 뜨지 않으면(--version 실패) 설치하지 않는다 — 있던 실행 파일을 그대로 두어 돌던 판이 계속 돈다
/// (install.ps1 도 같은 순서: 받기 · 확인 → 끄기 → 바꾸기, FIX-docs-33-22s ③)
#[cfg(target_os = "macos")]
#[test]
fn sh_broken_download_keeps_old_binary() -> R<()> {
    use std::os::unix::fs::PermissionsExt;
    let home = tempfile::tempdir()?;
    let bin = home.path().join(".pes/bridge/bin");
    std::fs::create_dir_all(&bin)?;
    let old = "#!/bin/sh\necho old-0.1\n";
    std::fs::write(bin.join("pes-bridge"), old)?;
    std::fs::set_permissions(
        bin.join("pes-bridge"),
        std::fs::Permissions::from_mode(0o755),
    )?;
    let broken = home.path().join("broken-bridge");
    std::fs::write(&broken, "#!/bin/sh\nexit 3\n")?;
    std::fs::set_permissions(&broken, std::fs::Permissions::from_mode(0o755))?;
    let out = std::process::Command::new("zsh")
        .arg(repo().join("install.sh"))
        .env("HOME", home.path())
        .env("PES_BRIDGE_SRC", repo())
        .env("PES_BRIDGE_BIN", &broken)
        .env("PES_BRIDGE_TEST", "1")
        .env("PES_BRIDGE_SKIP_RUNTIME", "1")
        .env_remove("PES_BRIDGE_CONF")
        .output()?;
    let text =
        String::from_utf8_lossy(&out.stdout).into_owned() + &String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success(), "{text}");
    assert!(text.contains("뜨지 않아요"), "{text}");
    assert_eq!(
        std::fs::read_to_string(bin.join("pes-bridge"))?,
        old,
        "있던 실행 파일을 바꾸지 않아요: {text}"
    );
    Ok(())
}

/// (브리지 재검수 3 · 5) install.sh(시험 모드): PES_BRIDGE_BIN 을 복사하지 못하면 까닭을 알리고 임시 폴더를 지운다(예전: set -e 로 말없이 끝나 임시 폴더가 남음)
#[cfg(target_os = "macos")]
#[test]
fn sh_copy_failure_explains_and_cleans_temp() -> R<()> {
    let home = tempfile::tempdir()?;
    let tmp = home.path().join("tmp");
    std::fs::create_dir_all(&tmp)?;
    let out = std::process::Command::new("zsh")
        .arg(repo().join("install.sh"))
        .env("HOME", home.path())
        .env("TMPDIR", &tmp)
        .env("PES_BRIDGE_SRC", repo())
        .env("PES_BRIDGE_BIN", home.path().join("no-such-bridge"))
        .env("PES_BRIDGE_TEST", "1")
        .env("PES_BRIDGE_SKIP_RUNTIME", "1")
        .env_remove("PES_BRIDGE_CONF")
        .output()?;
    let text =
        String::from_utf8_lossy(&out.stdout).into_owned() + &String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success(), "{text}");
    assert!(text.contains("복사하지 못했어요"), "까닭을 알려요: {text}");
    let left: Vec<_> = std::fs::read_dir(&tmp)?
        .filter_map(|e| e.ok())
        .map(|e| e.file_name())
        .collect();
    assert!(left.is_empty(), "임시 폴더가 남았어요: {left:?} / {text}");
    Ok(())
}

/// install.ps1 본문에서 주석(# 줄 · 줄 끝 # · <# … #> 묶음)을 뺀 글 — 주석 속 낱말(예: 「--version 확인」)에 속지 않게
fn ps1_code(s: &str) -> String {
    let mut out = String::new();
    let mut in_block = false;
    for l in s.lines() {
        let mut rest = l;
        let mut code = String::new();
        loop {
            if in_block {
                match rest.find("#>") {
                    Some(i) => {
                        in_block = false;
                        rest = &rest[i + 2..];
                    }
                    None => break,
                }
            } else if let Some(i) = rest.find("<#") {
                code.push_str(&rest[..i]);
                in_block = true;
                rest = &rest[i + 2..];
            } else {
                code.push_str(rest);
                break;
            }
        }
        // 줄 끝 주석: 따옴표 밖의 # 부터(PowerShell 은 낱말 앞 # 만 주석이다 — 빈칸 · 줄 처음 뒤의 #)
        let mut q: Option<char> = None;
        let mut prev = ' ';
        let mut cut = code.len();
        for (i, c) in code.char_indices() {
            match q {
                Some(x) if c == x => q = None,
                Some(_) => {}
                None if c == '"' || c == '\'' => q = Some(c),
                None if c == '#' && prev.is_whitespace() => {
                    cut = i;
                    break;
                }
                None => {}
            }
            prev = c;
        }
        out.push_str(&code[..cut]);
        out.push('\n');
    }
    out
}

#[test]
fn ps1_code_drops_comments() {
    let s = "# --version 확인\n$a = 1 # --version\n<# 묶음\n --version #>\n& $f --version\n";
    let c = ps1_code(s);
    assert_eq!(c.matches("--version").count(), 1, "{c}");
    assert!(c.contains("& $f --version"), "{c}");
}

/// install.ps1(글로 확인): 옛 판 끄기(Stop-Bridge)는 받기 · SHA-256 확인 · --version 확인 뒤, 바꾸기(Put-Bin) 앞이고,
/// 바꾸기가 실패하면 옛 판을 다시 켠다(Start-OldBridge)
#[test]
fn ps1_stops_old_bridge_only_after_download_and_check() -> R<()> {
    // 주석 속 「--version」 등에 속지 않게 코드만 본다(재검수 3 · 5)
    let s = ps1_code(&std::fs::read_to_string(repo().join("install.ps1"))?);
    let body = s
        .find("&{")
        .or_else(|| s.find("& {"))
        .ok_or("본문 시작이 없어요")?;
    let at = |pat: &str| -> R<usize> {
        s[body..]
            .find(pat)
            .map(|i| i + body)
            .ok_or_else(|| format!("본문에 「{pat}」가 없어요").into())
    };
    let dl = at("Invoke-RestMethod \"$rel/manifest.json\"")?;
    let sha = at("Get-FileHash $f -Algorithm SHA256")?;
    let ver = at("--version")?;
    let stop = at("Stop-Bridge")?;
    let put = at("Put-Bin")?;
    let restart = at("Start-OldBridge")?;
    assert!(
        dl < stop && sha < stop && ver < stop,
        "받기 · 확인 뒤에 꺼요"
    );
    assert!(stop < put, "끈 뒤에 바꿔요");
    assert!(put < restart, "바꾸기가 실패하면 옛 판을 다시 켜요");
    assert!(
        s.contains("function Start-OldBridge"),
        "옛 판 다시 켜기 함수"
    );
    Ok(())
}

/// (p7) 시험 모드는 PES_BRIDGE_TEST 가 꼭 「1」일 때만 켠다 — 끄려고 「0」을 넣었는데 시험 모드가 되면
/// 로그인 · 키 · 자동 실행 등록을 건너뛴 채 「완료」로 끝난다(PowerShell [bool]"0" 은 $true, sh 의 -n "0" 은 참)
const TEST_MODE_CASES: [(Option<&str>, bool); 6] = [
    (Some("1"), true),
    (Some(""), false),
    (Some("0"), false),
    (Some("true"), false),
    (Some("yes"), false),
    (None, false),
];

/// 스크립트에서 시험 모드를 정하는 한 줄(`start` 로 시작) — 꼭 한 줄이어야 한다
fn test_mode_line<'a>(s: &'a str, start: &str) -> R<&'a str> {
    let lines: Vec<&str> = s.lines().filter(|l| l.starts_with(start)).collect();
    match lines.as_slice() {
        [l] => Ok(l),
        _ => Err(format!("「{start}」 줄이 하나가 아니에요: {lines:?}").into()),
    }
}

/// sh · zsh 에서 시험 모드 줄만 돌려(set -e 그대로) TEST 가 켜졌는지 본다 — 설치 · launchctl 은 부르지 않는다
#[cfg(unix)]
fn sh_test_mode(shell: &str, line: &str, value: Option<&str>) -> R<bool> {
    let mut c = std::process::Command::new(shell);
    c.arg("-c")
        .arg(format!("set -e\n{line}\nprintf 'mode=[%s]\\n' \"$TEST\"\n"))
        .env_remove("PES_BRIDGE_TEST");
    if let Some(v) = value {
        c.env("PES_BRIDGE_TEST", v);
    }
    let out = c.output()?;
    let text =
        String::from_utf8_lossy(&out.stdout).into_owned() + &String::from_utf8_lossy(&out.stderr);
    if !out.status.success() {
        return Err(format!("{shell} 가 실패했어요({value:?}): {text}").into());
    }
    match text.trim() {
        "mode=[1]" => Ok(true),
        "mode=[]" => Ok(false),
        other => Err(format!("알 수 없는 출력({value:?}): {other}").into()),
    }
}

/// install.sh(zsh): PES_BRIDGE_TEST 가 「1」일 때만 시험 모드 — 「0」 · 「true」 · 「yes」 · 빈 값 · 없음은 실제 설치
#[cfg(target_os = "macos")]
#[test]
fn sh_install_test_mode_only_when_exactly_one() -> R<()> {
    let s = std::fs::read_to_string(repo().join("install.sh"))?;
    let line = test_mode_line(&s, "TEST=")?;
    for (v, want) in TEST_MODE_CASES {
        assert_eq!(
            sh_test_mode("zsh", line, v)?,
            want,
            "PES_BRIDGE_TEST={v:?}: {line}"
        );
    }
    Ok(())
}

/// uninstall.sh(sh): PES_BRIDGE_TEST 가 「1」일 때만 launchctl 을 건너뛴다
#[cfg(unix)]
#[test]
fn sh_uninstall_test_mode_only_when_exactly_one() -> R<()> {
    let s = std::fs::read_to_string(repo().join("uninstall.sh"))?;
    let line = test_mode_line(&s, "TEST=")?;
    for (v, want) in TEST_MODE_CASES {
        assert_eq!(
            sh_test_mode("sh", line, v)?,
            want,
            "PES_BRIDGE_TEST={v:?}: {line}"
        );
    }
    Ok(())
}

/// sh 스크립트(글로 확인): $PES_BRIDGE_TEST 값은 시험 모드 줄에서만 읽는다(안내 글 속 이름은 괜찮다) — 다른 곳에서 -n 으로 다시 보지 않는다
#[test]
fn sh_reads_test_env_only_in_mode_line() -> R<()> {
    for f in [
        "install.sh",
        "uninstall.sh",
        "setup/tools.sh",
        "setup/bootstrap.sh",
    ] {
        let s = std::fs::read_to_string(repo().join(f))?;
        let bad: Vec<&str> = s
            .lines()
            .filter(|l| !l.trim_start().starts_with('#'))
            .filter(|l| l.contains("${PES_BRIDGE_TEST") || l.contains("$PES_BRIDGE_TEST"))
            .filter(|l| {
                !(l.starts_with("TEST=; [[ ${PES_BRIDGE_TEST:-} == 1 ]] && TEST=1")
                    || l.starts_with("TEST=; [ \"${PES_BRIDGE_TEST:-}\" = 1 ] && TEST=1"))
            })
            .collect();
        assert!(bad.is_empty(), "{f}: 꼭 1 일 때만 — {bad:?}");
    }
    Ok(())
}

/// ps1 스크립트(글로 확인 — macOS 에서는 PowerShell 을 돌릴 수 없다): $env:PES_BRIDGE_TEST 는 -eq "1" 로만 읽는다.
/// [bool]$env:PES_BRIDGE_TEST · if ($env:PES_BRIDGE_TEST) 처럼 값이 있기만 하면 켜는 꼴(「0」도 켜짐)을 막는다
#[test]
fn ps1_test_mode_only_when_exactly_one() -> R<()> {
    for f in ["install.ps1", "uninstall.ps1", "setup/tools.ps1"] {
        let s = ps1_code(&std::fs::read_to_string(repo().join(f))?);
        let n = s.matches("$env:PES_BRIDGE_TEST").count();
        let ok = s.matches("($env:PES_BRIDGE_TEST -eq \"1\")").count();
        assert_eq!(n, ok, "{f}: $env:PES_BRIDGE_TEST 는 -eq \"1\" 로만 읽어요");
        assert!(!s.contains("[bool]$env:PES_BRIDGE_TEST"), "{f}");
    }
    let s = ps1_code(&std::fs::read_to_string(repo().join("install.ps1"))?);
    let line = test_mode_line(&s, "$Test = ")?;
    assert_eq!(
        line.trim_end(),
        "$Test = ($env:PES_BRIDGE_TEST -eq \"1\")",
        "{line}"
    );
    Ok(())
}

/// Windows: install.ps1 의 시험 모드 줄만 PowerShell 로 돌려 본다 — 「1」일 때만 켜진다
#[cfg(windows)]
#[test]
fn ps1_test_mode_line_runs() -> R<()> {
    let s = std::fs::read_to_string(repo().join("install.ps1"))?;
    let line = test_mode_line(&s, "$Test = ")?;
    for (v, want) in TEST_MODE_CASES {
        let mut c = std::process::Command::new("powershell");
        c.args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-Command"])
            .arg(format!(
                "{line}\nif ($Test) {{ 'mode=on' }} else {{ 'mode=off' }}"
            ))
            .env_remove("PES_BRIDGE_TEST");
        if let Some(v) = v {
            c.env("PES_BRIDGE_TEST", v);
        }
        let out = c.output()?;
        let text = String::from_utf8_lossy(&out.stdout).into_owned()
            + &String::from_utf8_lossy(&out.stderr);
        let got = text.trim() == "mode=on";
        assert!(got || text.trim() == "mode=off", "{v:?}: {text}");
        assert_eq!(got, want, "PES_BRIDGE_TEST={v:?}: {text}");
    }
    Ok(())
}
