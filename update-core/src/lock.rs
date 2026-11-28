//! 교체 잠금(state/update.lock). 업데이터 · 브리지(업데이터 갱신)가 같은 파일을 잡는다.
//! 표준 File::try_lock(유닉스 flock, Windows LockFileEx) — 따로 크레이트도 unsafe 도 없다. 프로세스가 죽으면 운영체제가 푼다.
use std::fs::{File, TryLockError};
use std::path::Path;

pub struct LockGuard {
    _file: File,
}

/// 잡으면 Some, 다른 프로세스가 쥐고 있으면 None
pub fn try_lock(path: &Path) -> std::io::Result<Option<LockGuard>> {
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d)?;
    }
    let f = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(path)?;
    match f.try_lock() {
        Ok(()) => Ok(Some(LockGuard { _file: f })),
        Err(TryLockError::WouldBlock) => Ok(None),
        Err(TryLockError::Error(e)) => Err(e),
    }
}
