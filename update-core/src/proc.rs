//! 프로세스 — 시간 제한 실행 · pid 살아 있나 · 끝내기.
use std::path::Path;
use std::time::Duration;

pub struct RunOut {
    pub ok: bool,
    pub stdout: String,
}

/// 실행해 끝날 때까지 기다린다(시간 넘기면 끝내고 실패). 네트워크 없이 도는 --version · --self-test 용.
pub async fn run_capture(exe: &Path, args: &[&str], limit: Duration) -> std::io::Result<RunOut> {
    let child = tokio::process::Command::new(exe)
        .args(args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true)
        .spawn()?;
    match tokio::time::timeout(limit, child.wait_with_output()).await {
        Ok(Ok(o)) => Ok(RunOut {
            ok: o.status.success(),
            stdout: String::from_utf8_lossy(&o.stdout).into_owned(),
        }),
        Ok(Err(e)) => Err(e),
        Err(_) => Err(std::io::Error::new(
            std::io::ErrorKind::TimedOut,
            format!("{}초 안에 끝나지 않았어요", limit.as_secs()),
        )),
    }
}

#[cfg(unix)]
pub fn pid_alive(pid: u32) -> bool {
    use nix::sys::signal::kill;
    use nix::unistd::Pid;
    let Ok(p) = i32::try_from(pid) else {
        return false;
    };
    // EPERM 은 살아 있지만 남의 것 — 살아 있다고 본다
    match kill(Pid::from_raw(p), None) {
        Ok(()) => true,
        Err(e) => e == nix::errno::Errno::EPERM,
    }
}

#[cfg(windows)]
pub fn pid_alive(pid: u32) -> bool {
    std::process::Command::new("tasklist")
        .args(["/FI", &format!("PID eq {pid}"), "/NH", "/FO", "CSV"])
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).contains(&format!("\"{pid}\"")))
        .unwrap_or(false)
}

/// ps 의 경과 시간 「[[일-]시:]분:초」 → 초
#[cfg(unix)]
fn parse_etime(s: &str) -> Option<u64> {
    let (days, rest) = match s.split_once('-') {
        Some((d, r)) => (d.parse::<u64>().ok()?, r),
        None => (0, s),
    };
    let mut secs = 0u64;
    for part in rest.split(':') {
        secs = secs
            .checked_mul(60)?
            .checked_add(part.parse::<u64>().ok()?)?;
    }
    days.checked_mul(86_400)?.checked_add(secs)
}

/// 실행 줄이 dir(설치 폴더 bin/) 의 파일을 가리키나 — 글자 그대로, 또는 정규화한 경로로(/var 와 /private/var,
/// 설치 폴더를 가리키는 심볼릭 링크처럼 같은 파일을 다른 글자로 켠 것도 같다고 본다)
#[cfg(unix)]
fn cmd_in_dir(cmd: &str, dir: &Path) -> bool {
    let raw = dir.to_string_lossy();
    if cmd.contains(raw.as_ref()) {
        return true;
    }
    let Ok(canon) = std::fs::canonicalize(dir) else {
        return false;
    };
    if cmd.contains(canon.to_string_lossy().as_ref()) {
        return true;
    }
    cmd.split_whitespace()
        .filter(|t| t.starts_with('/'))
        .filter_map(|t| std::fs::canonicalize(t).ok())
        .any(|p| p.starts_with(&canon))
}

/// 끄려는 pid 가 control.json 을 쓴 그 프로세스인가 — 실행 줄이 dir(설치 폴더 bin/)의 파일이고,
/// control.json 을 쓴 때(info_written_at)보다 먼저 켜졌어야 한다(늦게 켜졌으면 그 프로세스는 끝났고 pid 가 다시 쓰였다).
#[cfg(unix)]
pub fn same_process(pid: u32, dir: &Path, info_written_at: u64) -> bool {
    let Ok(o) = std::process::Command::new("ps")
        .args(["-p", &pid.to_string(), "-o", "etime=", "-o", "command="])
        .output()
    else {
        return false;
    };
    if !o.status.success() {
        return false;
    }
    let out = String::from_utf8_lossy(&o.stdout);
    let Some((et, cmd)) = out.trim().split_once(char::is_whitespace) else {
        return false;
    };
    let Some(elapsed) = parse_etime(et.trim()) else {
        return false;
    };
    let started = crate::now().saturating_sub(elapsed);
    // 초 단위로 반올림되는 틈을 5초 둔다
    cmd_in_dir(cmd, dir) && started <= info_written_at.saturating_add(5)
}

/// Windows: PowerShell 로 실행 경로 · 시작 시각(유닉스 초)을 읽어 같은 조건으로 본다. 못 읽으면 같다고 보지 않는다(끄지 않는다)
#[cfg(windows)]
pub fn same_process(pid: u32, dir: &Path, info_written_at: u64) -> bool {
    let script = format!(
        "$p = Get-Process -Id {pid} -ErrorAction Stop; $p.Path; [DateTimeOffset]::new($p.StartTime).ToUnixTimeSeconds()"
    );
    let Ok(o) = std::process::Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", &script])
        .output()
    else {
        return false;
    };
    if !o.status.success() {
        return false;
    }
    let out = String::from_utf8_lossy(&o.stdout);
    let mut lines = out.lines().map(str::trim).filter(|l| !l.is_empty());
    let (Some(path), Some(started)) = (
        lines.next(),
        lines.next().and_then(|s| s.parse::<u64>().ok()),
    ) else {
        return false;
    };
    let canon = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    let in_dir = canon(Path::new(path))
        .to_string_lossy()
        .to_lowercase()
        .starts_with(&canon(dir).to_string_lossy().to_lowercase());
    in_dir && started <= info_written_at.saturating_add(5)
}

/// 이 실행 파일(exe)로 돌고 있는 프로세스 pid 들(자기 자신 빼고) — 제어 창구 없이 켜져 있는 브리지를 알아보려고.
/// 실행 줄의 경로 조각을 정규화해 exe 와 같은 파일인지 본다
#[cfg(unix)]
pub fn running_exe(exe: &Path) -> Vec<u32> {
    let Ok(want) = std::fs::canonicalize(exe) else {
        return Vec::new();
    };
    let Ok(o) = std::process::Command::new("ps")
        .args(["-axo", "pid=,command="])
        .output()
    else {
        return Vec::new();
    };
    let me = std::process::id();
    String::from_utf8_lossy(&o.stdout)
        .lines()
        .filter_map(|l| {
            let (pid, cmd) = l.trim().split_once(char::is_whitespace)?;
            let pid = pid.parse::<u32>().ok().filter(|p| *p != me)?;
            cmd.split_whitespace()
                .filter(|t| t.starts_with('/'))
                .any(|t| std::fs::canonicalize(t).is_ok_and(|p| p == want))
                .then_some(pid)
        })
        .collect()
}

/// Windows: 실행 경로로 프로세스를 값싸게 찾을 길이 없어 빈 목록(설계 11-4 수동 확인)
#[cfg(windows)]
pub fn running_exe(_exe: &Path) -> Vec<u32> {
    Vec::new()
}

// 유닉스만: ps 경과 시간 읽기 · sleep 명령으로 유닉스 판 same_process 를 본다(Windows 판은 따로 구현, 설계 11-4 수동 확인)
#[cfg(all(test, unix))]
mod tests {
    use super::*;

    /// 10. 끄기 전 확인 — pid 가 control.json 을 쓴 그 프로세스인지(실행 경로 · 시작 시각). 다시 쓰인 pid 는 끄지 않는다
    #[test]
    fn same_process_checks_path_and_start() -> std::io::Result<()> {
        let mut c = std::process::Command::new("sleep").arg("30").spawn()?;
        let pid = c.id();
        std::thread::sleep(Duration::from_millis(300));
        let now = crate::now();
        let ok = same_process(pid, Path::new("sleep"), now);
        let wrong_path = same_process(pid, Path::new("/no/such/bin/pes-bridge"), now);
        // control.json 이 이 프로세스가 켜지기 100초 전에 쓰였다 = 그때의 프로세스는 끝났고 pid 가 다시 쓰였다
        let reused = same_process(pid, Path::new("sleep"), now.saturating_sub(100));
        let _ = c.kill();
        let _ = c.wait();
        assert!(ok, "같은 프로세스를 알아보지 못함");
        assert!(!wrong_path, "실행 경로가 다른데 같다고 봄");
        assert!(!reused, "시작 시각이 control.json 보다 늦은데 같다고 봄");
        Ok(())
    }

    /// (재검수 6) ps 경과 시간이 터무니없이 커도 넘치지 않는다(None)
    #[test]
    fn etime_does_not_overflow() {
        assert_eq!(
            parse_etime("1-02:03:04"),
            Some(86_400 + 2 * 3600 + 3 * 60 + 4)
        );
        assert_eq!(parse_etime("99999999999999999-00:00:01"), None);
    }
}

#[cfg(unix)]
pub fn kill(pid: u32) {
    use nix::sys::signal::{Signal, kill};
    use nix::unistd::Pid;
    if let Ok(p) = i32::try_from(pid) {
        let _ = kill(Pid::from_raw(p), Signal::SIGKILL);
    }
}

#[cfg(windows)]
pub fn kill(pid: u32) {
    let _ = std::process::Command::new("taskkill")
        .args(["/PID", &pid.to_string(), "/F"])
        .output();
}
