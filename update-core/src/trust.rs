//! 믿는 공개 키(설계 6-3). 공개 키는 코드에 박는다 — 네트워크 · 설정 파일 · 환경변수에서 읽지 않는다.
//! 예외: debug 빌드(cargo build · cargo test 기본)만 PES_UPDATE_TEST_PUBKEY 의 키를 하나 더 믿는다. 배포 빌드(--release)는 믿지 않는다.
//! 예전에는 cargo 기능(test-trust)으로 켰는데, 시험의 dev-dependency 가 기능을 켜 같은 target 의 실행 파일까지 시험 빌드가 됐다(재검수 3).
use crate::manifest::Manifest;
use crate::reason::{Fail, Reason};
use minisign_verify::{Error as SigError, PublicKey, Signature};

/// 운영 공개 키(minisign base64, 두 개까지 — 운영 키 + 다음 키, 설계 6-3 · 릴리스 계획 U3).
/// 아직 운영 키를 만들지 않았다(티켓 24: 진짜 키는 사람이 저장소 밖에서 만든다). 그래서 지금 배포 빌드는 어떤 목록도 믿지 않는다.
///
/// 넣는 법(docs/RELEASE.md (나)):
/// - 값은 각 공개 키 파일(`minisign -G` 가 만든 `.pub`)의 **둘째 줄** — `RW` 로 시작하는 base64 한 줄. 첫 줄(untrusted comment)은 넣지 않는다.
/// - 운영 키를 먼저, 다음 키를 둘째로: `&["RW…운영 키…", "RW…다음 키…"]`. 비밀 키(`.key`)는 절대 저장소에 두지 않는다.
/// - 넣은 뒤 `cargo test`(아래 시험이 꼴을 본다), 배포 빌드의 `--build-info` 가 `production_keys=2`(`scripts/release-check.sh`).
/// - 키 교체: 다음 키를 이미 박아 두었으므로 다음 키로 서명한 새 판에서 옛 키를 빼고 새 다음 키를 더한다.
pub const PRODUCTION_KEYS: &[&str] = &[];

/// 이 빌드가 시험 키를 믿을 수 있나 — debug 빌드만(배포는 cargo build --release, scripts/release-check.sh 가 trust=production 을 확인)
pub const TEST_BUILD: bool = cfg!(debug_assertions);

pub struct Trust {
    keys: Vec<PublicKey>,
}

/// 서명을 확인한 목록
pub struct Verified {
    pub manifest: Manifest,
    pub trusted_comment: String,
}

impl Trust {
    /// 코드에 박은 운영 키만
    pub fn production() -> Result<Self, Fail> {
        let mut keys = Vec::new();
        for k in PRODUCTION_KEYS {
            keys.push(PublicKey::from_base64(k).map_err(|e| {
                Fail::new(
                    Reason::SigKeyUnknown,
                    format!("박아 둔 공개 키를 읽지 못했어요: {e}"),
                )
            })?);
        }
        Ok(Self { keys })
    }

    /// 이 빌드가 쓰는 키 — 운영 키, 시험 빌드면 PES_UPDATE_TEST_PUBKEY 하나 더
    pub fn for_build() -> Result<Self, Fail> {
        #[allow(unused_mut)]
        let mut t = Self::production()?;
        #[cfg(debug_assertions)]
        if let Ok(k) = std::env::var("PES_UPDATE_TEST_PUBKEY") {
            t.keys.push(PublicKey::from_base64(k.trim()).map_err(|e| {
                Fail::new(
                    Reason::SigKeyUnknown,
                    format!("시험 공개 키를 읽지 못했어요: {e}"),
                )
            })?);
        }
        Ok(t)
    }

    /// 시험에서 쓰는 키 하나짜리
    pub fn from_keys(b64: &[&str]) -> Result<Self, Fail> {
        let mut keys = Vec::new();
        for k in b64 {
            keys.push(PublicKey::from_base64(k).map_err(|e| {
                Fail::new(
                    Reason::SigKeyUnknown,
                    format!("공개 키를 읽지 못했어요: {e}"),
                )
            })?);
        }
        Ok(Self { keys })
    }

    pub fn key_count(&self) -> usize {
        self.keys.len()
    }

    /// 목록 파일 + 서명 확인 → 주석과 본문(판 · 채널)이 같은지까지. 하나라도 틀리면 Err — 설치하지 않는다.
    pub fn verify(&self, manifest_bytes: &[u8], sig_text: &str) -> Result<Verified, Fail> {
        let sig = Signature::decode(sig_text)
            .map_err(|e| Fail::new(Reason::SigBad, format!("서명 파일을 읽지 못했어요: {e}")))?;
        if self.keys.is_empty() {
            return Err(Fail::new(
                Reason::NoTrustKeys,
                "믿는 공개 키가 없어요(이 빌드에는 운영 키가 아직 들어 있지 않아요)",
            ));
        }
        for k in &self.keys {
            match k.verify(manifest_bytes, &sig, false) {
                Ok(()) => {
                    let manifest = Manifest::parse(manifest_bytes)?;
                    let tc = sig.trusted_comment().trim().to_string();
                    let want = manifest.expected_comment();
                    if tc != want {
                        return Err(Fail::new(
                            Reason::SigCommentMismatch,
                            format!("서명 주석 「{tc}」이 목록 본문 「{want}」과 달라요"),
                        ));
                    }
                    if manifest.channel != crate::manifest::CHANNEL {
                        return Err(Fail::new(
                            Reason::ChannelMismatch,
                            format!(
                                "목록 채널 「{}」 이 이 업데이터가 받는 채널 「{}」 이 아니에요",
                                manifest.channel,
                                crate::manifest::CHANNEL
                            ),
                        ));
                    }
                    return Ok(Verified {
                        manifest,
                        trusted_comment: tc,
                    });
                }
                Err(SigError::UnexpectedKeyId) => {}
                Err(e) => {
                    // 키는 맞는데 서명이 틀림 — 다른 키로 다시 보지 않는다
                    return Err(Fail::new(
                        Reason::SigBad,
                        format!("서명이 맞지 않아요: {e}"),
                    ));
                }
            }
        }
        Err(Fail::new(
            Reason::SigKeyUnknown,
            "믿는 키로 만든 서명이 아니에요",
        ))
    }
}

/// --build-info 에 찍는 글
pub fn build_info() -> String {
    format!(
        "trust={} production_keys={}",
        if TEST_BUILD { "test" } else { "production" },
        PRODUCTION_KEYS.len()
    )
}

#[cfg(test)]
mod production_keys_tests {
    use super::*;

    /// 사람이 PRODUCTION_KEYS 에 넣은 값이 minisign 공개 키 꼴(.pub 둘째 줄)이고 두 개를 넘지 않는지 — 첫 줄이나 비밀 키를 넣은 실수를 막는다
    #[test]
    fn production_keys_are_minisign_public_keys_at_most_two() {
        assert!(PRODUCTION_KEYS.len() <= 2, "운영 키 + 다음 키, 두 개까지");
        for k in PRODUCTION_KEYS {
            assert!(
                k.starts_with("RW"),
                "공개 키 파일의 둘째 줄(RW…)만 넣어요: {k}"
            );
            assert!(
                PublicKey::from_base64(k).is_ok(),
                "공개 키로 읽히지 않아요: {k}"
            );
        }
        assert!(Trust::production().is_ok());
        let mut uniq: Vec<&&str> = PRODUCTION_KEYS.iter().collect();
        // dedup 은 이웃한 것만 지우므로 먼저 줄 세운다(키가 셋 이상이 되어도 겹침을 잡게)
        uniq.sort();
        uniq.dedup();
        assert_eq!(
            uniq.len(),
            PRODUCTION_KEYS.len(),
            "같은 키를 두 번 넣지 않아요"
        );
    }
}
