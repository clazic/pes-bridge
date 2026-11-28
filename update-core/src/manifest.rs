//! 목록 파일(manifest.json, 설계 4-3). 서명은 이 파일 하나에만 하고, 실행 파일은 여기 적힌 SHA-256 · 크기로 확인한다.
use crate::reason::{Fail, Reason};
use semver::Version;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const SCHEMA: u32 = 1;
/// 이 업데이터가 받는 채널 — 서명 주석 · 목록 본문의 채널이 이것이어야 한다
pub const CHANNEL: &str = "stable";

#[derive(Debug, Serialize, Deserialize)]
pub struct Manifest {
    pub schema: u32,
    pub channel: String,
    pub version: String,
    #[serde(default)]
    pub released_at: String,
    #[serde(default)]
    pub needs_reinstall: bool,
    #[serde(default)]
    pub updater_min: String,
    #[serde(default)]
    pub notes_ko: String,
    pub artifacts: BTreeMap<String, PlatformFiles>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct PlatformFiles {
    pub bridge: Artifact,
    pub updater: Artifact,
    /// 업데이터 판(없으면 목록 판과 같다)
    #[serde(default)]
    pub updater_version: Option<String>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Artifact {
    pub file: String,
    pub sha256: String,
    pub size: u64,
}

impl Artifact {
    /// 파일 이름은 같은 릴리스 안의 이름만 — 경로 · 상위 폴더 · 다른 주소는 받지 않는다
    pub fn check_name(&self) -> Result<(), Fail> {
        let f = &self.file;
        let ok = !f.is_empty()
            && f.len() <= 200
            && f.chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
            && !f.starts_with('.');
        if ok {
            Ok(())
        } else {
            Err(Fail::new(
                Reason::BadManifest,
                format!("목록의 파일 이름이 허용 꼴이 아니에요: {f:?}"),
            ))
        }
    }
}

/// 이 컴퓨터의 플랫폼 이름(목록 artifacts 의 열쇠)
pub fn platform_key() -> String {
    // macos-aarch64 · macos-x86_64 · windows-x86_64
    format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH)
}

impl Manifest {
    pub fn parse(bytes: &[u8]) -> Result<Self, Fail> {
        let v: serde_json::Value = serde_json::from_slice(bytes).map_err(|e| {
            Fail::new(
                Reason::BadManifest,
                format!("목록 파일을 읽지 못했어요: {e}"),
            )
        })?;
        // 모르는 schema 는 본문을 더 읽기 전에 거른다(꼴이 달라도 이유를 바르게 남긴다)
        let schema = v
            .get("schema")
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(0);
        if schema != u64::from(SCHEMA) {
            return Err(Fail::new(
                Reason::SchemaUnknown,
                format!("모르는 목록 schema {schema} (이 업데이터는 {SCHEMA})"),
            ));
        }
        serde_json::from_value(v)
            .map_err(|e| Fail::new(Reason::BadManifest, format!("목록 파일 꼴이 틀려요: {e}")))
    }

    pub fn semver(&self) -> Result<Version, Fail> {
        crate::version::parse(&self.version).ok_or_else(|| {
            Fail::new(
                Reason::BadManifest,
                format!("목록의 판 글자를 읽지 못했어요: {}", self.version),
            )
        })
    }

    /// 서명의 「믿을 수 있는 주석」이 이것과 같아야 한다
    pub fn expected_comment(&self) -> String {
        format!("pes-bridge {} {}", self.version, self.channel)
    }

    pub fn for_platform(&self, key: &str) -> Result<&PlatformFiles, Fail> {
        let p = self.artifacts.get(key).ok_or_else(|| {
            Fail::new(
                Reason::NoPlatform,
                format!("목록에 이 컴퓨터({key}) 파일이 없어요"),
            )
        })?;
        p.bridge.check_name()?;
        p.updater.check_name()?;
        Ok(p)
    }

    /// 업데이터 판(목록에 따로 없으면 릴리스 판)
    pub fn updater_version<'a>(&'a self, p: &'a PlatformFiles) -> &'a str {
        p.updater_version.as_deref().unwrap_or(&self.version)
    }
}
