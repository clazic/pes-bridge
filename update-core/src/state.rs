//! 진행 기록(state/update.json, 설계 5-5) · 되돌린 판(state/bad-versions.json).
//! 단계마다 먼저 적고 한다 — 도중에 꺼지면 다음 실행이 이 기록을 보고 정리한다.
use crate::fsops::write_atomic;
use crate::layout::Layout;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    #[default]
    Idle,
    Staged,
    WaitingIdle,
    Draining,
    Swapped,
    HealthWait,
    Done,
    RolledBack,
    Failed,
}

impl Phase {
    /// 끝나지 않은(다음 실행이 먼저 정리해야 하는) 단계
    pub fn unfinished(self) -> bool {
        matches!(self, Phase::Draining | Phase::Swapped | Phase::HealthWait)
    }
}

/// PES 로 올릴 사건(설계 10-2). 업데이터는 PES 에 직접 말하지 않는다 — 브리지가 이것을 읽어 올리고 비운다.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Event {
    pub at: u64,
    /// installed · rolled_back · sig_failed · download_failed · needs_reinstall · waiting_long · updater_updated · updater_rolled_back · updater_rollback_failed · old_also_down
    pub kind: String,
    pub from: Option<String>,
    pub to: Option<String>,
    pub reason: Option<String>,
    pub detail: String,
    pub manifest_sha256: Option<String>,
    pub ms: u64,
}

#[derive(Debug, Default, Serialize, Deserialize)]
pub struct UpdateState {
    pub phase: Phase,
    pub from: Option<String>,
    pub to: Option<String>,
    pub at: u64,
    pub run_id: String,
    pub reason: Option<String>,
    pub detail: Option<String>,
    /// 교체 전 브리지 pid(새 프로세스와 가리기)
    pub old_pid: Option<u32>,
    /// 교체 전 알림(/mcp/live)에 붙은 계정이 있었나
    pub prev_live: bool,
    /// 교체 전 브리지가 「준비됨」이었나 — 아니었으면(PES 가 컴퓨터를 막음 등) 되돌린 옛 판 확인에서 준비됨을 요구하지 않는다(새 판의 준비됨 확인은 건너뛰지 않는다)
    #[serde(default = "yes")]
    pub prev_ready: bool,
    /// 교체 전 브리지가 계정을 읽어 돌리고 있었나(알림에 붙음, 또는 계정 수 > 0 이고 unlinked 아님) — 새 판만 unlinked 면 판 탓(브리지 재검수 4 · A)
    #[serde(default)]
    pub prev_linked: bool,
    /// 바빠서 기다리기 시작한 때
    pub waiting_since: Option<u64>,
    /// 연달아 받기 실패한 수(3번이면 PES 알림)
    #[serde(default)]
    pub download_failures: u32,
    /// 「다시 설치」 안내를 마지막으로 올린 때(하루 한 번)
    #[serde(default)]
    pub reinstall_noted_at: Option<u64>,
    #[serde(default)]
    pub waiting_noted: bool,
    /// 건강 확인을 「PES 에 닿지 않음」으로 미룬 수(업데이터는 PES 에 닿는데 새 판만 닿지 않는다고 할 때만 센다 — 끝없이 미루지 않게)
    #[serde(default)]
    pub health_waits: u32,
    #[serde(default)]
    pub events: Vec<Event>,
}

const MAX_EVENTS: usize = 50;

fn yes() -> bool {
    true
}

impl UpdateState {
    pub fn load(l: &Layout) -> Self {
        std::fs::read(l.update_json())
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }

    pub fn save(&self, l: &Layout) -> std::io::Result<()> {
        let b = serde_json::to_vec_pretty(self).map_err(std::io::Error::other)?;
        write_atomic(&l.update_json(), &b, true)
    }

    /// 브리지가 PES 로 올릴 사건을 가져가며 비운다 — 업데이터와 같은 잠금(state/update.lock)을 쥐고.
    /// 업데이터가 돌고 있으면(잠금) Ok(None) — 다음에 가져간다. 비운 기록을 쓰지 못하면 Err(가져가지 않은 것으로).
    pub fn take_events(l: &Layout) -> std::io::Result<Option<Vec<Event>>> {
        let Some(_g) = crate::lock::try_lock(&l.lock_file())? else {
            return Ok(None);
        };
        let mut st = Self::load(l);
        let evs = std::mem::take(&mut st.events);
        if !evs.is_empty() {
            st.save(l)?;
        }
        Ok(Some(evs))
    }

    pub fn push_event(&mut self, e: Event) {
        self.events.push(e);
        if self.events.len() > MAX_EVENTS {
            let cut = self.events.len() - MAX_EVENTS;
            self.events.drain(..cut);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ev(kind: &str) -> Event {
        Event {
            at: 1,
            kind: kind.into(),
            from: None,
            to: None,
            reason: None,
            detail: String::new(),
            manifest_sha256: None,
            ms: 0,
        }
    }

    /// 14. 브리지가 사건을 가져가며 비울 때 업데이터와 같은 잠금을 쥔다 — 업데이터가 쓰는 중이면 다음에
    #[test]
    fn take_events_holds_the_lock() -> anyhow::Result<()> {
        let d = tempfile::tempdir()?;
        let l = Layout::new(d.path().to_path_buf());
        let mut st = UpdateState::default();
        st.push_event(ev("installed"));
        st.push_event(ev("rolled_back"));
        st.save(&l)?;
        let g = crate::lock::try_lock(&l.lock_file())?
            .ok_or_else(|| anyhow::anyhow!("잠금 못 잡음"))?;
        assert!(
            UpdateState::take_events(&l)?.is_none(),
            "업데이터가 잠금을 쥐었는데 비움"
        );
        assert_eq!(UpdateState::load(&l).events.len(), 2);
        drop(g);
        // 같은 시험 프로세스의 다른 시험이 자식을 띄우는 순간(fork ~ exec)에는 잠금 파일 서술자가 잠깐 남을 수 있다 — None 은 「다음에」라 조금 기다려 다시
        let mut got = None;
        for _ in 0..20 {
            got = UpdateState::take_events(&l)?;
            if got.is_some() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        let got = got.ok_or_else(|| anyhow::anyhow!("잠금이 풀렸는데 못 가져옴"))?;
        assert_eq!(
            got.iter().map(|e| e.kind.as_str()).collect::<Vec<_>>(),
            ["installed", "rolled_back"]
        );
        assert!(UpdateState::load(&l).events.is_empty());
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BadEntry {
    pub reason: String,
    pub at: u64,
    pub detail: String,
}

#[derive(Debug, Default, Serialize, Deserialize)]
pub struct BadVersions(pub BTreeMap<String, BadEntry>);

impl BadVersions {
    pub fn load(l: &Layout) -> Self {
        std::fs::read(l.bad_versions())
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }

    pub fn save(&self, l: &Layout) -> std::io::Result<()> {
        let b = serde_json::to_vec_pretty(self).map_err(std::io::Error::other)?;
        write_atomic(&l.bad_versions(), &b, false)
    }

    pub fn contains(&self, v: &str) -> bool {
        self.0.contains_key(v)
    }

    pub fn add(&mut self, v: &str, reason: &str, detail: &str) {
        self.0.insert(
            v.to_string(),
            BadEntry {
                reason: reason.to_string(),
                at: crate::now(),
                detail: detail.to_string(),
            },
        );
    }
}
