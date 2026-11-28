//! 브리지 판이 낮다(update_required, 티켓 24 설계 4-4 · ticket-23 고침) — PES 가 「판이 낮아 일을 주지 않아요」라고 하면
//! 안내(message)를 이 컴퓨터의 로그와 PES 작업 로그(bridge_update_required)에 남기고, 업데이터에 「지금 확인」을 부탁한다.
//! PES 가 그렇게 답하는 곳: POST /mcp/computer({allowed:false, reason, min, message}) · GET /mcp/live(403 + 같은 JSON) ·
//! pending_work(빈 목록 + reason · min · note).
//!
//! 「지금 확인」 부탁(업데이터가 있을 때만 — ticket-23 설치에는 아직 없을 수 있다):
//! - macOS: ~/Library/LaunchAgents/kr.seliq.pes-bridge-update.plist 가 있으면 `launchctl kickstart gui/<uid>/kr.seliq.pes-bridge-update`.
//!   업데이터를 브리지의 자식으로 띄우면, 업데이터가 브리지를 바꿔 다시 켤 때 launchd 가 함께 죽인다(FIX-t24 8).
//! - Windows: 업데이터 실행 파일이 있으면 `schtasks /Run /TN "PES Bridge Update"`.
//! - 그 밖(또는 위가 실패): 업데이터 실행 파일(PES_UPDATE_HOME 또는 ~/.pes/bridge 의 bin/pes-bridge-update)이 있으면
//!   `check --now` 를 따로 된 프로세스 묶음으로 띄운다.
//! - 업데이터가 없으면 로그만 남긴다.
//!
//! 깨우기 전에 업데이터 run 폴더에 「지금 확인」 표시(run/check-now, 빈 파일 0600)를 쓴다 — 업데이터는 그 표시가 있으면
//! 흩기(0~300초) 없이 바로 확인하고 지운다(ticket-24). 표시가 없으면 kickstart 로 깨워도 업데이터는 흩기를 탄다.
//!
//! 같은 최소 판으로는 30분에 한 번만 부탁한다(업데이터도 30분마다 스스로 돈다). 계정이 여럿이어도 컴퓨터에 하나(Shared).
use crate::log::{Event, line};
use crate::pes::{Pes, VERSION};
use serde_json::{Value, json};
use std::path::PathBuf;
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

/// PES 의 이유 코드(pes-web src/bridgever.ts UPDATE_REQUIRED)
pub const UPDATE_REQUIRED: &str = "update_required";
/// 업데이터 서비스 이름(티켓 24 설계 3-3)
pub const LAUNCHD_LABEL: &str = "kr.seliq.pes-bridge-update";
#[cfg(windows)]
pub const TASK_NAME: &str = "PES Bridge Update";
const EXE: &str = if cfg!(windows) { ".exe" } else { "" };
/// 같은 최소 판으로 다시 부탁하기까지
const GAP: Duration = Duration::from_secs(30 * 60);

/// PES 가 준 「판이 낮음」 — 최소 판과 사람에게 보일 안내
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Required {
    pub min: String,
    pub message: String,
}

impl Required {
    /// PES 답(JSON)에서 — reason 이 update_required 일 때만. 안내는 message(/mcp/computer · /mcp/live) 또는 note(pending_work)
    pub fn from_json(v: &Value) -> Option<Self> {
        if v.get("reason").and_then(Value::as_str) != Some(UPDATE_REQUIRED) {
            return None;
        }
        let min = v
            .get("min")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let message = v
            .get("message")
            .or_else(|| v.get("note"))
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| format!("PES 브리지 판이 낮아 일을 받지 않아요(최소 판 {min})"));
        Some(Self { min, message })
    }
}

impl std::fmt::Display for Required {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{UPDATE_REQUIRED}: {}", self.message)
    }
}

impl std::error::Error for Required {}

/// 같은 까닭(최소 판)으로 계속 부탁하지 않게 — 마지막으로 부탁한 최소 판과 때
pub struct Gap {
    gap: Duration,
    last: Option<(String, Instant)>,
}

impl Gap {
    pub fn new(gap: Duration) -> Self {
        Self { gap, last: None }
    }

    /// 지금 부탁해도 되나 — 되면 이번 때를 적는다. 최소 판이 바뀌면 바로 된다
    pub fn due(&mut self, key: &str, now: Instant) -> bool {
        if let Some((k, t)) = &self.last
            && k == key
            && now.saturating_duration_since(*t) < self.gap
        {
            return false;
        }
        self.last = Some((key.to_string(), now));
        true
    }
}

/// 업데이터에 「지금 확인」 부탁하기(컴퓨터에 하나)
pub struct Updater {
    gap: Mutex<Gap>,
}

impl Default for Updater {
    fn default() -> Self {
        Self::new()
    }
}

impl Updater {
    pub fn new() -> Self {
        Self {
            gap: Mutex::new(Gap::new(GAP)),
        }
    }

    /// PES 가 판이 낮다고 했다 — 간격 안이면 아무것도 하지 않는다(false). 아니면 안내를 남기고 업데이터에 부탁한다(true)
    pub async fn report(&self, pes: &Pes, r: &Required) -> bool {
        let due = self
            .gap
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .due(&r.min, Instant::now());
        if !due {
            return false;
        }
        let who = &pes.account.id;
        line(&format!(
            "[{who}] {} (최소 판 {}, 이 브리지 {VERSION})",
            r.message, r.min
        ));
        let asked = ask().await;
        match &asked {
            Ok(how) => line(&format!(
                "[{who}] 업데이터에 지금 확인을 부탁했어요 — {how}"
            )),
            Err(why) => line(&format!(
                "[{who}] 업데이터에 부탁하지 못했어요 — {why}. 설치 명령을 다시 실행하면 새 판이 깔려요"
            )),
        }
        let ev = Event {
            action: "bridge_update_required",
            project: None,
            stage: None,
            target: None,
            how: match &asked {
                Ok(h) => format!("업데이터에 지금 확인 부탁({h})"),
                Err(w) => format!("업데이터에 부탁하지 못함({w})"),
            },
            why_kind: "rule",
            why: r.message.to_string(),
            result: "denied",
            detail: json!({ "min": r.min, "version": VERSION, "asked": asked.is_ok() }),
        };
        let j = ev.to_json();
        if let Err(e) = pes.bridge_log(&j).await {
            line(&format!(
                "작업 로그를 PES 에 올리지 못해 이 컴퓨터에만 남겨요: {e:#} — {j}"
            ));
        }
        true
    }
}

/// 업데이터 설치 폴더(업데이터 update-core Layout::from_env 와 같다): PES_UPDATE_HOME, 없으면 홈/.pes/bridge
fn update_root() -> Option<PathBuf> {
    match std::env::var_os("PES_UPDATE_HOME").filter(|v| !v.is_empty()) {
        Some(h) => Some(PathBuf::from(h)),
        None => Some(crate::paths::home_dir()?.join(".pes").join("bridge")),
    }
}

/// 업데이터 실행 파일 자리(update-core Layout::updater_bin): 설치 폴더/bin/pes-bridge-update
fn updater_exe() -> Option<PathBuf> {
    Some(
        update_root()?
            .join("bin")
            .join(format!("pes-bridge-update{EXE}")),
    )
}

/// 「지금 확인」 표시 파일 이름 — 업데이터 run 폴더(브리지와 업데이터가 같이 쓰는 곳, control.json 옆).
/// update-core layout.rs 의 같은 이름 상수 · Layout::check_now() 와 짝(ticket-24)
pub const CHECK_NOW: &str = "check-now";

/// 「지금 확인」 표시 파일 자리: 설치 폴더/run/check-now (macOS ~/.pes/bridge/run/check-now,
/// Windows %USERPROFILE%\.pes\bridge\run\check-now)
pub fn check_now() -> Option<PathBuf> {
    Some(update_root()?.join("run").join(CHECK_NOW))
}

/// 「지금 확인」 표시를 쓴다(빈 파일, 있으면 덮어씀, 0600). 업데이터는 이 파일을 보면 흩기(0~300초) 없이 바로 확인하고 지운다 —
/// launchd kickstart · 작업 스케줄러로 깨우면 업데이터는 평소처럼 흩기를 타기 때문이다. run 폴더가 없으면 0700 으로 만든다
fn mark_check_now() -> Result<PathBuf, String> {
    let p = check_now().ok_or_else(|| "홈 폴더를 찾지 못했어요".to_string())?;
    if let Some(dir) = p.parent()
        && !dir.is_dir()
    {
        let mut b = std::fs::DirBuilder::new();
        b.recursive(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            b.mode(0o700);
        }
        b.create(dir)
            .map_err(|e| format!("{} 를 만들지 못했어요: {e}", dir.display()))?;
    }
    crate::paths::write_private(&p, b"")
        .map_err(|e| format!("{} 를 쓰지 못했어요: {e:#}", p.display()))?;
    Ok(p)
}

/// 깨우기 바로 앞 — 표시를 쓰지 못해도 깨운다(그때는 흩기를 타고 늦게 확인한다)
fn mark_before_wake() {
    if let Err(why) = mark_check_now() {
        line(&format!(
            "업데이터 「지금 확인」 표시를 쓰지 못했어요 — {why} (업데이터가 0~5분 뒤에 확인해요)"
        ));
    }
}

/// 업데이터에 부탁한다 → 어떻게 했는지, 못 했으면 까닭
async fn ask() -> Result<String, String> {
    #[cfg(target_os = "macos")]
    {
        match kickstart().await {
            Ok(Some(how)) => return Ok(how),
            Ok(None) => {}
            Err(why) => line(&format!(
                "launchd 로 업데이터를 깨우지 못했어요 — {why} (실행 파일로 해 봐요)"
            )),
        }
    }
    let exe = updater_exe()
        .filter(|p| p.is_file())
        .ok_or_else(|| "이 컴퓨터에 업데이터(pes-bridge-update)가 없어요".to_string())?;
    mark_before_wake();
    #[cfg(windows)]
    {
        match schtasks_run().await {
            Ok(how) => return Ok(how),
            Err(why) => line(&format!(
                "작업 스케줄러로 업데이터를 깨우지 못했어요 — {why} (실행 파일로 해 봐요)"
            )),
        }
    }
    spawn_check(&exe)
}

async fn run_quiet(cmd: &mut tokio::process::Command) -> Result<(), String> {
    cmd.stdin(std::process::Stdio::null()).kill_on_drop(true);
    #[cfg(windows)]
    cmd.creation_flags(crate::device::CREATE_NO_WINDOW);
    let out = tokio::time::timeout(Duration::from_secs(15), cmd.output())
        .await
        .map_err(|_| "15초 안에 끝나지 않았어요".to_string())?
        .map_err(|e| format!("부르지 못했어요: {e}"))?;
    if out.status.success() {
        Ok(())
    } else {
        Err(format!(
            "{} {}",
            out.status,
            String::from_utf8_lossy(&out.stderr).trim()
        ))
    }
}

/// launchd 업데이터 서비스가 등록돼 있으면(plist) kickstart. 등록이 없으면 Ok(None)
#[cfg(target_os = "macos")]
async fn kickstart() -> Result<Option<String>, String> {
    let Some(home) = crate::paths::home_dir() else {
        return Ok(None);
    };
    let plist = home
        .join("Library")
        .join("LaunchAgents")
        .join(format!("{LAUNCHD_LABEL}.plist"));
    if !plist.is_file() {
        return Ok(None);
    }
    let out = tokio::process::Command::new("/usr/bin/id")
        .arg("-u")
        .output()
        .await
        .map_err(|e| format!("사용자 번호를 읽지 못했어요: {e}"))?;
    let uid = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if uid.is_empty() || !uid.chars().all(|c| c.is_ascii_digit()) {
        return Err(format!("사용자 번호가 이상해요({uid})"));
    }
    // 시험은 가짜 launchctl 을 PES_LAUNCHCTL 로 준다 — 시험 빌드(debug)에서만. 배포 판은 늘 /bin/launchctl
    let fake = if cfg!(debug_assertions) {
        std::env::var_os("PES_LAUNCHCTL").filter(|v| !v.is_empty())
    } else {
        None
    };
    let launchctl = fake.map_or_else(|| PathBuf::from("/bin/launchctl"), PathBuf::from);
    let target = format!("gui/{uid}/{LAUNCHD_LABEL}");
    mark_before_wake();
    run_quiet(tokio::process::Command::new(&launchctl).args(["kickstart", &target])).await?;
    Ok(Some(format!("launchctl kickstart {target}")))
}

#[cfg(windows)]
async fn schtasks_run() -> Result<String, String> {
    run_quiet(tokio::process::Command::new("schtasks").args(["/Run", "/TN", TASK_NAME])).await?;
    Ok(format!("schtasks /Run /TN \"{TASK_NAME}\""))
}

/// 업데이터 check --now 를 따로 된 프로세스 묶음으로 띄운다(브리지가 바뀌어 꺼져도 함께 죽지 않게). 끝나면 거둔다
fn spawn_check(exe: &std::path::Path) -> Result<String, String> {
    let mut cmd = tokio::process::Command::new(exe);
    cmd.args(["check", "--now"])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    #[cfg(unix)]
    cmd.process_group(0);
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("업데이터를 띄우지 못했어요: {e}"))?;
    tokio::spawn(async move {
        // 거두기(좀비가 남지 않게). 업데이터가 실패로 끝났으면 이 컴퓨터 로그에 남긴다 — 업데이터는 자기 로그에 까닭을 적는다
        match child.wait().await {
            Ok(st) if st.success() => {}
            Ok(st) => line(&format!(
                "업데이터 check --now 가 실패로 끝났어요({st}) — 업데이터 로그를 보세요"
            )),
            Err(e) => line(&format!("업데이터 check --now 를 기다리지 못했어요: {e}")),
        }
    });
    Ok(format!("{} check --now", exe.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_min_waits_for_the_gap_other_min_does_not() {
        let mut g = Gap::new(Duration::from_secs(60));
        let t = Instant::now();
        assert!(g.due("0.3.0", t));
        assert!(!g.due("0.3.0", t + Duration::from_secs(59)));
        assert!(
            g.due("0.4.0", t + Duration::from_secs(59)),
            "최소 판이 바뀌면 바로"
        );
        assert!(!g.due("0.4.0", t + Duration::from_secs(100)));
        assert!(
            g.due("0.4.0", t + Duration::from_secs(120)),
            "간격이 지나면 다시"
        );
    }

    #[test]
    fn reads_the_three_pes_answers() {
        let c = json!({ "allowed": false, "reason": "update_required", "min": "0.3.0", "message": "낮아요" });
        assert_eq!(
            Required::from_json(&c),
            Some(Required {
                min: "0.3.0".into(),
                message: "낮아요".into()
            })
        );
        let p =
            json!({ "chats": [], "reason": "update_required", "min": "0.3.0", "note": "낮아요 p" });
        assert_eq!(
            Required::from_json(&p).map(|r| r.message),
            Some("낮아요 p".to_string())
        );
        let other = json!({ "allowed": false, "reason": "관리자가 막았어요" });
        assert_eq!(Required::from_json(&other), None);
        let bare = json!({ "reason": "update_required", "min": "1.0.0" });
        assert!(Required::from_json(&bare).is_some_and(|r| r.message.contains("1.0.0")));
    }
}
