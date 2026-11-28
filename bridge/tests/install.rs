//! 설치 스크립트 시험 — macOS install.sh 는 시험 모드(PES_BRIDGE_TEST)로 실제로 돌리고(가짜 HOME),
//! Windows install.ps1 은 이 Mac 에 PowerShell 이 없어 글로만 확인한다.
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
