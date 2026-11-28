//! PES 브리지 업데이트 공용 라이브러리(티켓 24).
//! 업데이터(pes-bridge-update)와 브리지(pes-bridge)가 같은 코드로 서명을 확인하고 파일을 바꾼다.
//! 설계: think-pes/.scratch/pes-evidence-refit/research/24-bridge-updater-design.md
pub mod control;
pub mod fetch;
pub mod fsops;
pub mod layout;
pub mod lock;
pub mod log;
pub mod manifest;
pub mod proc;
pub mod reason;
pub mod self_update;
pub mod state;
pub mod trust;
pub mod version;

/// 지금 시각(유닉스 초)
pub fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}
