//! 서비스 관리자(설계 3-3 · 11-1). 업데이터는 등록 내용(plist · 작업)을 바꾸지 않고, 끝난 브리지를 다시 켜는 일만 한다.
//! - launchd: KeepAlive 가 끝난 이유와 상관없이 다시 켠다 — 업데이터는 기다리기만(빨리 켜지게 kickstart 를 한 번 부른다).
//! - schtasks: 종료 코드 0 은 다시 켜지 않으므로 `schtasks /Run /TN "PES Bridge"` 로 직접 켠다.
//! - direct: 업데이터가 bin/pes-bridge 를 직접 띄운다(자동 시험 — debug 빌드만).
//! - keepalive: 다른 관리자가 끝난 브리지를 저절로 다시 켠다 — 업데이터는 아무것도 부르지 않고 기다리기만(launchd 흉내 시험 — debug 빌드만).
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Service {
    Launchd,
    Schtasks,
    Direct,
    Keepalive,
}

pub const LAUNCHD_LABEL: &str = "kr.seliq.pes-bridge";
pub const TASK_NAME: &str = "PES Bridge";

impl Service {
    pub fn from_env() -> Self {
        // 시험 값(direct · keepalive)은 debug 빌드만 듣는다 — 배포 빌드는 늘 그 OS 의 서비스 관리자
        let test = cfg!(debug_assertions);
        match std::env::var("PES_UPDATE_SERVICE").as_deref() {
            Ok("direct") if test => Service::Direct,
            Ok("keepalive") if test => Service::Keepalive,
            Ok("launchd") => Service::Launchd,
            Ok("schtasks") => Service::Schtasks,
            _ if cfg!(windows) => Service::Schtasks,
            _ => Service::Launchd,
        }
    }

    /// 브리지를 켠다. 실패하면 이유 글.
    pub fn start(self, bridge: &Path) -> Result<(), String> {
        match self {
            Service::Launchd => {
                let uid = std::process::Command::new("id")
                    .arg("-u")
                    .output()
                    .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
                    .unwrap_or_default();
                // KeepAlive 가 어차피 켠다 — kickstart 가 실패해도 기다리면 된다
                let _ = std::process::Command::new("launchctl")
                    .args(["kickstart", &format!("gui/{uid}/{LAUNCHD_LABEL}")])
                    .output();
                Ok(())
            }
            Service::Schtasks => {
                let o = std::process::Command::new("schtasks")
                    .args(["/Run", "/TN", TASK_NAME])
                    .output()
                    .map_err(|e| format!("schtasks 를 부르지 못했어요: {e}"))?;
                if o.status.success() {
                    Ok(())
                } else {
                    Err(format!(
                        "schtasks /Run 실패: {}",
                        String::from_utf8_lossy(&o.stderr).trim()
                    ))
                }
            }
            Service::Keepalive => Ok(()),
            Service::Direct => {
                let mut c = std::process::Command::new(bridge)
                    .stdin(std::process::Stdio::null())
                    .stdout(std::process::Stdio::null())
                    .stderr(std::process::Stdio::null())
                    .spawn()
                    .map_err(|e| format!("브리지를 띄우지 못했어요: {e}"))?;
                // 끝나면 거둔다(좀비가 남으면 살아 있는 것처럼 보인다). 업데이터가 먼저 끝나도 브리지는 계속 돈다.
                std::thread::spawn(move || {
                    let _ = c.wait();
                });
                Ok(())
            }
        }
    }
}
