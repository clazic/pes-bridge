//! 설치 폴더 배치(설계 3-2). macOS ~/.pes/bridge, Windows %USERPROFILE%\\.pes\\bridge. 시험은 PES_UPDATE_HOME 으로 바꾼다.
use std::path::{Path, PathBuf};

pub const EXE: &str = if cfg!(windows) { ".exe" } else { "" };

/// 「지금 확인」 표시 파일 이름(run/ 안). 브리지(ticket-23 bridge/src/updater.rs 의 같은 이름 상수 CHECK_NOW · check_now())가 쓰고,
/// 업데이터가 있으면 흩기 없이 바로 확인하고 지운다. 합칠 때 브리지 쪽이 이 상수를 쓰게 한 곳으로 모은다.
pub const CHECK_NOW: &str = "check-now";

pub struct Layout {
    pub root: PathBuf,
}

impl Layout {
    pub fn new(root: PathBuf) -> Self {
        Self { root }
    }

    /// PES_UPDATE_HOME, 없으면 홈/.pes/bridge
    pub fn from_env() -> Option<Self> {
        if let Some(h) = std::env::var_os("PES_UPDATE_HOME").filter(|v| !v.is_empty()) {
            return Some(Self::new(PathBuf::from(h)));
        }
        let home = std::env::var_os("HOME")
            .or_else(|| std::env::var_os("USERPROFILE"))
            .filter(|v| !v.is_empty())?;
        Some(Self::new(Path::new(&home).join(".pes").join("bridge")))
    }

    pub fn bin(&self) -> PathBuf {
        self.root.join("bin")
    }
    pub fn prev(&self) -> PathBuf {
        self.root.join("prev")
    }
    pub fn staging(&self) -> PathBuf {
        self.root.join("staging")
    }
    pub fn state(&self) -> PathBuf {
        self.root.join("state")
    }
    pub fn run(&self) -> PathBuf {
        self.root.join("run")
    }

    pub fn bridge_bin(&self) -> PathBuf {
        self.bin().join(format!("pes-bridge{EXE}"))
    }
    pub fn updater_bin(&self) -> PathBuf {
        self.bin().join(format!("pes-bridge-update{EXE}"))
    }
    pub fn prev_bridge(&self) -> PathBuf {
        self.prev().join(format!("pes-bridge{EXE}"))
    }
    pub fn prev_updater(&self) -> PathBuf {
        self.prev().join(format!("pes-bridge-update{EXE}"))
    }
    pub fn prev_version(&self) -> PathBuf {
        self.prev().join("version.txt")
    }
    pub fn staged_dir(&self, version: &str) -> PathBuf {
        self.staging().join(version)
    }
    pub fn staged_bridge(&self, version: &str) -> PathBuf {
        self.staged_dir(version).join(format!("pes-bridge{EXE}"))
    }
    pub fn staged_updater(&self, version: &str) -> PathBuf {
        self.staged_dir(version)
            .join(format!("pes-bridge-update{EXE}"))
    }
    pub fn update_json(&self) -> PathBuf {
        self.state().join("update.json")
    }
    pub fn lock_file(&self) -> PathBuf {
        self.state().join("update.lock")
    }
    pub fn bad_versions(&self) -> PathBuf {
        self.state().join("bad-versions.json")
    }
    /// 업데이터가 서명을 확인한 마지막 목록(브리지가 업데이터를 갱신할 때 서명을 다시 확인해 쓴다)
    pub fn manifest_cache(&self) -> PathBuf {
        self.state().join("manifest.json")
    }
    pub fn manifest_sig_cache(&self) -> PathBuf {
        self.state().join("manifest.json.minisig")
    }
    /// 서명을 확인한 목록을 받은 실제 릴리스 주소(latest 를 따라간 것) — 업데이터 자신 갱신이 같은 릴리스에서 받는다
    pub fn manifest_url_cache(&self) -> PathBuf {
        self.state().join("manifest.url")
    }
    pub fn etag_file(&self) -> PathBuf {
        self.state().join("manifest.etag")
    }
    pub fn control_json(&self) -> PathBuf {
        self.run().join("control.json")
    }
    /// 「지금 확인」 표시: 설치 폴더/run/check-now (macOS ~/.pes/bridge/run/check-now, Windows %USERPROFILE%\.pes\bridge\run\check-now)
    pub fn check_now(&self) -> PathBuf {
        self.run().join(CHECK_NOW)
    }

    /// 업데이터 로그 — PES_UPDATE_LOG, macOS ~/Library/Logs, Windows %LOCALAPPDATA%\\pes-bridge, 그 밖 state/
    pub fn log_file(&self) -> PathBuf {
        if let Some(p) = std::env::var_os("PES_UPDATE_LOG").filter(|v| !v.is_empty()) {
            return PathBuf::from(p);
        }
        if std::env::var_os("PES_UPDATE_HOME").is_some() {
            return self.state().join("update.log");
        }
        if cfg!(target_os = "macos")
            && let Some(h) = std::env::var_os("HOME")
        {
            return Path::new(&h)
                .join("Library")
                .join("Logs")
                .join("pes-bridge-update.log");
        }
        if cfg!(windows)
            && let Some(a) = std::env::var_os("LOCALAPPDATA")
        {
            return Path::new(&a).join("pes-bridge").join("update.log");
        }
        self.state().join("update.log")
    }
}
