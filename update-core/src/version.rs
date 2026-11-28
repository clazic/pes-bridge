//! 판 비교 — semver. 브리지는 「rust-0.3.1」, 릴리스 꼬리표는 「v0.3.1」 꼴이라 앞머리를 떼고 읽는다.
//! semver 로 읽히지 않는 글자(Node 판 「2026.11.27-notice」 등)는 가장 낮은 판으로 친다(설계 14-8).
use semver::Version;

pub fn parse(s: &str) -> Option<Version> {
    let t = s.trim();
    let t = t.strip_prefix("rust-").unwrap_or(t);
    let t = t.strip_prefix('v').unwrap_or(t);
    // Node 판 글자 「2026.11.27-notice」 는 semver 꼴로도 읽힌다(2026.11.27, 꼬리 notice) — 날짜 판(첫 수 2000 이상)은 판으로 치지 않는다
    Version::parse(t).ok().filter(|v| v.major < 2000)
}

/// 후보가 깔린 판보다 높은가. 깔린 판을 읽지 못하면(None) 가장 낮은 판으로 친다.
pub fn is_newer(candidate: &Version, installed: Option<&Version>) -> bool {
    installed.is_none_or(|i| candidate > i)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_prefixes_and_node_text() {
        assert_eq!(parse("rust-0.1.0"), Version::parse("0.1.0").ok());
        assert_eq!(parse("v0.3.1\n"), Version::parse("0.3.1").ok());
        assert_eq!(parse("2026.11.27-notice"), None);
        assert_eq!(parse("2026.11.26-update+c00af43"), None);
        let new = Version::new(0, 2, 0);
        assert!(is_newer(&new, None));
        assert!(is_newer(&new, Some(&Version::new(0, 1, 9))));
        assert!(!is_newer(&new, Some(&Version::new(0, 2, 0))));
        assert!(!is_newer(&new, Some(&Version::new(0, 3, 0))));
    }
}
