//! scripts/sign-manifest.sh 시험 — 진짜 minisign · 진짜 키 없이. 키 파일은 빈 자리 글(키가 아님)이고,
//! minisign 은 시험 임시 폴더의 가짜 sh 스크립트(받은 인자를 적고, 서명 파일 꼴만 흉내)다.
//! 스크립트가 POSIX sh 라 유닉스에서만 돈다.
#![cfg(unix)]

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

type TestResult = Result<(), Box<dyn std::error::Error>>;

const PUB_B64: &str = "RWQfakeTestPublicKeyNotRealAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..")
}

/// 가짜 minisign: -S 는 -x 파일에 「trusted comment: <-t>」 를 쓰고, -V 는 FAKE_VERIFY_FAIL 이 있으면 실패
const FAKE_MINISIGN: &str = r#"#!/bin/sh
echo "$*" >> "$FAKE_LOG"
mode=""; x=""; t=""
while [ "$#" -gt 0 ]; do
  case "$1" in
    -S) mode=S ;;
    -V) mode=V ;;
    -x) shift; x=$1 ;;
    -t) shift; t=$1 ;;
  esac
  shift
done
if [ "$mode" = S ]; then
  printf 'untrusted comment: fake\nFAKESIG\ntrusted comment: %s\nFAKEGLOBAL\n' "$t" > "$x"
  exit 0
fi
[ -z "${FAKE_VERIFY_FAIL:-}" ] || exit 1
[ -f "$x" ]
"#;

struct Env {
    tmp: tempfile::TempDir,
}

impl Env {
    fn new() -> Result<Self, Box<dyn std::error::Error>> {
        let tmp = tempfile::tempdir()?;
        let p = tmp.path();
        std::fs::create_dir_all(p.join("home"))?;
        std::fs::create_dir_all(p.join("bin"))?;
        std::fs::create_dir_all(p.join("keys"))?;
        std::fs::write(p.join("bin/minisign"), FAKE_MINISIGN)?;
        Command::new("chmod")
            .arg("755")
            .arg(p.join("bin/minisign"))
            .status()?;
        // 키 자리 글 — 진짜 키가 아니고, 스크립트는 이 파일을 열지 않고 경로만 minisign 에 넘긴다
        std::fs::write(p.join("keys/pes-bridge.key"), "placeholder\n")?;
        std::fs::write(
            p.join("keys/pes-bridge.pub"),
            format!("untrusted comment: fake public key\n{PUB_B64}\n"),
        )?;
        std::fs::write(
            p.join("trust.rs"),
            format!("pub const PRODUCTION_KEYS: &[&str] = &[\"RWQother\", \"{PUB_B64}\"];\n"),
        )?;
        std::fs::write(
            p.join("manifest.json"),
            "{\n  \"schema\": 1,\n  \"channel\": \"stable\",\n  \"version\": \"0.1.0\",\n  \"artifacts\": {}\n}\n",
        )?;
        Ok(Self { tmp })
    }
    fn p(&self, s: &str) -> PathBuf {
        self.tmp.path().join(s)
    }
    fn run(
        &self,
        args: &[&Path],
        with_minisign: bool,
        env: &[(&str, &str)],
    ) -> std::io::Result<Output> {
        let path = if with_minisign {
            format!("{}:/usr/bin:/bin", self.p("bin").display())
        } else {
            "/usr/bin:/bin".to_string()
        };
        let mut c = Command::new("sh");
        c.arg(repo().join("scripts/sign-manifest.sh"))
            .args(args)
            .env_clear()
            .env("PATH", path)
            .env("HOME", self.p("home"))
            .env("FAKE_LOG", self.p("log"))
            .env("PES_SIGN_TRUST_FILE", self.p("trust.rs"));
        for (k, v) in env {
            c.env(k, v);
        }
        c.output()
    }
    fn default_args(&self) -> [PathBuf; 3] {
        [
            self.p("keys/pes-bridge.key"),
            self.p("keys/pes-bridge.pub"),
            self.p("manifest.json"),
        ]
    }
}

fn refs(a: &[PathBuf]) -> Vec<&Path> {
    a.iter().map(PathBuf::as_path).collect()
}

fn assert_stops(o: &Output, want: &str) {
    let err = String::from_utf8_lossy(&o.stderr);
    assert_eq!(o.status.code(), Some(1), "멈춰야 해요: {err}");
    assert!(err.contains(want), "이유에 {want:?} 가 있어야 해요: {err}");
}

#[test]
fn signs_with_trusted_comment_and_verifies() -> TestResult {
    let e = Env::new()?;
    let a = e.default_args();
    let o = e.run(&refs(&a), true, &[])?;
    assert!(
        o.status.success(),
        "실패: {}",
        String::from_utf8_lossy(&o.stderr)
    );
    let sig = std::fs::read_to_string(e.p("manifest.json.minisig"))?;
    assert_eq!(
        sig.lines().nth(2),
        Some("trusted comment: pes-bridge 0.1.0 stable")
    );
    let log = std::fs::read_to_string(e.p("log"))?;
    let mut lines = log.lines();
    let s = lines.next().ok_or("서명 호출 없음")?;
    assert!(
        s.starts_with("-S -s ")
            && s.contains("pes-bridge.key")
            && s.contains("-t pes-bridge 0.1.0 stable"),
        "{s}"
    );
    let v = lines.next().ok_or("확인 호출 없음")?;
    assert!(
        v.starts_with("-V -p ") && v.contains("pes-bridge.pub"),
        "{v}"
    );
    Ok(())
}

#[test]
fn stops_without_minisign() -> TestResult {
    let e = Env::new()?;
    let a = e.default_args();
    let o = e.run(&refs(&a), false, &[])?;
    assert_stops(&o, "brew install minisign");
    assert!(!e.p("manifest.json.minisig").exists());
    Ok(())
}

#[test]
fn refuses_secret_key_inside_this_repo_or_any_git_tree() -> TestResult {
    let e = Env::new()?;
    // 저장소 안 경로(파일은 만들지 않는다 — 경로만으로 거절해야 한다)
    let inside = repo().join("scripts/pes-bridge.key");
    let a = [inside, e.p("keys/pes-bridge.pub"), e.p("manifest.json")];
    let o = e.run(&refs(&a), true, &[])?;
    assert_stops(&o, "저장소");
    // 다른 git 작업 폴더 안
    let g = e.p("other-repo");
    std::fs::create_dir_all(&g)?;
    Command::new("git")
        .args(["init", "-q"])
        .current_dir(&g)
        .env("HOME", e.p("home"))
        .status()?;
    std::fs::write(g.join("k.key"), "placeholder\n")?;
    let a = [
        g.join("k.key"),
        e.p("keys/pes-bridge.pub"),
        e.p("manifest.json"),
    ];
    let o = e.run(&refs(&a), true, &[])?;
    assert_stops(&o, "git");
    assert!(!e.p("log").exists(), "거절하면 minisign 을 부르지 않아요");
    Ok(())
}

#[test]
fn refuses_public_key_not_in_production_keys() -> TestResult {
    let e = Env::new()?;
    std::fs::write(
        e.p("trust.rs"),
        "pub const PRODUCTION_KEYS: &[&str] = &[];\n",
    )?;
    let a = e.default_args();
    let o = e.run(&refs(&a), true, &[])?;
    assert_stops(&o, "PRODUCTION_KEYS");
    assert!(!e.p("log").exists());
    Ok(())
}

#[test]
fn failed_verify_removes_signature() -> TestResult {
    let e = Env::new()?;
    let a = e.default_args();
    let o = e.run(&refs(&a), true, &[("FAKE_VERIFY_FAIL", "1")])?;
    assert_stops(&o, "확인");
    assert!(
        !e.p("manifest.json.minisig").exists(),
        "확인에 실패한 서명은 남기지 않아요"
    );
    Ok(())
}

#[test]
fn stops_on_manifest_without_stable_channel() -> TestResult {
    let e = Env::new()?;
    std::fs::write(
        e.p("manifest.json"),
        "{\n  \"schema\": 1,\n  \"channel\": \"beta\",\n  \"version\": \"0.1.0\"\n}\n",
    )?;
    let a = e.default_args();
    let o = e.run(&refs(&a), true, &[])?;
    assert_stops(&o, "stable");
    Ok(())
}

#[test]
fn public_key_only_counts_inside_production_keys_array() -> TestResult {
    let e = Env::new()?;
    // 키 글자가 주석 · 다른 상수에만 있고 PRODUCTION_KEYS 배열은 비어 있음 → 거절
    std::fs::write(
        e.p("trust.rs"),
        format!(
            "/// 예: &[\"{PUB_B64}\"]\npub const PRODUCTION_KEYS: &[&str] = &[];\nconst OTHER: &str = \"{PUB_B64}\";\n"
        ),
    )?;
    let a = e.default_args();
    let o = e.run(&refs(&a), true, &[])?;
    assert_stops(&o, "PRODUCTION_KEYS");
    assert!(!e.p("log").exists());
    // 여러 줄 배열 안이면 받는다
    std::fs::write(
        e.p("trust.rs"),
        format!(
            "pub const PRODUCTION_KEYS: &[&str] = &[\n    \"RWQother\",\n    \"{PUB_B64}\",\n];\n"
        ),
    )?;
    let o = e.run(&refs(&a), true, &[])?;
    assert!(
        o.status.success(),
        "실패: {}",
        String::from_utf8_lossy(&o.stderr)
    );
    Ok(())
}

#[test]
fn refuses_secret_key_in_git_dir_or_behind_symlink() -> TestResult {
    let e = Env::new()?;
    let g = e.p("other-repo");
    std::fs::create_dir_all(&g)?;
    Command::new("git")
        .args(["init", "-q"])
        .current_dir(&g)
        .env("HOME", e.p("home"))
        .status()?;
    // .git 폴더 안(작업 폴더가 아니어도 저장소 안)
    let in_git = g.join(".git/k.key");
    std::fs::write(&in_git, "placeholder\n")?;
    let a = [
        in_git.clone(),
        e.p("keys/pes-bridge.pub"),
        e.p("manifest.json"),
    ];
    let o = e.run(&refs(&a), true, &[])?;
    assert_stops(&o, "git");
    // 저장소 밖의 심볼릭 링크가 저장소 안 파일을 가리킴
    let target = g.join("real.key");
    std::fs::write(&target, "placeholder\n")?;
    let link = e.p("keys/link.key");
    std::os::unix::fs::symlink(&target, &link)?;
    let a = [link, e.p("keys/pes-bridge.pub"), e.p("manifest.json")];
    let o = e.run(&refs(&a), true, &[])?;
    assert_stops(&o, "git");
    // 저장소 밖을 가리키는 링크는 된다
    let ok_link = e.p("keys/ok-link.key");
    std::os::unix::fs::symlink(e.p("keys/pes-bridge.key"), &ok_link)?;
    let a = [ok_link, e.p("keys/pes-bridge.pub"), e.p("manifest.json")];
    let o = e.run(&refs(&a), true, &[])?;
    assert!(
        o.status.success(),
        "실패: {}",
        String::from_utf8_lossy(&o.stderr)
    );
    Ok(())
}
