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
