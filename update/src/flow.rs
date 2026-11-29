//! 업데이트 한 번(설계 5-1): 잠금 → 끝나지 않은 단계 정리 → 목록 · 서명 확인 → 받기 · 확인 → 미리 띄우기 → drain → 교체 → 건강 확인 → 성공 · 되돌리기.
use crate::service::Service;
use pes_update_core::control::{self, Client, DrainResult, RunState};
use pes_update_core::fetch::{Fetcher, Got, MANIFEST_MAX, SIG_MAX};
use pes_update_core::fsops::{copy_atomic, rename_retry, sha256_bytes, sha256_file, write_atomic};
use pes_update_core::layout::Layout;
use pes_update_core::log::Log;
use pes_update_core::manifest::platform_key;
use pes_update_core::proc::{kill, pid_alive, run_capture};
use pes_update_core::reason::{Fail, Reason, io_reason};
use pes_update_core::state::{BadVersions, Event, Phase, UpdateState};
use pes_update_core::trust::Trust;
use pes_update_core::version;
use std::time::{Duration, Instant};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
const TRIAL: Duration = Duration::from_secs(30);
const DAY: u64 = 24 * 3600;

pub struct Cfg {
    pub layout: Layout,
    pub url: String,
    pub ready: Duration,
    pub stable: Duration,
    pub service: Service,
    pub pes_base: String,
    /// 브리지가 /control/exit 뒤 스스로 끝나기를 기다리는 시간(그다음 강제로 끝냄)
    pub stop: Duration,
}

fn secs_env(name: &str, default: u64) -> Duration {
    Duration::from_secs(
        std::env::var(name)
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(default),
    )
}

impl Cfg {
    pub fn from_env() -> Result<Self, Fail> {
        let layout = Layout::from_env().ok_or_else(|| {
            Fail::new(Reason::Perm, "홈 폴더를 찾지 못했어요(HOME 이 비어 있어요)")
        })?;
        Ok(Self {
            layout,
            url: std::env::var("PES_UPDATE_URL")
                .ok()
                .filter(|v| !v.is_empty())
                .unwrap_or_else(|| pes_update_core::fetch::DEFAULT_URL.to_string()),
            ready: secs_env("PES_UPDATE_READY_SEC", 60),
            stable: secs_env("PES_UPDATE_STABLE_SEC", 180),
            service: Service::from_env(),
            pes_base: std::env::var("PES_BASE")
                .unwrap_or_else(|_| "https://pes.seliq.kr".to_string()),
            // 시험 값은 debug 빌드만 읽는다
            stop: if cfg!(debug_assertions) {
                secs_env("PES_UPDATE_STOP_SEC", 30)
            } else {
                Duration::from_secs(30)
            },
        })
    }
}

/// 한 번 돈 결과. result: ok(설치함) · skip(할 일 없음 · 정상 상황) · wait(바쁨 등 나중에) · fail(설치 안 함 · 되돌림)
pub struct Outcome {
    pub result: &'static str,
    pub reason: Option<Reason>,
    pub detail: String,
    /// 깐 새 판도 PES 가 낮다고 했다 — 같은 실행에서 더 새 판을 한 번 더 찾는다
    look_newer: bool,
}

impl Outcome {
    fn ok(detail: impl Into<String>) -> Self {
        Self {
            result: "ok",
            reason: None,
            detail: detail.into(),
            look_newer: false,
        }
    }
    fn skip(r: Reason, detail: impl Into<String>) -> Self {
        Self {
            result: "skip",
            reason: Some(r),
            detail: detail.into(),
            look_newer: false,
        }
    }
    fn wait(r: Reason, detail: impl Into<String>) -> Self {
        Self {
            result: "wait",
            reason: Some(r),
            detail: detail.into(),
            look_newer: false,
        }
    }
    fn fail(f: Fail) -> Self {
        Self {
            result: "fail",
            reason: Some(f.reason),
            detail: f.detail,
            look_newer: false,
        }
    }
    pub fn exit_code(&self) -> u8 {
        match self.result {
            "ok" | "skip" => 0,
            "wait" => 2,
            _ => 1,
        }
    }
}

/// 시험 빌드에서만: PES_UPDATE_TEST_CRASH_AT 단계에서 그 자리에서 끝낸다(U10 — 교체 도중 업데이터가 죽음)
fn crash_hook(phase: &str) {
    if pes_update_core::trust::TEST_BUILD
        && std::env::var("PES_UPDATE_TEST_CRASH_AT").as_deref() == Ok(phase)
    {
        eprintln!("[시험] {phase} 에서 업데이터를 끝냅니다");
        std::process::exit(9);
    }
}

struct Run<'a> {
    cfg: &'a Cfg,
    log: &'a Log,
    st: UpdateState,
    started: Instant,
}

fn ms(t: Instant) -> u64 {
    u64::try_from(t.elapsed().as_millis()).unwrap_or(u64::MAX)
}

impl Run<'_> {
    fn l(&self) -> &Layout {
        &self.cfg.layout
    }

    fn save(&mut self) {
        self.st.at = pes_update_core::now();
        self.st.run_id = self.log.run_id.to_string();
        if let Err(e) = self.st.save(self.l()) {
            self.log.write(
                "state",
                "fail",
                Some(io_reason(&e).code()),
                None,
                None,
                &format!("진행 기록을 쓰지 못했어요: {e}"),
                0,
            );
        }
    }

    fn set_phase(&mut self, p: Phase) {
        self.st.phase = p;
        self.save();
    }

    fn step(&self, step: &str, result: &str, reason: Option<Reason>, detail: &str) {
        self.log.write(
            step,
            result,
            reason.map(Reason::code),
            self.st.from.as_deref(),
            self.st.to.as_deref(),
            detail,
            self.started.elapsed().as_millis(),
        );
    }

    fn event(
        &mut self,
        kind: &str,
        reason: Option<Reason>,
        detail: &str,
        manifest_sha: Option<&str>,
    ) {
        let e = Event {
            at: pes_update_core::now(),
            kind: kind.to_string(),
            from: self.st.from.as_deref().map(str::to_string),
            to: self.st.to.as_deref().map(str::to_string),
            reason: reason.map(|r| r.code().to_string()),
            detail: detail.to_string(),
            manifest_sha256: manifest_sha.map(str::to_string),
            ms: ms(self.started),
        };
        self.st.push_event(e);
    }

    fn mark_bad(&self, ver: &str, r: Reason, detail: &str) {
        let mut b = BadVersions::load(self.l());
        b.add(ver, r.code(), detail);
        if let Err(e) = b.save(self.l()) {
            self.step(
                "state",
                "fail",
                Some(io_reason(&e)),
                &format!("되돌린 판 기록을 쓰지 못했어요: {e}"),
            );
        }
    }
}

/// 깔린 브리지 판(bin/pes-bridge --version)
async fn installed_version(l: &Layout) -> Option<String> {
    let o = run_capture(&l.bridge_bin(), &["--version"], TRIAL)
        .await
        .ok()?;
    o.ok.then(|| o.stdout.trim().to_string())
}

fn client(l: &Layout) -> Option<Client> {
    control::read_info(l).and_then(|i| Client::new(i).ok())
}

pub async fn run(cfg: &Cfg, log: &Log) -> Outcome {
    let l = &cfg.layout;
    let _lock = match pes_update_core::lock::try_lock(&l.lock_file()) {
        Ok(Some(g)) => g,
        Ok(None) => {
            log.write(
                "lock",
                "skip",
                Some(Reason::Locked.code()),
                None,
                None,
                "다른 업데이터나 브리지가 교체 중이에요 — 이번엔 끝내요",
                0,
            );
            return Outcome::skip(Reason::Locked, "다른 업데이터나 브리지가 교체 중");
        }
        Err(e) => {
            let f = Fail::new(io_reason(&e), format!("잠금 파일을 열지 못했어요: {e}"));
            log.write(
                "lock",
                "fail",
                Some(f.reason.code()),
                None,
                None,
                &f.detail,
                0,
            );
            return Outcome::fail(f);
        }
    };
    let mut r = Run {
        cfg,
        log,
        st: UpdateState::load(l),
        started: Instant::now(),
    };
    let recovered = if r.st.phase.unfinished() {
        recover(&mut r).await
    } else {
        None
    };
    let o = match recovered {
        Some(o) => o,
        None => check_once(&mut r).await,
    };
    if !o.look_newer {
        return o;
    }
    // 깐 판도 PES 가 낮다고 한다 — 다음 30분을 기다리지 않고 더 새 판을 한 번 더 찾는다. 새 판이 없으면(skip) 앞 결과(설치함)를 돌려준다
    r.step(
        "check",
        "ok",
        None,
        "PES 가 깐 판도 낮다고 해요 — 더 새 판이 있는지 바로 다시 확인해요",
    );
    let again = check_once(&mut r).await;
    // 더 새 판을 깔았으면 그 결과. 없거나(skip) 다시 확인이 실패 · 기다림이면 앞의 설치 결과를 돌려준다 —
    // 다시 확인의 실패는 그 단계(check fail …)로 이미 따로 기록했다(브리지 재검수 4 · C)
    if again.result == "ok" {
        again
    } else {
        if again.result != "skip" {
            r.step(
                "check",
                "note",
                again.reason,
                "더 새 판 찾기는 실패했지만 깐 판은 그대로 둬요 — 다음 확인 때 다시 찾아요",
            );
        }
        o
    }
}

async fn check_once(r: &mut Run<'_>) -> Outcome {
    match check(r).await {
        Ok(o) => o,
        Err(f) => {
            r.step("check", "fail", Some(f.reason), &f.detail);
            Outcome::fail(f)
        }
    }
}

/// 목록 받기 — ETag 가 같으면(304) 저장해 둔 목록을 다시 확인해 쓴다
async fn fetch_manifest(
    r: &Run<'_>,
    f: &Fetcher,
) -> Result<(Vec<u8>, String, Option<String>, reqwest::Url), Fail> {
    let cfg = r.cfg;
    let l = &cfg.layout;
    let etag = std::fs::read_to_string(l.etag_file()).ok();
    let have_cache = l.manifest_cache().is_file() && l.manifest_sig_cache().is_file();
    // latest 를 한 번만 따라가 실제 릴리스 주소를 정한다(13) — 서명 · 실행 파일도 이 릴리스에서
    let release = f.resolve_release().await?;
    let got = f
        .get_small(
            &release,
            MANIFEST_MAX,
            etag.as_deref().filter(|_| have_cache),
        )
        .await?;
    match got {
        Got::NotModified => {
            let m = std::fs::read(l.manifest_cache())
                .map_err(|e| Fail::new(Reason::Net, format!("저장한 목록을 읽지 못했어요: {e}")))?;
            let s = std::fs::read_to_string(l.manifest_sig_cache())
                .map_err(|e| Fail::new(Reason::Net, format!("저장한 서명을 읽지 못했어요: {e}")))?;
            Ok((m, s, etag, release))
        }
        Got::Body(m, tag) => {
            let su = Fetcher::sibling_of(&release, "manifest.json.minisig")?;
            let s = match f.get_small(&su, SIG_MAX, None).await? {
                Got::Body(b, _) => String::from_utf8(b)
                    .map_err(|_| Fail::new(Reason::SigBad, "서명 파일이 글자가 아니에요"))?,
                Got::NotModified => {
                    return Err(Fail::new(Reason::Net, "서명 파일을 받지 못했어요(304)"));
                }
            };
            Ok((m, s, tag, release))
        }
    }
}

async fn check(r: &mut Run<'_>) -> Result<Outcome, Fail> {
    let cfg = r.cfg;
    let l = &cfg.layout;
    let trust = Trust::for_build()?;
    if trust.key_count() == 0 {
        // 운영 키를 아직 넣지 않은 빌드 — 어떤 목록도 믿을 수 없으니 받지도 않는다. 고장이 아니라 PES 사건은 남기지 않는다
        let d = "이 빌드에는 믿는 공개 키가 없어요(운영 키를 넣기 전) — 업데이트를 건너뛰어요";
        r.step("check", "skip", Some(Reason::NoTrustKeys), d);
        return Ok(Outcome::skip(Reason::NoTrustKeys, d));
    }
    let fetcher = Fetcher::new(&r.cfg.url)?;
    let (mbytes, sig, etag, release) = fetch_manifest(r, &fetcher).await?;
    let msha = sha256_bytes(&mbytes);
    let verified = match trust.verify(&mbytes, &sig) {
        Ok(v) => v,
        Err(f) => {
            // 서명이 틀리면 설치하지 않는다. 받아 둔 것도 다시 쓰지 않는다(다음 확인에서 처음부터).
            let _ = std::fs::remove_dir_all(l.staging());
            let _ = std::fs::remove_file(l.etag_file());
            if matches!(
                f.reason,
                Reason::SigBad
                    | Reason::SigKeyUnknown
                    | Reason::SigCommentMismatch
                    | Reason::ChannelMismatch
            ) {
                r.event("sig_failed", Some(f.reason), &f.detail, Some(&msha));
                r.save();
            }
            r.step("verify", "fail", Some(f.reason), &f.detail);
            return Ok(Outcome::fail(f));
        }
    };
    // 서명을 확인한 것만 남긴다(브리지가 업데이터를 갱신할 때 서명을 다시 확인해 쓴다)
    let cache = write_atomic(&l.manifest_cache(), &mbytes, false)
        .and_then(|()| write_atomic(&l.manifest_sig_cache(), sig.as_bytes(), false))
        .and_then(|()| write_atomic(&l.manifest_url_cache(), release.as_str().as_bytes(), false));
    if let Err(e) = cache {
        r.step(
            "verify",
            "fail",
            Some(io_reason(&e)),
            &format!("확인한 목록을 저장하지 못했어요: {e}"),
        );
    } else if let Some(t) = etag {
        let _ = write_atomic(&l.etag_file(), t.as_bytes(), false);
    }
    let m = verified.manifest;
    let ver = m.semver()?;
    let to = m.version.to_string();
    r.step(
        "verify",
        "ok",
        None,
        &format!("서명 확인 — {}", verified.trusted_comment),
    );
    let p = m.for_platform(&platform_key())?;
    if !m.updater_min.is_empty()
        && let (Some(min), Some(me)) = (version::parse(&m.updater_min), version::parse(VERSION))
        && me < min
    {
        let d = format!(
            "업데이터 {VERSION} 가 목록이 요구하는 {min} 보다 낮아요 — 브리지가 업데이터부터 바꿔요"
        );
        r.step("check", "skip", Some(Reason::UpdaterTooOld), &d);
        return Ok(Outcome::skip(Reason::UpdaterTooOld, d));
    }
    let Some(inst) = installed_version(l).await else {
        let d =
            "bin/pes-bridge 가 없거나 --version 에 답하지 않아요 — 설치 명령을 다시 실행해 주세요";
        r.step("check", "skip", Some(Reason::NotInstalled), d);
        return Ok(Outcome::skip(Reason::NotInstalled, d));
    };
    if !version::is_newer(&ver, version::parse(&inst).as_ref()) {
        // 지난 판의 staging 은 치운다
        let _ = std::fs::remove_dir_all(l.staging());
        let d = format!("새 판 없음(깔린 판 {inst}, 목록 {to})");
        r.step("check", "skip", Some(Reason::NotNewer), &d);
        return Ok(Outcome::skip(Reason::NotNewer, d));
    }
    if BadVersions::load(l).contains(&to) {
        let d = format!("{to} 는 되돌린 판이라 다시 시도하지 않아요(더 새 판을 기다려요)");
        r.step("check", "skip", Some(Reason::BadVersion), &d);
        return Ok(Outcome::skip(Reason::BadVersion, d));
    }
    r.st.from = Some(inst.to_string());
    r.st.to = Some(to.to_string());
    if m.needs_reinstall {
        let d =
            format!("{to} 는 설치 명령을 다시 실행해야 깔려요(자동 업데이트로는 바꾸지 않아요)");
        let now = pes_update_core::now();
        if r.st
            .reinstall_noted_at
            .is_none_or(|t| now.saturating_sub(t) >= DAY)
        {
            r.st.reinstall_noted_at = Some(now);
            r.event(
                "needs_reinstall",
                Some(Reason::NeedsReinstall),
                &d,
                Some(&msha),
            );
            r.save();
        }
        r.step("check", "skip", Some(Reason::NeedsReinstall), &d);
        return Ok(Outcome::skip(Reason::NeedsReinstall, d));
    }

    // 3. 받기 · 크기 · SHA-256 (이미 확인된 staging 이 있으면 건너뜀)
    let staged = l.staged_bridge(&to);
    let reuse = sha256_file(&staged)
        .map(|(h, n)| n == p.bridge.size && h.eq_ignore_ascii_case(&p.bridge.sha256))
        .unwrap_or(false);
    if !reuse {
        let u = Fetcher::sibling_of(&release, &p.bridge.file)?;
        if let Err(f) = fetcher
            .download_checked(&u, &staged, p.bridge.size, &p.bridge.sha256)
            .await
        {
            r.st.download_failures += 1;
            if r.st.download_failures == 3 {
                r.event(
                    "download_failed",
                    Some(f.reason),
                    &format!("3번 이어 받지 못했어요 — {}", f.detail),
                    Some(&msha),
                );
            }
            r.save();
            r.step("download", "fail", Some(f.reason), &f.detail);
            return Ok(Outcome::fail(f));
        }
    }
    r.st.download_failures = 0;
    r.step(
        "download",
        "ok",
        None,
        if reuse {
            "받아 둔 파일을 다시 확인했어요"
        } else {
            "받고 크기 · SHA-256 확인"
        },
    );

    // 4. 미리 띄우기
    let trial = async {
        let o = run_capture(&staged, &["--version"], TRIAL)
            .await
            .map_err(|e| format!("--version 실행 실패: {e}"))?;
        if !o.ok || version::parse(&o.stdout).as_ref() != Some(&ver) {
            return Err(format!(
                "--version 이 「{}」 — 목록 판 {to} 와 달라요",
                o.stdout.trim()
            ));
        }
        let s = run_capture(&staged, &["--self-test"], TRIAL)
            .await
            .map_err(|e| format!("--self-test 실행 실패: {e}"))?;
        if !s.ok {
            return Err("--self-test 가 실패했어요".to_string());
        }
        Ok(())
    };
    if let Err(d) = trial.await {
        r.mark_bad(&to, Reason::TrialFailed, &d);
        let _ = std::fs::remove_dir_all(l.staged_dir(&to));
        r.step("stage", "fail", Some(Reason::TrialFailed), &d);
        return Ok(Outcome::fail(Fail::new(Reason::TrialFailed, d)));
    }
    r.set_phase(Phase::Staged);
    r.step(
        "stage",
        "ok",
        None,
        "미리 띄워 봤어요(--version · --self-test)",
    );
    Ok(swap(r, &msha).await)
}

/// 5~7. 쉬는지 묻고 바꾼 뒤 건강 확인
async fn swap(r: &mut Run<'_>, msha: &str) -> Outcome {
    let cfg = r.cfg;
    let l = &cfg.layout;
    let to = r.st.to.as_deref().unwrap_or_default().to_string();
    let cl = client(l);
    let mut old_pid = None;
    let mut prev_live = false;
    let mut prev_ready = true;
    let mut prev_linked = false;
    if let Some(c) = &cl {
        match c.health().await {
            Ok(h) => {
                old_pid = Some(h.pid);
                prev_live = h.live_connected;
                prev_ready = h.state == "ready";
                // 계정을 읽어 돌리고 있었다(PES 가 끊겨 알림에는 못 붙었어도) — 키가 죽어 일할 계정이 없던 것(unlinked)은 빼고
                prev_linked = h.live_connected || (h.accounts > 0 && h.state != "unlinked");
            }
            Err(_) if pid_alive(c.info.pid) => {
                // 켜져 있는데 답이 없으면 일하는 중일 수 있다 — 바꾸지 않는다
                let d = "브리지가 켜져 있는데 제어 창구가 답하지 않아요 — 이번엔 바꾸지 않아요";
                r.step("drain", "wait", Some(Reason::NoResponse), d);
                return Outcome::wait(Reason::NoResponse, d);
            }
            Err(_) => {}
        }
    }
    if old_pid.is_none() {
        let pids = running_without_control(l).await;
        if !pids.is_empty() {
            // 켜져 있는데 제어 창구가 없다(열지 못함 등) — 꺼진 것으로 보고 바꾸면 쉬는지 묻지도 않고 바꾸게 된다
            let d = format!(
                "브리지가 켜져 있는데(pid {pids:?}) 제어 창구가 없어요 — 쉬는지 물을 수 없어 이번엔 바꾸지 않아요"
            );
            r.step("drain", "wait", Some(Reason::NoResponse), &d);
            return Outcome::wait(Reason::NoResponse, d);
        }
    }
    if let (Some(c), Some(_)) = (&cl, old_pid) {
        r.set_phase(Phase::Draining);
        match c.drain(600).await {
            Ok(DrainResult::Ok) => {}
            Ok(DrainResult::Busy(n)) => {
                let now = pes_update_core::now();
                let since = *r.st.waiting_since.get_or_insert(now);
                r.st.phase = Phase::WaitingIdle;
                if now.saturating_sub(since) > DAY && !r.st.waiting_noted {
                    r.st.waiting_noted = true;
                    r.event(
                        "waiting_long",
                        Some(Reason::Busy),
                        "24시간 넘게 바빠서 새 판으로 바꾸지 못했어요",
                        Some(msha),
                    );
                }
                r.save();
                let d = format!("브리지가 일하는 중(바쁨 {n}) — 받아 두었고 쉬면 바꿔요");
                r.step("drain", "wait", Some(Reason::Busy), &d);
                return Outcome::wait(Reason::Busy, d);
            }
            Err(e) => {
                r.set_phase(Phase::Staged);
                let d = format!("drain 을 묻지 못했어요: {e}");
                r.step("drain", "wait", Some(Reason::NoResponse), &d);
                return Outcome::wait(Reason::NoResponse, d);
            }
        }
    }
    crash_hook("draining");
    r.st.old_pid = old_pid;
    r.st.prev_live = prev_live;
    r.st.prev_ready = prev_ready;
    r.st.prev_linked = prev_linked;
    r.st.waiting_since = None;
    r.st.waiting_noted = false;
    r.st.health_waits = 0;
    r.set_phase(Phase::Swapped);
    if let Err(SwapErr { pre, fail }) = replace_bridge(r, &to, cl.as_ref(), old_pid).await {
        r.step("swap", "fail", Some(fail.reason), &fail.detail);
        if !pre {
            // bin 이 새 판이거나 비었다 — 되돌리고 옛 판을 켠다
            return rollback(r, fail, msha).await;
        }
        // 교체 전 실패 — bin 은 옛 판 그대로. 되돌리기(prev 넣기)를 하지 않는다: prev 는 지난 업데이트의 더 오래된 판일 수 있다
        if let Some(c) = &cl {
            undrain(r, c).await;
        }
        if cfg!(windows) && old_pid.is_some() {
            // Windows 는 이름 바꾸기 전에 옛 판을 끝냈다 — 다시 켠다
            if let Err(e) = r.cfg.service.start(&l.bridge_bin()) {
                r.step("swap", "fail", Some(Reason::SwapFailed), &e);
            }
        }
        r.st.reason = Some(fail.reason.code().into());
        r.st.detail = Some(format!(
            "교체 전에 실패해 옛 판을 그대로 둬요 — {}",
            fail.detail
        ));
        r.set_phase(Phase::Failed);
        return Outcome::fail(fail);
    }
    crash_hook("swapped");
    if old_pid.is_none() {
        return installed_while_off(r, msha);
    }
    if let Err(e) = r.cfg.service.start(&l.bridge_bin()) {
        r.step("swap", "fail", Some(Reason::SwapFailed), &e);
    }
    r.set_phase(Phase::HealthWait);
    crash_hook("health_wait");
    finish(r, msha).await
}

/// prev 의 옛 판을 bin 으로 되살린다 — Windows 는 이름 바꾸기(돌고 있는 파일이 없을 때), 유닉스는 복사 후 이름 바꾸기(돌고 있는 새 판은 옛 파일을 계속 쓴다)
fn restore_prev(l: &Layout) -> std::io::Result<()> {
    if cfg!(windows) {
        rename_retry(&l.prev_bridge(), &l.bridge_bin())
    } else {
        copy_atomic(&l.prev_bridge(), &l.bridge_bin())
    }
}

/// drain 풀기 — 못 풀면 기록한다(브리지 쪽 drain 은 ttl 이 지나면 저절로 풀린다)
async fn undrain(r: &Run<'_>, c: &Client) {
    if let Err(e) = c.undrain().await {
        r.step("drain", "fail", Some(Reason::NoResponse), &format!("drain 을 풀지 못했어요 — {e:#} (브리지는 정한 시간이 지나면 저절로 다시 일을 받아요)"));
    }
}

/// 교체 실패 — pre: bin 은 그대로 옛 판(되돌리기를 돌리지 않는다)
struct SwapErr {
    pre: bool,
    fail: Fail,
}

/// 실행 파일 교체(설계 5-3). 유닉스: 옛 판 보관 → prev/version.txt → 이름 바꾸기 → 끝내기. Windows: prev/version.txt → 끝내기 → 이름 바꾸기 둘.
async fn replace_bridge(
    r: &mut Run<'_>,
    to: &str,
    cl: Option<&Client>,
    old_pid: Option<u32>,
) -> Result<(), SwapErr> {
    let cfg = r.cfg;
    let l = &cfg.layout;
    let bin = l.bridge_bin();
    let staged = l.staged_bridge(to);
    let from = r.st.from.as_deref().unwrap_or_default().to_string();
    let pre = |e: std::io::Error, what: &str| SwapErr {
        pre: true,
        fail: Fail::new(io_reason(&e), format!("{what}: {e}")),
    };
    if cfg!(windows) {
        // 옛 판이 끝나지 않으면 이름을 바꿀 수 없다 — 아무것도 바꾸지 않은 교체 전 실패
        stop_bridge(l, cl, old_pid, cfg.stop)
            .await
            .map_err(|d| SwapErr {
                pre: true,
                fail: Fail::new(Reason::SwapFailed, d),
            })?;
        // 판 기록은 prev 실행 파일과 짝이 맞을 때만 둔다(재검수 6): 지난 기록을 먼저 지우고 → 옮기고 → 새로 쓴다.
        // 옮기기가 실패하면 prev 는 지난 판인데 기록만 교체 전 판이 되는 일이 없다. 그 사이에 죽으면 기록이 없어 되돌리기는 prev 를 넣지 않는다(정리 단계는 bin 이 비면 prev 를 되살린다)
        match std::fs::remove_file(l.prev_version()) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(pre(e, "지난 prev/version.txt 를 지우지 못했어요")),
        }
        rename_retry(&bin, &l.prev_bridge())
            .map_err(|e| pre(e, "옛 판을 prev 로 옮기지 못했어요"))?;
        if let Err(e) = write_atomic(&l.prev_version(), from.as_bytes(), false) {
            return Err(match rename_retry(&l.prev_bridge(), &bin) {
                Ok(()) => pre(e, "prev/version.txt 를 쓰지 못했어요"),
                Err(e2) => SwapErr {
                    pre: false,
                    fail: Fail::new(
                        io_reason(&e),
                        format!(
                            "prev/version.txt 를 쓰지 못했고 옛 판도 bin 으로 되돌리지 못했어요: {e} · {e2}"
                        ),
                    ),
                },
            });
        }
        if let Err(e) = rename_retry(&staged, &bin) {
            // 옛 판을 bin 으로 되돌린다 — 되면 교체 전과 같다
            return Err(match rename_retry(&l.prev_bridge(), &bin) {
                Ok(()) => pre(e, "새 판을 넣지 못했어요"),
                Err(e2) => SwapErr {
                    pre: false,
                    fail: Fail::new(
                        io_reason(&e),
                        format!(
                            "새 판을 넣지 못했고 옛 판도 bin 으로 되돌리지 못했어요: {e} · {e2}"
                        ),
                    ),
                },
            });
        }
    } else {
        copy_atomic(&bin, &l.prev_bridge())
            .map_err(|e| pre(e, "옛 판을 prev 에 보관하지 못했어요"))?;
        write_atomic(&l.prev_version(), from.as_bytes(), false)
            .map_err(|e| pre(e, "prev/version.txt 를 쓰지 못했어요"))?;
        rename_retry(&staged, &bin).map_err(|e| pre(e, "새 판을 넣지 못했어요"))?;
        // 돌고 있는 옛 프로세스는 옛 파일을 그대로 쓴다 — 이제 끝내면 서비스 관리자가 새 판을 켠다
        if let Err(d) = stop_bridge(l, cl, old_pid, cfg.stop).await {
            // 옛 판이 계속 돈다 — bin 을 옛 판으로 되돌리면 교체 전과 같다(판 탓이 아니라 bad 로 적지 않는다)
            return Err(match restore_prev(l) {
                Ok(()) => SwapErr {
                    pre: true,
                    fail: Fail::new(Reason::SwapFailed, d),
                },
                Err(e) => SwapErr {
                    pre: false,
                    fail: Fail::new(
                        io_reason(&e),
                        format!("{d} · bin 을 옛 판으로 되돌리지도 못했어요: {e}"),
                    ),
                },
            });
        }
    }
    r.step("swap", "ok", None, "실행 파일을 바꿨어요(옛 판은 prev/)");
    Ok(())
}

/// 끄려는 pid 가 control.json 을 쓴 브리지 프로세스인가(실행 경로가 설치 폴더 bin/ · control.json 보다 먼저 켜짐)
async fn ours(l: &Layout, info: &control::ControlInfo, pid: u32) -> bool {
    let dir = l.bin();
    let at = info.started_at;
    // ps · PowerShell 을 부르는 막는 호출 — async 일꾼을 막지 않게 따로
    tokio::task::spawn_blocking(move || pes_update_core::proc::same_process(pid, &dir, at))
        .await
        .unwrap_or(false)
}

/// 제어 창구 없이 bin/pes-bridge 로 돌고 있는 프로세스
async fn running_without_control(l: &Layout) -> Vec<u32> {
    let exe = l.bridge_bin();
    tokio::task::spawn_blocking(move || pes_update_core::proc::running_exe(&exe))
        .await
        .unwrap_or_default()
}

/// 브리지를 끝낸다 — drain 중이면 /control/exit, limit 안에 안 끝나면 프로세스를 끝낸다(control.json 을 쓴 그 프로세스일 때만).
/// 끝내지 못하면 Err(까닭) — 말없이 넘어가지 않는다(재검수 4)
async fn stop_bridge(
    l: &Layout,
    cl: Option<&Client>,
    pid: Option<u32>,
    limit: Duration,
) -> Result<(), String> {
    let Some(pid) = pid else { return Ok(()) };
    let asked = match cl {
        Some(c) => c.exit().await.map_err(|e| format!("{e:#}")),
        None => Err("제어 창구 없음".to_string()),
    };
    let until = Instant::now() + limit;
    while Instant::now() < until {
        let gone = match cl {
            Some(c) => c.health().await.map(|h| h.pid != pid).unwrap_or(true),
            None => !pid_alive(pid),
        };
        if gone && !pid_alive(pid) {
            return Ok(());
        }
        tokio::time::sleep(Duration::from_millis(300)).await;
    }
    let why = match &asked {
        Ok(()) => format!("{}초 안에 끝나지 않았어요", limit.as_secs()),
        Err(e) => format!("끝내라고 하지 못했어요({e})"),
    };
    match cl {
        Some(c) if ours(l, &c.info, pid).await => kill(pid),
        _ => {
            return Err(format!(
                "옛 브리지(pid {pid})가 {why} — 이 설치(bin/)의 프로세스로 확인되지 않아 강제로 끄지 않았어요"
            ));
        }
    }
    let until = Instant::now() + Duration::from_secs(5);
    while Instant::now() < until {
        if !pid_alive(pid) {
            return Ok(());
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    Err(format!(
        "옛 브리지(pid {pid})가 {why} — 강제로 끝냈는데도 살아 있어요"
    ))
}

/// 지금 켜져 있는 브리지를 끝낸다(되돌리기 · 정리) — 답하면 drain + exit, 아니면 프로세스를 끝냄
/// 끝내지 못하면 Err(까닭) — 부르는 쪽이 기록한다
async fn stop_current(l: &Layout, limit: Duration) -> Result<(), String> {
    let Some(c) = client(l) else { return Ok(()) };
    let pid = c.info.pid;
    match c.health().await {
        Ok(h) => {
            // drain 을 못 걸면 /control/exit 가 거절된다 — 그때는 stop_bridge 가 기다린 뒤 강제로 끝낸다
            let _ = c.drain(60).await;
            stop_bridge(l, Some(&c), Some(h.pid), limit).await
        }
        Err(_) if pid_alive(pid) && ours(l, &c.info, pid).await => {
            kill(pid);
            Ok(())
        }
        Err(_) if pid_alive(pid) => Err(format!(
            "제어 창구가 답하지 않는 pid {pid} 가 이 설치의 프로세스로 확인되지 않아 끄지 않았어요"
        )),
        Err(_) => Ok(()),
    }
}

/// 교체 전 브리지가 꺼져 있었다 — 켜지 않고, 건강 확인 · bad 기록도 하지 않는다(새 판 탓인지 알 수 없다).
/// 다음에 브리지가 켜지면 새 판이 돈다.
fn installed_while_off(r: &mut Run<'_>, msha: &str) -> Outcome {
    let to = r.st.to.as_deref().unwrap_or_default().to_string();
    let _ = std::fs::remove_dir_all(r.l().staging());
    let note = " (교체 전 브리지가 꺼져 있어 켜지 않았고 건강 확인도 하지 않았어요)";
    r.event(
        "installed",
        None,
        &format!("새 판으로 바꿨어요{note}"),
        Some(msha),
    );
    r.st.reason = None;
    r.st.detail = Some(format!("{to} 설치{note}"));
    r.set_phase(Phase::Done);
    r.step("health", "skip", None, &format!("새 판 {to} 설치{note}"));
    Outcome::ok(format!("{to} 설치{note}"))
}

/// 7. 건강 확인 → 성공이면 done, 아니면 되돌리기
async fn finish(r: &mut Run<'_>, msha: &str) -> Outcome {
    let to = r.st.to.as_deref().unwrap_or_default().to_string();
    match health_check(r, &to, r.st.old_pid, r.st.prev_live, r.st.prev_linked).await {
        Err(Hold::Wait(reason, d)) => {
            // 판 탓이 아니다 — bad 로 적지 않고 되돌리지도 않는다. 새 판은 그대로 두고 다음 실행(정리 단계)이 마저 확인한다
            r.st.health_waits = r.st.health_waits.saturating_add(1);
            r.st.reason = Some(reason.code().into());
            r.st.detail = Some(d.to_string());
            r.set_phase(Phase::HealthWait);
            r.step("health", "wait", Some(reason), &d);
            Outcome::wait(reason, d)
        }
        Ok(Healthy { note, look_newer }) => {
            r.st.health_waits = 0;
            let cfg = r.cfg;
            let l = &cfg.layout;
            let _ = std::fs::remove_dir_all(l.staging());
            r.event(
                "installed",
                None,
                &format!("새 판으로 바꿨어요{note}"),
                Some(msha),
            );
            r.st.reason = None;
            r.st.detail = Some(format!("{to} 설치{note}"));
            r.set_phase(Phase::Done);
            let what = if look_newer {
                "설치"
            } else {
                "준비 · 안정 확인"
            };
            r.step("health", "ok", None, &format!("새 판 {to} {what}{note}"));
            let mut o = Outcome::ok(format!("{to} 설치{note}"));
            o.look_newer = look_newer;
            o
        }
        Err(Hold::Fail(f)) => {
            r.st.health_waits = 0;
            r.step("health", "fail", Some(f.reason), &f.detail);
            rollback(r, f, msha).await
        }
    }
}

/// 건강 확인이 성공하지 못한 까닭 — Wait: 판 탓이 아님(PES 가 끊김 등, 다시 기다림) · Fail: 판 탓(되돌림 · bad)
enum Hold {
    Wait(Reason, String),
    Fail(Fail),
}

impl From<Fail> for Hold {
    fn from(f: Fail) -> Self {
        Hold::Fail(f)
    }
}

/// 업데이터가 PES 에 닿는데 새 판만 「PES 에 닿지 않음」이라고 할 때 미뤄 주는 횟수(30분마다 돌면 약 1시간 반)
const OFFLINE_WAITS: u32 = 3;

/// 건강 확인을 통과함 — note: 기록에 덧붙일 말, look_newer: PES 가 이 판도 낮다고 해 곧바로 더 새 판을 찾아야 함
struct Healthy {
    note: String,
    look_newer: bool,
}

impl Healthy {
    fn plain(note: impl Into<String>) -> Self {
        Self {
            note: note.into(),
            look_newer: false,
        }
    }
}

/// 준비(ready 안에 새 pid · 판 · ready) → 안정(stable 동안 같은 pid 로 ready) → 연결(전에 붙어 있었으면 새 판도).
/// 교체 전 판이 준비됨이 아니었어도(prev_ready=false) 준비됨 확인을 건너뛰지 않는다(재검수 2). 준비되지 못했으면
/// 새 판이 알린 까닭으로 가린다(not_ready_verdict).
async fn health_check(
    r: &Run<'_>,
    to: &str,
    old_pid: Option<u32>,
    prev_live: bool,
    prev_linked: bool,
) -> Result<Healthy, Hold> {
    let pid = match wait_new_ready(r, to, old_pid).await? {
        Ok(pid) => pid,
        Err(last) => return not_ready_verdict(r, last, prev_live, prev_linked).await,
    };
    let live_seen = stay_ready(r, pid).await?;
    if prev_live && !live_seen {
        if pes_reachable(&r.cfg.pes_base).await {
            return Err(Fail::new(
                Reason::NoLive,
                "교체 전에는 알림에 붙어 있었는데 새 판은 붙지 않았어요",
            )
            .into());
        }
        return Ok(Healthy::plain(" (PES 에 닿지 않아 알림 연결은 확인 못 함)"));
    }
    Ok(Healthy::plain(String::new()))
}

/// 새 프로세스가 ready 안에 「준비됨」이 되기를 기다린다 — Ok(Ok(pid)) 준비됨, Ok(Err(마지막 상태)) 켜져 판도 맞는데 준비되지 못함
async fn wait_new_ready(
    r: &Run<'_>,
    to: &str,
    old_pid: Option<u32>,
) -> Result<Result<u32, RunState>, Hold> {
    let l = r.l();
    let want = version::parse(to);
    let ready_until = Instant::now() + r.cfg.ready;
    let mut last = None;
    loop {
        if let Some(c) = client(l)
            && Some(c.info.pid) != old_pid
            && let Ok(h) = c.health().await
            && h.pid == c.info.pid
        {
            if version::parse(&h.version) != want {
                return Err(Fail::new(
                    Reason::WrongVersion,
                    format!("새 프로세스의 판이 「{}」 — {to} 가 아니에요", h.version),
                )
                .into());
            }
            let s = h.run_state();
            if s == RunState::Ready {
                return Ok(Ok(h.pid));
            }
            last = Some(s);
        }
        if Instant::now() >= ready_until {
            return match last {
                Some(s) => Ok(Err(s)),
                None => Err(Fail::new(
                    Reason::NotReady,
                    format!(
                        "새 판이 제어 창구를 열지 않았어요(켜지지 않았거나 바로 죽음) — {}초",
                        r.cfg.ready.as_secs()
                    ),
                )
                .into()),
            };
        }
        tokio::time::sleep(Duration::from_millis(300)).await;
    }
}

/// 새 판은 켜져 판도 맞는데 준비되지 못했다 — 알린 까닭으로 판 탓인지 가린다(재검수 1 · 2, 브리지 재검수 3).
/// - blocked(사람이 PES 에서 막음): 판 탓 아님, 제한 없이 기다림(Hold::Wait)
/// - outdated(PES 가 이 판도 낮다고 함): 판이 깨진 것이 아니다. 깐 것으로 끝내고 곧바로 더 새 판을 찾는다 — 기다리면 더 새 판도 못 받는다.
///   다만 교체 전 판은 PES 가 받아 알림에 붙어 있었으면(prev_live) 새 판의 판 글자가 고장 난 것 — 판 탓(브리지 재검수 4 · B)
/// - unlinked(일할 계정 없음 · 키가 죽음): 판 탓 아님, 깐 것으로 끝냄. 다만 교체 전 판이 계정을 읽어 돌리고 있었으면(prev_linked:
///   알림에 붙음, 또는 PES 가 끊겨 못 붙었어도 계정 수 > 0 이고 unlinked 가 아님) 새 판이 계정 폴더 · 토큰을 못 읽는 것 — 판 탓(재검수 4 · A)
/// - 그 밖: PES 에 닿지 않으면(5xx 포함) 기다림, 새 판만 offline 이면 3번까지 기다림, 아니면 판 탓(Hold::Fail)
async fn not_ready_verdict(
    r: &Run<'_>,
    last: RunState,
    prev_live: bool,
    prev_linked: bool,
) -> Result<Healthy, Hold> {
    let secs = r.cfg.ready.as_secs();
    match last {
        RunState::Blocked => Err(Hold::Wait(
            Reason::ComputerBlocked,
            format!(
                "새 판이 {secs}초 안에 준비되지 못했어요 — PES 가 이 컴퓨터를 막고 있어 판 탓으로 보지 않고 다음에 다시 확인해요"
            ),
        )),
        RunState::Outdated if prev_live => Err(Fail::new(
            Reason::NotReady,
            format!(
                "교체 전 판은 PES 가 받아 알림에 붙어 있었는데 새 판만 판이 낮다고 해요(상태 outdated — 새 판의 판 글자 고장) — {secs}초"
            ),
        )
        .into()),
        RunState::Outdated => Ok(Healthy {
            note: " (PES 가 이 판도 낮다고 해 준비됨은 확인하지 못했어요 — 더 새 판을 바로 찾아요)"
                .to_string(),
            look_newer: true,
        }),
        RunState::Unlinked if !prev_linked => Ok(Healthy::plain(
            " (일할 계정이 없거나 연결이 끊겨 준비됨은 확인하지 못했어요 — 계정을 붙이면 이 판으로 일해요)",
        )),
        RunState::Unlinked => Err(Fail::new(
            Reason::NotReady,
            format!(
                "교체 전 판은 계정을 읽어 돌리고 있었는데 새 판은 일할 계정이 없다고 해요(상태 unlinked) — {secs}초"
            ),
        )
        .into()),
        _ if !pes_reachable(&r.cfg.pes_base).await => Err(Hold::Wait(
            Reason::PesUnreachable,
            format!(
                "새 판이 {secs}초 안에 준비되지 못했는데 PES 에 닿지 않아요(답이 없거나 5xx) — 판 탓으로 보지 않고 다음에 다시 확인해요"
            ),
        )),
        RunState::Offline if r.st.health_waits < OFFLINE_WAITS => Err(Hold::Wait(
            Reason::PesUnreachable,
            format!(
                "새 판이 PES 에 닿지 않는다고 해요(상태 offline, {}/{OFFLINE_WAITS}번째) — 다음에 다시 확인해요",
                r.st.health_waits + 1
            ),
        )),
        _ => Err(Fail::new(
            Reason::NotReady,
            format!(
                "새 판이 「준비됨」을 알리지 않았어요(상태 {}) — {secs}초",
                last.name()
            ),
        )
        .into()),
    }
}

/// 안정 확인 — stable 동안 같은 pid 가 준비됨을 지키는지. 그동안 알림에 붙은 적이 있으면 true
async fn stay_ready(r: &Run<'_>, pid: u32) -> Result<bool, Hold> {
    let stable_until = Instant::now() + r.cfg.stable;
    let mut live_seen = false;
    while Instant::now() < stable_until {
        let h = match client(r.l()) {
            Some(c) if c.info.pid == pid => c.health().await.ok(),
            _ => None,
        };
        match h {
            Some(h) if h.pid == pid && h.run_state() == RunState::Ready => {
                live_seen |= h.live_connected
            }
            Some(h) if h.pid == pid => {
                return Err(Fail::new(
                    Reason::NotReady,
                    format!("안정 확인 중 상태가 「{}」 로 바뀌었어요", h.state),
                )
                .into());
            }
            _ => return Err(Fail::new(Reason::Crashed, "안정 확인 중 새 판이 죽었어요").into()),
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    Ok(live_seen)
}

/// PES 에 닿는가 — 답이 왔어도 5xx(Cloudflare 502 · 503 · 52x 등, PES 점검 · 고장)는 닿지 않은 것으로 본다(브리지 재검수 3 · 1)
async fn pes_reachable(base: &str) -> bool {
    let Ok(c) = reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .build()
    else {
        return false;
    };
    c.get(base)
        .send()
        .await
        .is_ok_and(|resp| !resp.status().is_server_error())
}

/// 되돌리기(설계 5-4) — 새 판 끝내기 → prev 를 bin 으로 → 켜기 → 옛 판 준비 확인 → bad-versions
async fn rollback(r: &mut Run<'_>, why: Fail, msha: &str) -> Outcome {
    let cfg = r.cfg;
    let l = &cfg.layout;
    let to = r.st.to.as_deref().unwrap_or_default().to_string();
    let from = r.st.from.as_deref().unwrap_or_default().to_string();
    let prev = l.prev_bridge();
    // 유닉스: 옛 판을 먼저 bin 에 넣고(이름 바꾸기 — 돌고 있는 새 판은 옛 파일을 그대로 쓴다) 그다음 새 판을 끈다.
    // 먼저 끄면 launchd(KeepAlive)가 bin 에 남은 새 판을 바로 다시 켠다. Windows 는 돌고 있는 파일을 바꿀 수 없어 먼저 끈다.
    let prev_ver = std::fs::read_to_string(l.prev_version()).map(|s| s.trim().to_string());
    let prev_ok = prev_ver
        .as_deref()
        .is_ok_and(|v| version::parse(v).is_some() && version::parse(v) == version::parse(&from));
    let stop = cfg.stop;
    let mut stop_err = None;
    let restored = if !prev.is_file() {
        stop_err = stop_current(l, stop).await.err();
        Err("되돌릴 옛 판(prev/)이 없어요".to_string())
    } else if !prev_ok {
        // prev 가 교체 전 판인지 모른다(지난 업데이트의 더 오래된 판 · 판 기록을 못 읽음) — bin 에 넣지 않는다
        Err(match &prev_ver {
            Err(e) => format!(
                "prev/version.txt 를 읽지 못했어요({e}) — prev/ 가 교체 전 판 {from} 인지 몰라 되돌리지 않아요"
            ),
            Ok(v) => format!("prev/ 의 판 「{v}」 이 교체 전 판 {from} 과 달라 되돌리지 않아요"),
        })
    } else if cfg!(windows) {
        stop_err = stop_current(l, stop).await.err();
        restore_prev(l).map_err(|e| format!("옛 판을 bin 으로 되돌리지 못했어요: {e}"))
    } else {
        // 유닉스는 먼저 넣고 그다음 끈다(위)
        let copied =
            restore_prev(l).map_err(|e| format!("옛 판을 bin 으로 되돌리지 못했어요: {e}"));
        stop_err = stop_current(l, stop).await.err();
        copied
    };
    if let Some(d) = &stop_err {
        r.step(
            "rollback",
            "fail",
            Some(Reason::SwapFailed),
            &format!("새 판을 끝내지 못했어요 — {d}"),
        );
    }
    r.mark_bad(&to, why.reason, &why.detail);
    let _ = std::fs::remove_dir_all(l.staging());
    if let Err(d) = restored {
        r.st.reason = Some(Reason::OldAlsoDown.code().into());
        r.st.detail = Some(d.to_string());
        r.event("old_also_down", Some(Reason::OldAlsoDown), &d, Some(msha));
        r.set_phase(Phase::Failed);
        r.step("rollback", "fail", Some(Reason::OldAlsoDown), &d);
        return Outcome::fail(Fail::new(Reason::OldAlsoDown, d));
    }
    if let Err(e) = r.cfg.service.start(&l.bridge_bin()) {
        r.step("rollback", "fail", Some(Reason::SwapFailed), &e);
    }
    // 옛 판도 「준비」 조건으로 확인(안정 3분은 보지 않는다)
    let old_ok = wait_ready(r, &from).await;
    let d = format!("새 판 {to} 이 실패해 옛 판 {from} 으로 되돌렸어요 — {why}");
    if old_ok {
        r.st.reason = Some(why.reason.code().into());
        r.st.detail = Some(d.to_string());
        r.event("rolled_back", Some(why.reason), &d, Some(msha));
        r.set_phase(Phase::RolledBack);
        r.step("rollback", "ok", Some(why.reason), &d);
        Outcome::fail(why)
    } else {
        let d2 = format!("{d} · 그런데 옛 판도 응답하지 않아요(서비스 관리자가 계속 다시 켜요)");
        r.st.reason = Some(Reason::OldAlsoDown.code().into());
        r.st.detail = Some(d2.to_string());
        r.event("old_also_down", Some(Reason::OldAlsoDown), &d2, Some(msha));
        r.set_phase(Phase::Failed);
        r.step("rollback", "fail", Some(Reason::OldAlsoDown), &d2);
        Outcome::fail(Fail::new(Reason::OldAlsoDown, d2))
    }
}

async fn wait_ready(r: &Run<'_>, ver: &str) -> bool {
    let want = version::parse(ver);
    let until = Instant::now() + r.cfg.ready;
    while Instant::now() < until {
        if let Some(c) = client(r.l())
            && let Ok(h) = c.health().await
            && (h.run_state() == RunState::Ready || !r.st.prev_ready)
            && version::parse(&h.version) == want
        {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(300)).await;
    }
    false
}

/// 끝나지 않은 단계 정리(설계 5-5). 교체 결과를 냈으면 Some(그 결과), 처음부터 다시 하면 None.
async fn recover(r: &mut Run<'_>) -> Option<Outcome> {
    let cfg = r.cfg;
    let l = &cfg.layout;
    let phase = r.st.phase;
    r.step(
        "recover",
        "ok",
        None,
        &format!("끝나지 않은 단계 {phase:?} 를 먼저 정리해요"),
    );
    let msha = std::fs::read(l.manifest_cache())
        .map(|b| sha256_bytes(&b))
        .unwrap_or_default();
    match phase {
        Phase::Draining => {
            if let Some(c) = client(l) {
                undrain(r, &c).await;
            }
            r.set_phase(Phase::Staged);
            None
        }
        Phase::Swapped | Phase::HealthWait => {
            let to = r.st.to.as_deref().unwrap_or_default().to_string();
            if !l.bridge_bin().is_file() && l.prev_bridge().is_file() {
                // Windows 이름 바꾸기 둘(bin → prev, staging → bin) 사이에 죽었다 — 옛 판을 bin 으로 되살리고 켠 뒤 처음부터
                if let Err(e) = restore_prev(l) {
                    let d = format!("bin 이 비었는데 prev 의 옛 판을 되살리지 못했어요: {e}");
                    r.st.reason = Some(Reason::OldAlsoDown.code().into());
                    r.st.detail = Some(d.to_string());
                    r.event("old_also_down", Some(Reason::OldAlsoDown), &d, Some(&msha));
                    r.set_phase(Phase::Failed);
                    r.step("recover", "fail", Some(Reason::OldAlsoDown), &d);
                    return Some(Outcome::fail(Fail::new(Reason::OldAlsoDown, d)));
                }
                r.step(
                    "recover",
                    "ok",
                    None,
                    "bin 이 비어 있어 prev 의 옛 판을 되살렸어요",
                );
                if r.st.old_pid.is_some() {
                    if let Err(e) = r.cfg.service.start(&l.bridge_bin()) {
                        r.step("recover", "fail", Some(Reason::SwapFailed), &e);
                    }
                    let from = r.st.from.as_deref().unwrap_or_default().to_string();
                    if !wait_ready(r, &from).await {
                        // 되살린 옛 판도 준비되지 않는다 — 알리고, 처음부터 다시 해 본다(새 판이 나을 수 있다)
                        let d = format!(
                            "bin 을 prev 의 옛 판 {from} 으로 되살렸는데 옛 판이 {}초 안에 준비되지 않아요",
                            r.cfg.ready.as_secs()
                        );
                        r.event("old_also_down", Some(Reason::OldAlsoDown), &d, Some(&msha));
                        r.save();
                        r.step("recover", "fail", Some(Reason::OldAlsoDown), &d);
                    }
                }
                r.set_phase(Phase::Staged);
                return None;
            }
            let bin_ver = installed_version(l).await;
            if bin_ver.as_deref().and_then(version::parse) != version::parse(&to) {
                // 이름 바꾸기 전에 멈췄다 — bin 은 옛 판. 처음부터 다시 한다
                if let Some(c) = client(l) {
                    undrain(r, &c).await;
                }
                r.set_phase(Phase::Staged);
                return None;
            }
            if r.st.old_pid.is_none() {
                return Some(installed_while_off(r, &msha));
            }
            // bin 은 새 판 — 옛 프로세스가 아직 돌면 끝내고, 아무것도 안 돌면 켠다
            let running = match client(l) {
                Some(c) => c.health().await.ok(),
                None => None,
            };
            match running {
                Some(h) if version::parse(&h.version) == version::parse(&to) => {}
                Some(h) => {
                    if let Some(c) = client(l) {
                        if let Ok(DrainResult::Busy(_)) = c.drain(600).await {
                            return Some(Outcome::wait(
                                Reason::Busy,
                                "교체 도중이지만 옛 프로세스가 일하는 중 — 쉬면 마저 바꿔요",
                            ));
                        }
                        if let Err(d) = stop_bridge(l, Some(&c), Some(h.pid), cfg.stop).await {
                            // 옛 판이 계속 돈다 — 새 판을 켜 둘이 함께 돌지 않게 여기서 멈추고 다음에 다시
                            r.step("recover", "fail", Some(Reason::SwapFailed), &d);
                            return Some(Outcome::wait(Reason::SwapFailed, d));
                        }
                    }
                    if let Err(e) = r.cfg.service.start(&l.bridge_bin()) {
                        r.step("recover", "fail", Some(Reason::SwapFailed), &e);
                    }
                }
                None => {
                    if let Err(e) = r.cfg.service.start(&l.bridge_bin()) {
                        r.step("recover", "fail", Some(Reason::SwapFailed), &e);
                    }
                }
            }
            r.set_phase(Phase::HealthWait);
            Some(finish(r, &msha).await)
        }
        _ => None,
    }
}
