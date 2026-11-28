//! 파일 교체(설계 5-3). 이미 있는 실행 파일에 덮어써서 쓰지 않는다 — 같은 폴더 임시 이름에 쓰고 fsync 한 뒤 이름 바꾸기로 넣는다.
use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

fn tmp_beside(dest: &Path) -> std::io::Result<PathBuf> {
    let dir = dest
        .parent()
        .ok_or_else(|| std::io::Error::other("폴더가 없는 경로예요"))?;
    std::fs::create_dir_all(dir)?;
    let name = dest
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    Ok(dir.join(format!(".{name}.tmp-{}-{}", std::process::id(), rand::random::<u32>())))
}

/// 바이트를 한 번에 바뀌게 쓴다(임시 파일 + fsync + 이름 바꾸기)
pub fn write_atomic(dest: &Path, bytes: &[u8], private: bool) -> std::io::Result<()> {
    let tmp = tmp_beside(dest)?;
    let r = (|| {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        drop(f);
        if private {
            set_private(&tmp)?;
        }
        rename_retry(&tmp, dest)
    })();
    if r.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    r
}

/// src 를 dest 로 복사해 넣는다(dest 가 돌고 있어도 — 새 파일이 이름 바꾸기로 들어간다)
pub fn copy_atomic(src: &Path, dest: &Path) -> std::io::Result<()> {
    let tmp = tmp_beside(dest)?;
    let r = (|| {
        std::fs::copy(src, &tmp)?;
        std::fs::File::open(&tmp)?.sync_all()?;
        set_exec(&tmp)?;
        rename_retry(&tmp, dest)
    })();
    if r.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    r
}

/// 이름 바꾸기 — Windows 백신 검사로 잠깐 잠길 수 있어 1 · 2 · 4초 뒤 다시(설계 5-3)
pub fn rename_retry(from: &Path, to: &Path) -> std::io::Result<()> {
    let mut last = None;
    for wait in [0u64, 1, 2, 4] {
        if wait > 0 {
            std::thread::sleep(Duration::from_secs(wait));
        }
        match std::fs::rename(from, to) {
            Ok(()) => return Ok(()),
            Err(e) => last = Some(e),
        }
    }
    Err(last.unwrap_or_else(|| std::io::Error::other("이름 바꾸기 실패")))
}

pub fn set_exec(p: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o755))?;
    }
    #[cfg(not(unix))]
    let _ = p;
    Ok(())
}

pub fn set_private(p: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o600))?;
    }
    #[cfg(not(unix))]
    let _ = p;
    Ok(())
}

/// 파일의 SHA-256(소문자 16진)과 크기
pub fn sha256_file(p: &Path) -> std::io::Result<(String, u64)> {
    let mut f = std::fs::File::open(p)?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 64 * 1024];
    let mut n = 0u64;
    loop {
        let k = f.read(&mut buf)?;
        if k == 0 {
            break;
        }
        n += k as u64;
        h.update(&buf[..k]);
    }
    Ok((hex::encode(h.finalize()), n))
}

pub fn sha256_bytes(b: &[u8]) -> String {
    hex::encode(Sha256::digest(b))
}
