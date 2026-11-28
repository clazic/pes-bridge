//! 이유 코드(설계 10-1). 로그 · 상태 파일 · PES 기록에 같은 글자를 쓴다.
use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reason {
    Net,
    SigBad,
    SigKeyUnknown,
    SigCommentMismatch,
    HashMismatch,
    SizeMismatch,
    NotNewer,
    NoPlatform,
    SchemaUnknown,
    UpdaterTooOld,
    NeedsReinstall,
    Disk,
    Perm,
    TrialFailed,
    Busy,
    SwapFailed,
    NotReady,
    Crashed,
    WrongVersion,
    NoLive,
    OldAlsoDown,
    /// 아래는 설계 목록에 더한 것 — 다른 업데이터가 잠금을 쥠 · 되돌린 판 · 브리지가 깔려 있지 않음 · 브리지가 응답 없음 · 목록 꼴이 틀림
    Locked,
    BadVersion,
    NotInstalled,
    NoResponse,
    BadManifest,
    /// 이 빌드에 믿는 공개 키가 하나도 없음(운영 키를 아직 넣지 않음) — 받지도 않고 건너뜀
    NoTrustKeys,
    /// 서명은 맞는데 목록 채널이 이 업데이터가 받는 채널(stable)이 아님
    ChannelMismatch,
    /// 새 판이 준비되지 못했는데 PES 에 닿지 않음(업데이터도 닿지 않거나 새 판이 「PES 에 닿지 않음」을 알림) — 판 탓이 아니라 기다린다
    PesUnreachable,
    /// 새 판이 준비되지 못했는데 PES 가 이 컴퓨터를 막음 — 판 탓이 아니라 기다린다
    ComputerBlocked,
}

impl Reason {
    pub fn code(self) -> &'static str {
        match self {
            Reason::Net => "net",
            Reason::SigBad => "sig_bad",
            Reason::SigKeyUnknown => "sig_key_unknown",
            Reason::SigCommentMismatch => "sig_comment_mismatch",
            Reason::HashMismatch => "hash_mismatch",
            Reason::SizeMismatch => "size_mismatch",
            Reason::NotNewer => "not_newer",
            Reason::NoPlatform => "no_platform",
            Reason::SchemaUnknown => "schema_unknown",
            Reason::UpdaterTooOld => "updater_too_old",
            Reason::NeedsReinstall => "needs_reinstall",
            Reason::Disk => "disk",
            Reason::Perm => "perm",
            Reason::TrialFailed => "trial_failed",
            Reason::Busy => "busy",
            Reason::SwapFailed => "swap_failed",
            Reason::NotReady => "not_ready",
            Reason::Crashed => "crashed",
            Reason::WrongVersion => "wrong_version",
            Reason::NoLive => "no_live",
            Reason::OldAlsoDown => "old_also_down",
            Reason::Locked => "locked",
            Reason::BadVersion => "bad_version",
            Reason::NotInstalled => "not_installed",
            Reason::NoResponse => "no_response",
            Reason::BadManifest => "bad_manifest",
            Reason::NoTrustKeys => "no_trust_keys",
            Reason::ChannelMismatch => "channel_mismatch",
            Reason::PesUnreachable => "pes_unreachable",
            Reason::ComputerBlocked => "computer_blocked",
        }
    }
}

impl fmt::Display for Reason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.code())
    }
}

/// 이유 코드와 사람이 읽는 한국어 한 줄
#[derive(Debug)]
pub struct Fail {
    pub reason: Reason,
    pub detail: String,
}

impl Fail {
    pub fn new(reason: Reason, detail: impl Into<String>) -> Self {
        Self {
            reason,
            detail: detail.into(),
        }
    }
}

impl fmt::Display for Fail {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} — {}", self.reason, self.detail)
    }
}

impl std::error::Error for Fail {}

/// 파일 오류를 이유 코드로(권한 · 디스크 · 그 밖)
pub fn io_reason(e: &std::io::Error) -> Reason {
    match e.kind() {
        std::io::ErrorKind::PermissionDenied | std::io::ErrorKind::ReadOnlyFilesystem => {
            Reason::Perm
        }
        std::io::ErrorKind::StorageFull | std::io::ErrorKind::QuotaExceeded => Reason::Disk,
        _ => Reason::SwapFailed,
    }
}
