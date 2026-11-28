//! 업데이터 로컬 로그(설계 10-1) — 한 줄 JSON, 1 MB × 10개 돌려 쓰기. 토큰 · 키 · 이메일은 넣지 않는다.
use serde_json::{Value, json};
use std::io::Write;
use std::path::{Path, PathBuf};

const MAX: u64 = 1024 * 1024;
const KEEP: usize = 10;

pub struct Log {
    path: PathBuf,
    pub run_id: String,
}

impl Log {
    pub fn new(path: PathBuf) -> Self {
        Self {
            path,
            run_id: format!("{:08x}", rand::random::<u32>()),
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// 한 줄 쓴다. 로그를 못 써도 업데이트 판단은 바뀌지 않는다(표준 오류로 알리고 넘어간다).
    #[allow(clippy::too_many_arguments)]
    pub fn write(
        &self,
        step: &str,
        result: &str,
        reason: Option<&str>,
        from: Option<&str>,
        to: Option<&str>,
        detail: &str,
        ms: u128,
    ) {
        let line: Value = json!({
            "at": crate::now(), "run_id": self.run_id, "step": step, "from": from, "to": to,
            "result": result, "reason": reason, "detail": detail, "ms": ms as u64,
        });
        eprintln!(
            "[pes-bridge-update] {step} {result} {} {detail}",
            reason.unwrap_or("")
        );
        if let Err(e) = self.append(&line.to_string()) {
            eprintln!(
                "[pes-bridge-update] 로그를 쓰지 못했어요({}): {e}",
                self.path.display()
            );
        }
    }

    fn append(&self, line: &str) -> std::io::Result<()> {
        if let Some(d) = self.path.parent() {
            std::fs::create_dir_all(d)?;
        }
        if std::fs::metadata(&self.path).map(|m| m.len()).unwrap_or(0) > MAX {
            self.rotate();
        }
        let mut f = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.path)?;
        writeln!(f, "{line}")
    }

    fn rotate(&self) {
        let name = |i: usize| PathBuf::from(format!("{}.{i}", self.path.display()));
        let _ = std::fs::remove_file(name(KEEP - 1));
        for i in (1..KEEP - 1).rev() {
            let _ = std::fs::rename(name(i), name(i + 1));
        }
        let _ = std::fs::rename(&self.path, name(1));
    }
}
