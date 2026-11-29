//! 폴더 · 실행 파일 찾기. Node 브리지(worker/worker.mjs)와 같은 자리를 쓴다.
use anyhow::{Result, anyhow};
use std::path::{Path, PathBuf};

#[derive(Clone)]
pub struct Paths {
    /// ~/.config/pes-bridge — 계정 · 설정 (PES_BRIDGE_CONF 로 바꿀 수 있다)
    pub conf: PathBuf,
    /// ~/.config/pes-bridge/accounts
    pub accounts: PathBuf,
    /// ~/.pes/docs — 받은 원문 파일과 변환한 Markdown
    pub docs: PathBuf,
    /// ~/.pes/work — AI 작업 폴더(계정마다 하나)
    pub work: PathBuf,
    pub home: PathBuf,
}

impl Paths {
    pub fn new() -> Result<Self> {
        let home =
            home_dir().ok_or_else(|| anyhow!("홈 폴더를 찾지 못했어요(HOME 이 비어 있어요)"))?;
        let conf = std::env::var_os("PES_BRIDGE_CONF")
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".config").join("pes-bridge"));
        Ok(Self::at(home, conf))
    }

    /// 홈 · 설정 폴더를 정해 만든다(시험도 쓴다)
    pub fn at(home: PathBuf, conf: PathBuf) -> Self {
        let pes = home.join(".pes");
        Self {
            accounts: conf.join("accounts"),
            docs: pes.join("docs"),
            work: pes.join("work"),
            conf,
            home,
        }
    }

    /// 조사 도구 사용법(스킬) 폴더 — 있는 것만. AI 는 읽기만 한다.
    pub fn skill_dirs(&self) -> Vec<PathBuf> {
        ["kosis", "vworld", "sgis"]
            .iter()
            .map(|n| self.home.join(".claude").join("skills").join(n))
            .filter_map(|d| std::fs::canonicalize(&d).ok())
            .filter(|d| d.join("SKILL.md").is_file())
            .collect()
    }
}

pub fn home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
        .filter(|p| !p.as_os_str().is_empty())
}

/// PATH 다음에 볼 곳 — 설치 스크립트가 받은 것 · 사용자 설치 · Homebrew (launchd 처럼 PATH 가 짧을 때)
pub fn extra_dirs() -> Vec<PathBuf> {
    let mut v = Vec::new();
    if let Some(h) = home_dir() {
        let rt = h.join(".pes").join("runtime");
        v.push(rt.join("bin"));
        v.push(rt.join("node").join("bin"));
        v.push(h.join(".local").join("bin"));
        if let Some(a) = std::env::var_os("APPDATA").filter(|_| cfg!(windows)) {
            v.push(PathBuf::from(a).join("npm"));
        }
    }
    if !cfg!(windows) {
        v.push(PathBuf::from("/opt/homebrew/bin"));
        v.push(PathBuf::from("/usr/local/bin"));
    }
    v
}

/// 자식 프로세스에 줄 PATH — 지금 PATH 뒤에 extra_dirs 를 붙인다
pub fn child_path() -> std::ffi::OsString {
    let mut dirs: Vec<PathBuf> = std::env::var_os("PATH")
        .map(|p| std::env::split_paths(&p).collect())
        .unwrap_or_default();
    for d in extra_dirs() {
        if !dirs.contains(&d) {
            dirs.push(d);
        }
    }
    std::env::join_paths(dirs).unwrap_or_default()
}

/// 실행 파일 찾기 — PATH 먼저, 그다음 extra_dirs
pub fn which(name: &str) -> Option<PathBuf> {
    let exts: &[&str] = if cfg!(windows) {
        &[".exe", ".cmd", ".bat", ""]
    } else {
        &[""]
    };
    let p = child_path();
    for d in std::env::split_paths(&p) {
        for x in exts {
            let f = d.join(format!("{name}{x}"));
            if f.is_file() {
                return Some(f);
            }
        }
    }
    None
}

/// 남이 읽지 못하게 쓴다(유닉스 0600). 같은 폴더의 임시 파일(처음부터 0600)에 다 쓴 뒤 이름을 바꾼다 —
/// 쓰는 도중에 다른 작업(다른 갈래 · 업데이터)이 반쪽 토큰 파일을 읽지 않고, 잠깐이라도 남이 읽을 수 있는 권한이 되지 않는다
pub fn write_private(path: &Path, bytes: &[u8]) -> Result<()> {
    use std::io::Write;
    let dir = path
        .parent()
        .filter(|d| !d.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    std::fs::create_dir_all(dir)?;
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let tmp = dir.join(format!(
        ".{name}.{}.tmp",
        hex::encode(rand::random::<[u8; 6]>())
    ));
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.mode(0o600);
    }
    let res = (|| -> Result<()> {
        let mut f = o.open(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        drop(f);
        rename_retry(&tmp, path)
    })();
    if res.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    res
}

/// 다시 시도 사이 기다림 — tokio 다중 일꾼 런타임 안(async 작업)이면 block_in_place 로 그 일꾼의 다른 작업을 넘기고 기다린다
/// (async 에서 thread::sleep 으로 일꾼을 막지 않게, 재검수 3 · 5). 런타임 밖 · spawn_blocking 안 · 단일 일꾼 런타임은 그냥 잔다
fn pause(d: std::time::Duration) {
    match tokio::runtime::Handle::try_current() {
        Ok(h) if h.runtime_flavor() == tokio::runtime::RuntimeFlavor::MultiThread => {
            tokio::task::block_in_place(|| std::thread::sleep(d));
        }
        _ => std::thread::sleep(d),
    }
}

/// 이름 바꾸기 — Windows 에서는 다른 프로세스(백신 · 색인 · 그 파일을 읽는 중인 업데이터)가 잠깐 파일을 쥐면 실패한다.
/// 다섯 번(0.05 · 0.1 · 0.2 · 0.4초 간격) 해 보고, 끝내 안 되면 눈에 띄게 로그를 남기고 오류를 돌려준다(성공으로 치지 않는다)
fn rename_retry(from: &Path, to: &Path) -> Result<()> {
    let mut wait = std::time::Duration::from_millis(50);
    let mut last = None;
    for n in 1..=5 {
        match std::fs::rename(from, to) {
            Ok(()) => return Ok(()),
            Err(e) => {
                if n < 5 {
                    pause(wait);
                    wait *= 2;
                }
                last = Some(e);
            }
        }
    }
    let e = last.map_or_else(|| "까닭 모름".to_string(), |e| e.to_string());
    crate::log::line(&format!(
        "!!! 중요: {} 를 저장하지 못했어요(이름 바꾸기 5번 실패: {e}). 다른 프로그램이 그 파일을 쥐고 있는지 보세요 !!!",
        to.display()
    ));
    Err(anyhow!("{} 를 저장하지 못했어요: {e}", to.display()))
}

/// 프롬프트 · 설정에 넣는 경로 글(/ 로)
pub fn slash(p: &Path) -> String {
    p.to_string_lossy().replace('\\', "/")
}

#[cfg(test)]
mod tests {
    use super::*;

    // 유닉스만: 0600 권한 비트를 본다(Windows 에는 같은 권한 비트가 없다)
    #[cfg(unix)]
    #[test]
    fn private_write_replaces_the_file_whole() -> Result<()> {
        use std::os::unix::fs::PermissionsExt;
        let d = tempfile::tempdir()?;
        let f = d.path().join("token.json");
        std::fs::write(&f, "old")?;
        std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o644))?;
        // 같은 파일을 가리키는 다른 이름 — 제자리에 쓰면 이쪽도 바뀐다(통째로 바꾸면 그대로다)
        let other = d.path().join("other");
        std::fs::hard_link(&f, &other)?;
        write_private(&f, b"new")?;
        assert_eq!(std::fs::read_to_string(&f)?, "new");
        assert_eq!(
            std::fs::read_to_string(&other)?,
            "old",
            "임시 파일에 쓰고 이름을 바꾼다(쓰는 도중의 반쪽 파일을 남이 읽지 않게)"
        );
        assert_eq!(std::fs::metadata(&f)?.permissions().mode() & 0o777, 0o600);
        let left: Vec<_> = std::fs::read_dir(d.path())?
            .filter_map(|e| e.ok())
            .map(|e| e.file_name())
            .collect();
        assert_eq!(left.len(), 2, "임시 파일이 남지 않아요: {left:?}");
        Ok(())
    }

    /// (브리지 재검수 3 · 5) async 작업에서 부른 이름 바꾸기 다시 시도의 기다림이 tokio 일꾼을 막지 않는다 —
    /// 일꾼이 하나뿐인 런타임에서도 그사이 다른 작업이 돈다(예전: thread::sleep 이 0.75초 동안 일꾼을 막음)
    #[test]
    fn rename_retry_wait_does_not_block_async_workers() -> Result<()> {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_time()
            .build()?;
        let ticks = rt.block_on(async {
            let d = tempfile::tempdir()?;
            let f = d.path().join("token.json");
            std::fs::create_dir_all(f.join("busy"))?;
            let n = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
            // clone: Arc — 똑딱이 작업과 시험이 같은 셈을 본다
            let n2 = std::sync::Arc::clone(&n);
            let tick = tokio::spawn(async move {
                loop {
                    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
                    n2.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                }
            });
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            let before = n.load(std::sync::atomic::Ordering::SeqCst);
            // clone: 경로 — 막는 작업(spawn_blocking)에서도 한 번 더 부른다
            let f2 = f.clone();
            let r = tokio::spawn(async move { write_private(&f, b"new").is_err() }).await?;
            let r2 =
                tokio::task::spawn_blocking(move || write_private(&f2, b"new").is_err()).await?;
            anyhow::ensure!(r2, "spawn_blocking 안: 자리에 폴더가 있는데 성공으로 침");
            let after = n.load(std::sync::atomic::Ordering::SeqCst);
            tick.abort();
            anyhow::ensure!(r, "자리에 폴더가 있는데 성공으로 침");
            Ok::<usize, anyhow::Error>(after - before)
        })?;
        assert!(
            ticks >= 5,
            "이름 바꾸기를 기다리는 동안 다른 작업이 {ticks}번만 돌았어요"
        );
        Ok(())
    }

    /// 이름 바꾸기가 끝내 안 되면(자리에 폴더가 있음) 오류 — 임시 파일은 남기지 않는다
    #[test]
    fn private_write_fails_cleanly_when_rename_keeps_failing() -> Result<()> {
        let d = tempfile::tempdir()?;
        let f = d.path().join("token.json");
        std::fs::create_dir_all(f.join("busy"))?;
        assert!(write_private(&f, b"new").is_err());
        let left: Vec<_> = std::fs::read_dir(d.path())?
            .filter_map(|e| e.ok())
            .map(|e| e.file_name())
            .collect();
        assert_eq!(left.len(), 1, "임시 파일이 남지 않아요: {left:?}");
        Ok(())
    }
}
