//! 받기(설계 4-1). https 만(127.0.0.1 시험 서버는 예외), 허용한 호스트만, 넘겨주기 5번까지, 크기 상한, 30초 시간 제한.
//! 서명을 확인하므로 배포처를 믿지 않는다 — 여기서는 엉뚱한 곳 · 너무 큰 것만 막는다.
use crate::reason::{Fail, Reason};
use sha2::{Digest, Sha256};
use std::io::Write;
use std::path::Path;
use std::time::Duration;
use url::Url;

pub const MANIFEST_MAX: u64 = 64 * 1024;
pub const SIG_MAX: u64 = 4 * 1024;
pub const EXE_MAX: u64 = 100 * 1024 * 1024;
pub const DEFAULT_URL: &str =
    "https://github.com/clazic/pes-bridge/releases/latest/download/manifest.json";

const HOSTS: &[&str] = &[
    "github.com",
    "objects.githubusercontent.com",
    "release-assets.githubusercontent.com",
];

fn loopback(u: &Url) -> bool {
    matches!(u.host_str(), Some("127.0.0.1") | Some("localhost") | Some("[::1]"))
}

/// 허용: 기본 호스트 + 목록 주소의 호스트(PES_UPDATE_URL), https. 127.0.0.1 은 http 도.
fn allowed(u: &Url, extra_host: Option<&str>) -> bool {
    if loopback(u) {
        return matches!(u.scheme(), "http" | "https");
    }
    u.scheme() == "https"
        && u
            .host_str()
            .is_some_and(|h| HOSTS.contains(&h) || Some(h) == extra_host)
}

pub struct Fetcher {
    http: reqwest::Client,
    pub manifest_url: Url,
}

pub enum Got {
    Body(Vec<u8>, Option<String>),
    NotModified,
}

fn net(detail: String) -> Fail {
    Fail::new(Reason::Net, detail)
}

impl Fetcher {
    pub fn new(manifest_url: &str) -> Result<Self, Fail> {
        let u = Url::parse(manifest_url)
            .map_err(|e| net(format!("목록 주소가 틀려요({manifest_url}): {e}")))?;
        let extra = u.host_str().map(str::to_string);
        if !allowed(&u, extra.as_deref()) {
            return Err(net(format!("목록 주소는 https 만 써요: {u}")));
        }
        let policy = reqwest::redirect::Policy::custom(move |a| {
            if a.previous().len() >= 5 {
                a.error("넘겨주기가 5번을 넘었어요")
            } else if !allowed(a.url(), extra.as_deref()) {
                a.error("허용하지 않은 곳으로 넘겨주었어요")
            } else {
                a.follow()
            }
        });
        let http = reqwest::Client::builder()
            .redirect(policy)
            .timeout(Duration::from_secs(30))
            .connect_timeout(Duration::from_secs(15))
            .user_agent(concat!("pes-bridge-update/", env!("CARGO_PKG_VERSION")))
            .build()
            .map_err(|e| net(format!("받기 준비 실패: {e}")))?;
        Ok(Self {
            http,
            manifest_url: u,
        })
    }

    /// 목록 옆 파일 주소(같은 릴리스 안)
    pub fn sibling(&self, name: &str) -> Result<Url, Fail> {
        self.manifest_url
            .join(name)
            .map_err(|e| net(format!("파일 주소를 만들지 못했어요({name}): {e}")))
    }

    /// 작은 파일을 메모리로(목록 · 서명). etag 가 있으면 바뀌지 않았을 때 NotModified.
    pub async fn get_small(&self, u: &Url, max: u64, etag: Option<&str>) -> Result<Got, Fail> {
        let mut rq = self.http.get(u.as_str());
        if let Some(t) = etag {
            rq = rq.header(reqwest::header::IF_NONE_MATCH, t);
        }
        let mut r = rq.send().await.map_err(|e| net(format!("{u} 를 받지 못했어요: {e}")))?;
        if r.status() == reqwest::StatusCode::NOT_MODIFIED {
            return Ok(Got::NotModified);
        }
        if !r.status().is_success() {
            return Err(net(format!("{u} → HTTP {}", r.status())));
        }
        let tag = r
            .headers()
            .get(reqwest::header::ETAG)
            .and_then(|v| v.to_str().ok())
            .map(str::to_string);
        let mut out = Vec::new();
        while let Some(c) = r.chunk().await.map_err(|e| net(format!("받다 끊겼어요: {e}")))? {
            out.extend_from_slice(&c);
            if out.len() as u64 > max {
                return Err(net(format!("{u} 가 너무 커요({max} 바이트 넘음)")));
            }
        }
        Ok(Got::Body(out, tag))
    }

    /// 실행 파일을 dest 로 받고 크기 · SHA-256 을 확인한다. 틀리면 받은 파일을 지우고 Err.
    pub async fn download_checked(
        &self,
        u: &Url,
        dest: &Path,
        want_size: u64,
        want_sha: &str,
    ) -> Result<(), Fail> {
        let r = self.download_inner(u, dest, want_size, want_sha).await;
        if r.is_err() {
            let _ = std::fs::remove_file(dest);
        }
        r
    }

    async fn download_inner(
        &self,
        u: &Url,
        dest: &Path,
        want_size: u64,
        want_sha: &str,
    ) -> Result<(), Fail> {
        if want_size > EXE_MAX {
            return Err(Fail::new(
                Reason::SizeMismatch,
                format!("목록의 크기 {want_size} 가 상한 {EXE_MAX} 를 넘어요"),
            ));
        }
        let mut r = self
            .http
            .get(u.as_str())
            .timeout(Duration::from_secs(600))
            .send()
            .await
            .map_err(|e| net(format!("{u} 를 받지 못했어요: {e}")))?;
        if !r.status().is_success() {
            return Err(net(format!("{u} → HTTP {}", r.status())));
        }
        if let Some(d) = dest.parent() {
            std::fs::create_dir_all(d)
                .map_err(|e| Fail::new(crate::reason::io_reason(&e), format!("폴더를 만들지 못했어요: {e}")))?;
        }
        let mut f = std::fs::File::create(dest)
            .map_err(|e| Fail::new(crate::reason::io_reason(&e), format!("파일을 만들지 못했어요: {e}")))?;
        let mut h = Sha256::new();
        let mut n = 0u64;
        loop {
            let c = match r.chunk().await {
                Ok(Some(c)) => c,
                Ok(None) => break,
                Err(e) => return Err(net(format!("받다 끊겼어요: {e}"))),
            };
            n += c.len() as u64;
            if n > want_size {
                return Err(Fail::new(
                    Reason::SizeMismatch,
                    format!("받은 크기가 목록 크기 {want_size} 를 넘어요"),
                ));
            }
            h.update(&c);
            f.write_all(&c)
                .map_err(|e| Fail::new(crate::reason::io_reason(&e), format!("파일을 쓰지 못했어요: {e}")))?;
        }
        f.sync_all()
            .map_err(|e| Fail::new(crate::reason::io_reason(&e), format!("파일을 쓰지 못했어요: {e}")))?;
        if n != want_size {
            return Err(Fail::new(
                Reason::SizeMismatch,
                format!("받은 크기 {n} 가 목록 크기 {want_size} 와 달라요"),
            ));
        }
        let got = hex::encode(h.finalize());
        if !got.eq_ignore_ascii_case(want_sha) {
            return Err(Fail::new(
                Reason::HashMismatch,
                "받은 파일의 SHA-256 이 목록과 달라요",
            ));
        }
        crate::fsops::set_exec(dest)
            .map_err(|e| Fail::new(crate::reason::io_reason(&e), format!("실행 권한을 주지 못했어요: {e}")))?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hosts() -> Result<(), url::ParseError> {
        let gh = Url::parse("https://github.com/x")?;
        assert!(allowed(&gh, None));
        assert!(!allowed(&Url::parse("http://github.com/x")?, None));
        assert!(!allowed(&Url::parse("https://evil.example/x")?, None));
        assert!(allowed(&Url::parse("https://mirror.example/x")?, Some("mirror.example")));
        assert!(allowed(&Url::parse("http://127.0.0.1:9/x")?, None));
        Ok(())
    }
}
