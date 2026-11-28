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
    /// installed · rolled_back · sig_failed · download_failed · needs_reinstall · waiting_long · updater_updated · updater_rolled_back · old_also_down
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
    #[serde(default)]
    pub events: Vec<Event>,
}

const MAX_EVENTS: usize = 50;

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

    pub fn push_event(&mut self, e: Event) {
        self.events.push(e);
        if self.events.len() > MAX_EVENTS {
            let cut = self.events.len() - MAX_EVENTS;
            self.events.drain(..cut);
        }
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
