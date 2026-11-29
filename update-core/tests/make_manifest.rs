//! scripts/make-manifest.sh 시험(릴리스 차례 U6) — 스크립트가 만든 manifest.json 을 업데이터와 같은 해석기(Manifest)로 읽는다.
//! 스크립트는 POSIX sh(맥 · 리눅스에서 사람이 돌림)라 유닉스에서만 돈다 — Windows 러너에는 sh 가 늘 있지 않다.
#![cfg(unix)]

use pes_update_core::manifest::Manifest;
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

type TestResult = Result<(), Box<dyn std::error::Error>>;

const PLATFORMS: [(&str, &str); 3] = [
    ("macos-aarch64", ""),
    ("macos-x86_64", ""),
    ("windows-x86_64", ".exe"),
];

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..")
}

/// 저장소의 브리지 판(bridge/Cargo.toml) — 스크립트는 이 판과 다른 판을 받지 않는다
fn cargo_version() -> Result<String, Box<dyn std::error::Error>> {
    let text = std::fs::read_to_string(repo().join("bridge/Cargo.toml"))?;
    text.lines()
        .find_map(|l| {
            l.strip_prefix("version = \"")
                .and_then(|r| r.strip_suffix('"'))
        })
        .map(str::to_string)
        .ok_or_else(|| "bridge/Cargo.toml 에 version 줄이 없어요".into())
}

/// gh run download 가 만드는 꼴: <폴더>/pes-bridge-<플랫폼>/pes-bridge[.exe] · pes-bridge-update[.exe]
fn fake_artifacts(dir: &Path) -> std::io::Result<()> {
    for (plat, exe) in PLATFORMS {
        let d = dir.join(format!("pes-bridge-{plat}"));
        std::fs::create_dir_all(&d)?;
        std::fs::write(d.join(format!("pes-bridge{exe}")), format!("bridge {plat}"))?;
        std::fs::write(
            d.join(format!("pes-bridge-update{exe}")),
            format!("updater {plat}!"),
        )?;
    }
    Ok(())
}

fn run(args: &[&str], home: &Path, env: &[(&str, &str)]) -> std::io::Result<Output> {
    let mut c = Command::new("sh");
    c.arg(repo().join("scripts/make-manifest.sh"))
        .args(args)
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .env("HOME", home);
    for (k, v) in env {
        c.env(k, v);
    }
    c.output()
}

fn args_for<'a>(ver: &'a str, art: &'a Path, out: &'a Path) -> Result<[&'a str; 3], &'static str> {
    Ok([
        ver,
        art.to_str().ok_or("경로")?,
        out.to_str().ok_or("경로")?,
    ])
}

/// 멈춰야 하는 입력: 종료 코드 1, 표준 출력 비어 있음(반쪽 목록을 manifest.json 에 쓰지 않게), 이유에 `want`
fn assert_stops(o: &Output, want: &str) {
    let err = String::from_utf8_lossy(&o.stderr);
    assert_eq!(o.status.code(), Some(1), "멈춰야 해요: {err}");
    assert!(
        o.stdout.is_empty(),
        "멈출 때는 아무것도 출력하지 않아야 해요"
    );
    assert!(err.contains(want), "이유에 {want:?} 가 있어야 해요: {err}");
}

#[test]
fn stops_on_missing_files_and_names_them() -> TestResult {
    let tmp = tempfile::tempdir()?;
    let art = tmp.path().join("art");
    fake_artifacts(&art)?;
    std::fs::remove_file(art.join("pes-bridge-windows-x86_64/pes-bridge-update.exe"))?;
    std::fs::remove_dir_all(art.join("pes-bridge-macos-x86_64"))?;
    let out = tmp.path().join("upload");
    let ver = cargo_version()?;
    let o = run(&args_for(&ver, &art, &out)?, tmp.path(), &[])?;
    assert_stops(&o, "pes-bridge-windows-x86_64/pes-bridge-update.exe");
    assert_stops(&o, "pes-bridge-macos-x86_64/pes-bridge");
    assert!(!out.exists(), "빠진 파일이 있으면 아무것도 복사하지 않아요");
    Ok(())
}

#[test]
fn stops_on_empty_or_duplicated_files() -> TestResult {
    let tmp = tempfile::tempdir()?;
    let art = tmp.path().join("art");
    fake_artifacts(&art)?;
    std::fs::write(art.join("pes-bridge-macos-aarch64/pes-bridge"), "")?;
    let ver = cargo_version()?;
    let o = run(
        &args_for(&ver, &art, &tmp.path().join("u1"))?,
        tmp.path(),
        &[],
    )?;
    assert_stops(&o, "빈 파일");

    fake_artifacts(&art)?;
    std::fs::copy(
        art.join("pes-bridge-macos-x86_64/pes-bridge"),
        art.join("pes-bridge-macos-x86_64/pes-bridge-update"),
    )?;
    let o = run(
        &args_for(&ver, &art, &tmp.path().join("u2"))?,
        tmp.path(),
        &[],
    )?;
    assert_stops(&o, "같은 파일");
    Ok(())
}

#[test]
fn stops_on_bad_version_text() -> TestResult {
    let tmp = tempfile::tempdir()?;
    let art = tmp.path().join("art");
    fake_artifacts(&art)?;
    let out = tmp.path().join("upload");
    for bad in [
        "v0.1.0",
        "0.1",
        "0.1.0.1",
        "01.0.0",
        "0.1.0-rc1",
        "0.1.0 ",
        "",
        "2026.11.27",
        "0..1",
        "../0.1.0",
    ] {
        let o = run(&args_for(bad, &art, &out)?, tmp.path(), &[])?;
        assert_stops(&o, "판 꼴이 틀려요");
    }
    // 꼴은 맞아도 Cargo.toml 의 판과 다르면 멈춘다(꼬리표와 다른 커밋으로 만든 실수)
    let o = run(&args_for("99.0.0", &art, &out)?, tmp.path(), &[])?;
    assert_stops(&o, "Cargo.toml");
    assert!(!out.exists());
    Ok(())
}

#[test]
fn usage_error_exits_2() -> TestResult {
    let tmp = tempfile::tempdir()?;
    let o = run(&["0.1.0"], tmp.path(), &[])?;
    assert_eq!(o.status.code(), Some(2));
    assert!(o.stdout.is_empty());
    Ok(())
}

#[test]
fn optional_fields_from_env() -> TestResult {
    let tmp = tempfile::tempdir()?;
    let art = tmp.path().join("art");
    fake_artifacts(&art)?;
    let ver = cargo_version()?;
    let notes = r#"고침 "따옴표" 와 \ 역빗금"#;
    let o = run(
        &args_for(&ver, &art, &tmp.path().join("u"))?,
        tmp.path(),
        &[
            ("PES_NOTES_KO", notes),
            ("PES_UPDATER_MIN", "0.0.9"),
            ("PES_NEEDS_REINSTALL", "1"),
        ],
    )?;
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let m = Manifest::parse(&o.stdout)?;
    assert_eq!(m.notes_ko, notes);
    assert_eq!(m.updater_min, "0.0.9");
    assert!(m.needs_reinstall);

    for (k, v, want) in [
        ("PES_NOTES_KO", "두\n줄", "한 줄"),
        ("PES_UPDATER_MIN", "v1", "PES_UPDATER_MIN"),
        ("PES_NEEDS_REINSTALL", "yes", "PES_NEEDS_REINSTALL"),
    ] {
        let o = run(
            &args_for(&ver, &art, &tmp.path().join("u"))?,
            tmp.path(),
            &[(k, v)],
        )?;
        assert_stops(&o, want);
    }
    Ok(())
}

/// 설치기가 읽는 칸과 맞는지 — install.sh 는 /usr/bin/plutil -extract artifacts.<PLAT>.<kind>.{file,sha256,size} raw 로 읽는다(64~69행)
#[cfg(target_os = "macos")]
#[test]
fn install_sh_plutil_reads_every_field() -> TestResult {
    let tmp = tempfile::tempdir()?;
    let art = tmp.path().join("art");
    fake_artifacts(&art)?;
    let ver = cargo_version()?;
    let o = run(
        &args_for(&ver, &art, &tmp.path().join("u"))?,
        tmp.path(),
        &[],
    )?;
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let mf = tmp.path().join("manifest.json");
    std::fs::write(&mf, &o.stdout)?;
    let m = Manifest::parse(&o.stdout)?;
    let install = std::fs::read_to_string(repo().join("install.sh"))?;
    for plat in ["macos-aarch64", "macos-x86_64"] {
        assert!(
            install.contains(&format!("PLAT={plat}")),
            "install.sh 가 {plat} 를 읽어야 해요"
        );
        let p = m.for_platform(plat)?;
        for (kind, a) in [("bridge", &p.bridge), ("updater", &p.updater)] {
            for (field, want) in [
                ("file", a.file.clone()),
                ("sha256", a.sha256.clone()),
                ("size", a.size.to_string()),
            ] {
                let got = Command::new("/usr/bin/plutil")
                    .args([
                        "-extract",
                        &format!("artifacts.{plat}.{kind}.{field}"),
                        "raw",
                        "-o",
                        "-",
                    ])
                    .arg(&mf)
                    .output()?;
                assert!(
                    got.status.success(),
                    "plutil 이 {plat}.{kind}.{field} 를 읽지 못함"
                );
                assert_eq!(String::from_utf8_lossy(&got.stdout).trim(), want);
            }
            assert!(!a.file.contains('/'), "install.sh 는 / 든 이름을 거절해요");
        }
    }
    Ok(())
}

/// install.ps1 은 $man.artifacts."windows-x86_64".bridge/updater 의 file · sha256 · size 를 읽는다(97~106행),
/// 업데이터는 platform_key()(OS-ARCH) 열쇠로 찾는다(flow.rs for_platform)
#[test]
fn keys_match_install_ps1_and_updater_platform_key() -> TestResult {
    let ps1 = std::fs::read_to_string(repo().join("install.ps1"))?;
    assert!(ps1.contains(r#"$plat = "windows-x86_64""#));
    for f in ["$a.file", "$a.sha256", "$man.artifacts.$plat.($k.kind)"] {
        assert!(ps1.contains(f), "install.ps1 이 {f} 를 읽어야 해요");
    }
    let tmp = tempfile::tempdir()?;
    let art = tmp.path().join("art");
    fake_artifacts(&art)?;
    let o = run(
        &args_for(&cargo_version()?, &art, &tmp.path().join("u"))?,
        tmp.path(),
        &[],
    )?;
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let m = Manifest::parse(&o.stdout)?;
    let w = m.for_platform("windows-x86_64")?;
    assert!(w.bridge.file.ends_with(".exe") && w.updater.file.ends_with(".exe"));
    if cfg!(target_os = "macos") {
        assert!(
            m.for_platform(&pes_update_core::manifest::platform_key())
                .is_ok()
        );
    }
    Ok(())
}

fn sha256_hex(b: &[u8]) -> String {
    hex::encode(Sha256::digest(b))
}

#[test]
fn makes_manifest_the_updater_reads_and_copies_renamed_files() -> TestResult {
    let tmp = tempfile::tempdir()?;
    let home = tmp.path().join("home");
    std::fs::create_dir_all(&home)?;
    let art = tmp.path().join("art");
    fake_artifacts(&art)?;
    let out = tmp.path().join("upload");
    let ver = cargo_version()?;
    let o = run(
        &[
            &ver,
            art.to_str().ok_or("경로")?,
            out.to_str().ok_or("경로")?,
        ],
        &home,
        &[],
    )?;
    assert!(
        o.status.success(),
        "실패: {}",
        String::from_utf8_lossy(&o.stderr)
    );

    let m = Manifest::parse(&o.stdout)?;
    assert_eq!(m.schema, 1);
    assert_eq!(m.channel, "stable");
    assert_eq!(m.version, ver);
    assert!(m.semver().is_ok());
    assert_eq!(m.expected_comment(), format!("pes-bridge {ver} stable"));
    assert!(!m.needs_reinstall);
    assert_eq!(m.updater_min, "");
    assert_eq!(m.artifacts.len(), 3);
    // released_at 은 UTC 「2026-12-10T03:00:00Z」 꼴
    assert_eq!(m.released_at.len(), 20);
    assert!(m.released_at.ends_with('Z') && m.released_at.contains('T'));

    for (plat, exe) in PLATFORMS {
        let p = m.for_platform(plat)?; // 파일 이름 꼴(check_name)도 여기서 본다
        assert_eq!(m.updater_version(p), ver);
        assert_eq!(p.bridge.file, format!("pes-bridge-{ver}-{plat}{exe}"));
        assert_eq!(
            p.updater.file,
            format!("pes-bridge-update-{ver}-{plat}{exe}")
        );
        for (a, orig) in [
            (&p.bridge, format!("bridge {plat}")),
            (&p.updater, format!("updater {plat}!")),
        ] {
            let copied = std::fs::read(out.join(&a.file))?;
            assert_eq!(copied, orig.as_bytes(), "복사본 내용이 원본과 같아야 해요");
            assert_eq!(a.size, orig.len() as u64);
            assert_eq!(a.sha256, sha256_hex(orig.as_bytes()));
        }
    }
    Ok(())
}

#[test]
fn sha256_matches_known_value() -> TestResult {
    // 독립된 기준값: SHA-256("abc") (FIPS 180-2 예)
    let tmp = tempfile::tempdir()?;
    let art = tmp.path().join("art");
    fake_artifacts(&art)?;
    std::fs::write(art.join("pes-bridge-macos-aarch64/pes-bridge"), "abc")?;
    let out = tmp.path().join("upload");
    let o = run(
        &[
            &cargo_version()?,
            art.to_str().ok_or("경로")?,
            out.to_str().ok_or("경로")?,
        ],
        tmp.path(),
        &[],
    )?;
    assert!(
        o.status.success(),
        "실패: {}",
        String::from_utf8_lossy(&o.stderr)
    );
    let m = Manifest::parse(&o.stdout)?;
    let p = m.for_platform("macos-aarch64")?;
    assert_eq!(
        p.bridge.sha256,
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
    assert_eq!(p.bridge.size, 3);
    Ok(())
}
