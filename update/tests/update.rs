//! 업데이터 시험(설계 11-2 U1~U16) — 가짜 배포 서버(127.0.0.1 axum) · 가짜 브리지 · 시험 키(시험 때마다 새로 만듦).
//! 진짜 서명 키는 쓰지 않는다. 가짜 브리지 · 가짜 업데이터는 이 시험 실행 파일 자신이다 — bin/ 에는 판 · 모드를 적은 셸 스크립트를 둔다(유닉스만).
//! harness = false: 「fake-bridge」 · 「fake-updater」 인자로 불리면 가짜로 돌고, 아니면 시험을 차례로 돈다.
#[cfg(unix)]
mod t {
    use anyhow::{Context, Result, anyhow, bail};
    use axum::Router;
    use axum::extract::{Path as AxPath, State};
    use axum::http::{HeaderMap, StatusCode};
    use axum::response::{IntoResponse, Response};
    use pes_update_core::control::{self, Client, Control, RunState};
    use pes_update_core::layout::Layout;
    use pes_update_core::manifest::platform_key;
    use pes_update_core::self_update::{UpdaterOutcome, update_updater};
    use pes_update_core::trust::Trust;
    use serde_json::{Value, json};
    use sha2::{Digest, Sha256};
    use std::collections::HashMap;
    use std::path::{Path, PathBuf};
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    // ---------- 가짜 브리지 · 가짜 업데이터 ----------

    /// 가짜 브리지. 모드: ok · live · busy(시작부터 바쁨) · die(바로 죽음) · notready · dielater · badver_cli(--version 틀림) · badver_health(제어 창구 판 틀림) · selftest_fail
    pub fn fake_bridge(ver: &str, mode: &str, rest: &[String]) -> i32 {
        let shown = if mode == "badver_cli" { "rust-9.9.9".to_string() } else { format!("rust-{ver}") };
        if rest.iter().any(|a| a == "--version") {
            println!("{shown}");
            return 0;
        }
        if rest.iter().any(|a| a == "--self-test") {
            return if mode == "selftest_fail" { 1 } else { 0 };
        }
        if mode == "die" {
            return 1;
        }
        let Ok(rt) = tokio::runtime::Runtime::new() else { return 3 };
        rt.block_on(async move {
            let v = if mode == "badver_health" { "rust-7.7.7".to_string() } else { format!("rust-{ver}") };
            let ctrl = Control::new(&v);
            let Some(l) = Layout::from_env() else { return 4 };
            if control::serve(&ctrl, &l).await.is_err() {
                return 5;
            }
            if mode != "notready" {
                ctrl.set_state(RunState::Ready);
            }
            ctrl.set_live(mode == "live");
            if mode == "dielater" {
                tokio::spawn(async {
                    tokio::time::sleep(Duration::from_millis(1500)).await;
                    std::process::exit(1);
                });
            }
            // fake-busy 파일이 있는 동안 바쁨(일하는 중)
            let busy_file = l.root.join("fake-busy");
            // clone: Arc — 바쁨 감시 작업이 같은 제어 상태를 쓴다
            let c2 = Arc::clone(&ctrl);
            tokio::spawn(async move {
                let mut held = None;
                loop {
                    if busy_file.exists() {
                        if held.is_none() {
                            held = c2.work();
                        }
                    } else {
                        held = None;
                    }
                    tokio::time::sleep(Duration::from_millis(100)).await;
                }
            });
            ctrl.exit_requested().await;
            0
        })
    }

    /// 가짜 업데이터. 모드: ok · selftest_fail · fail_in_bin(bin/ 에 들어간 뒤에만 --self-test 실패)
    pub fn fake_updater(ver: &str, mode: &str, me: &str, rest: &[String]) -> i32 {
        if rest.iter().any(|a| a == "--version") {
            println!("{ver}");
            return 0;
        }
        if rest.iter().any(|a| a == "--self-test") {
            let fail = mode == "selftest_fail" || (mode == "fail_in_bin" && me.contains("/bin/"));
            return if fail { 1 } else { 0 };
        }
        0
    }

    fn script(kind: &str, ver: &str, mode: &str) -> Result<Vec<u8>> {
        let me = std::env::current_exe()?;
        Ok(format!("#!/bin/sh\nexec '{}' {kind} {ver} {mode} \"$0\" \"$@\"\n", me.display()).into_bytes())
    }

    fn put_exe(p: &Path, bytes: &[u8]) -> Result<()> {
        use std::os::unix::fs::PermissionsExt;
        if let Some(d) = p.parent() {
            std::fs::create_dir_all(d)?;
        }
        std::fs::write(p, bytes)?;
        std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o755))?;
        Ok(())
    }

    // ---------- 가짜 배포 서버 ----------

    #[derive(Clone)]
    struct Item {
        status: u16,
        body: Vec<u8>,
    }

    type Files = Arc<Mutex<HashMap<String, Item>>>;

    async fn serve_file(State(f): State<Files>, AxPath(name): AxPath<String>, h: HeaderMap) -> Response {
        let item = f.lock().ok().and_then(|g| g.get(&name).cloned());
        let Some(it) = item else { return StatusCode::NOT_FOUND.into_response() };
        let tag = format!("\"{}\"", hex::encode(&Sha256::digest(&it.body)[..8]));
        if it.status != 200 {
            let st = StatusCode::from_u16(it.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
            return (st, "고장").into_response();
        }
        if h.get("if-none-match").and_then(|v| v.to_str().ok()) == Some(tag.as_str()) {
            return StatusCode::NOT_MODIFIED.into_response();
        }
        let st = StatusCode::from_u16(it.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
        (st, [("etag", tag)], it.body).into_response()
    }

    struct Keys {
        main: minisign::KeyPair,
        other: minisign::KeyPair,
    }

    #[derive(Default)]
    struct Pub {
        other_key: bool,
        tamper: bool,
        comment: Option<String>,
        sha_wrong: bool,
        size_short: bool,
        platform: Option<String>,
        schema: Option<u32>,
        needs_reinstall: bool,
        updater_min: Option<String>,
        updater: Option<(&'static str, &'static str)>,
        status500: bool,
    }

    struct Env {
        _dir: tempfile::TempDir,
        home: PathBuf,
        files: Files,
        url: String,
        base: String,
        pk: String,
        old: Option<u32>,
    }

    impl Drop for Env {
        fn drop(&mut self) {
            if let Some(p) = self.old {
                pes_update_core::proc::kill(p);
            }
            if let Some(i) = control::read_info(&self.layout()) {
                pes_update_core::proc::kill(i.pid);
            }
        }
    }

    impl Env {
        async fn new(keys: &Keys, old_mode: &str) -> Result<Self> {
            let dir = tempfile::tempdir()?;
            let home = dir.path().join("bridge");
            let files: Files = Arc::new(Mutex::new(HashMap::new()));
            // clone: Arc — 서버 작업과 시험이 같은 파일 목록을 쓴다
            let app = Router::new().route("/dl/{name}", axum::routing::get(serve_file)).with_state(Arc::clone(&files));
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
            let port = listener.local_addr()?.port();
            tokio::spawn(async move {
                let _ = axum::serve(listener, app).await;
            });
            let mut e = Self {
                _dir: dir,
                home,
                files,
                url: format!("http://127.0.0.1:{port}/dl/manifest.json"),
                base: format!("http://127.0.0.1:{port}/"),
                pk: keys.main.pk.to_base64(),
                old: None,
            };
            let l = e.layout();
            put_exe(&l.bridge_bin(), &script("fake-bridge", "0.1.0", old_mode)?)?;
            put_exe(&l.updater_bin(), &script("fake-updater", "0.1.0", "ok")?)?;
            e.start_old().await?;
            Ok(e)
        }

        fn layout(&self) -> Layout {
            Layout::new(self.home.to_path_buf())
        }

        async fn start_old(&mut self) -> Result<()> {
            let l = self.layout();
            let mut c = std::process::Command::new(l.bridge_bin())
                .env("PES_UPDATE_HOME", &self.home)
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn()?;
            self.old = Some(c.id());
            // 끝나면 거둔다(좀비가 남으면 살아 있는 것처럼 보인다 — launchd 처럼)
            std::thread::spawn(move || {
                let _ = c.wait();
            });
            let until = Instant::now() + Duration::from_secs(10);
            while Instant::now() < until {
                if health(&l).await.is_some_and(|h| h.state == "ready" || h.state == "starting") {
                    return Ok(());
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
            bail!("옛 가짜 브리지가 켜지지 않았어요")
        }

        fn put(&self, name: &str, status: u16, body: Vec<u8>) -> Result<()> {
            self.files
                .lock()
                .map_err(|_| anyhow!("잠금"))?
                .insert(name.to_string(), Item { status, body });
            Ok(())
        }

        fn publish(&self, keys: &Keys, ver: &str, mode: &str, o: Pub) -> Result<()> {
            let plat = o.platform.as_deref().map_or_else(platform_key, str::to_string);
            let bridge = script("fake-bridge", ver, mode)?;
            let (uver, umode) = o.updater.unwrap_or(("0.1.0", "ok"));
            let updater = script("fake-updater", uver, umode)?;
            let bname = format!("pes-bridge-{ver}-{plat}");
            let uname = format!("pes-bridge-update-{uver}-{plat}");
            let mut bsha = hex::encode(Sha256::digest(&bridge));
            if o.sha_wrong {
                bsha = hex::encode(Sha256::digest(b"other"));
            }
            let m = json!({
                "schema": o.schema.unwrap_or(1), "channel": "stable", "version": ver, "released_at": "2026-11-28T00:00:00Z",
                "needs_reinstall": o.needs_reinstall, "updater_min": o.updater_min.as_deref().unwrap_or("0.1.0"), "notes_ko": "시험",
                "artifacts": { plat: {
                    "bridge": { "file": bname, "sha256": bsha, "size": bridge.len() },
                    "updater": { "file": uname, "sha256": hex::encode(Sha256::digest(&updater)), "size": updater.len() },
                    "updater_version": uver,
                } }
            });
            let mut mbytes = serde_json::to_vec_pretty(&m)?;
            let kp = if o.other_key { &keys.other } else { &keys.main };
            let comment = o.comment.unwrap_or_else(|| format!("pes-bridge {ver} stable"));
            let sig = minisign::sign(Some(&kp.pk), &kp.sk, std::io::Cursor::new(&mbytes), Some(&comment), None)
                .map_err(|e| anyhow!("서명 실패: {e}"))?;
            if o.tamper {
                mbytes = String::from_utf8(mbytes)?.replace("시험", "변조").into_bytes();
            }
            self.put("manifest.json", if o.status500 { 500 } else { 200 }, mbytes)?;
            self.put("manifest.json.minisig", 200, sig.to_string().into_bytes())?;
            let mut served = bridge;
            if o.size_short {
                served.truncate(served.len() / 2);
            }
            self.put(&bname, 200, served)?;
            self.put(&uname, 200, updater)?;
            Ok(())
        }

        async fn updater(&self, args: &[&str], extra: &[(&str, &str)], with_key: bool) -> Result<(i32, String)> {
            let mut c = tokio::process::Command::new(env!("CARGO_BIN_EXE_pes-bridge-update"));
            c.args(args)
                .env("PES_UPDATE_HOME", &self.home)
                .env("PES_UPDATE_URL", &self.url)
                .env("PES_UPDATE_SERVICE", "direct")
                .env("PES_UPDATE_READY_SEC", "8")
                .env("PES_UPDATE_STABLE_SEC", "3")
                .env("PES_BASE", "http://127.0.0.1:1/")
                .env_remove("PES_BRIDGE_NO_UPDATE")
                .env_remove("PES_UPDATE_TEST_CRASH_AT")
                .env_remove("PES_UPDATE_LOG");
            if with_key {
                c.env("PES_UPDATE_TEST_PUBKEY", &self.pk);
            } else {
                c.env_remove("PES_UPDATE_TEST_PUBKEY");
            }
            for (k, v) in extra {
                c.env(k, v);
            }
            let o = c.output().await?;
            Ok((o.status.code().unwrap_or(-1), String::from_utf8_lossy(&o.stderr).into_owned()))
        }

        async fn check(&self) -> Result<(i32, String)> {
            self.updater(&["check", "--now"], &[], true).await
        }

        fn state(&self) -> Result<Value> {
            Ok(serde_json::from_slice(&std::fs::read(self.layout().update_json())?)?)
        }

        fn bad(&self) -> Value {
            std::fs::read(self.layout().bad_versions())
                .ok()
                .and_then(|b| serde_json::from_slice(&b).ok())
                .unwrap_or(Value::Null)
        }

        async fn bin_version(&self) -> Result<String> {
            let o = pes_update_core::proc::run_capture(&self.layout().bridge_bin(), &["--version"], Duration::from_secs(10)).await?;
            Ok(o.stdout.trim().to_string())
        }

        fn last_event(&self) -> Result<Value> {
            let s = self.state()?;
            s["events"].as_array().and_then(|a| a.last().cloned()).ok_or_else(|| anyhow!("사건 없음: {s}"))
        }
    }

    async fn health(l: &Layout) -> Option<control::Health> {
        let c = Client::new(control::read_info(l)?).ok()?;
        c.health().await.ok()
    }

    /// 지금 돌고 있는 브리지 판(ready 인 것)을 잠깐 기다려 본다
    async fn running_version(l: &Layout) -> Option<String> {
        let until = Instant::now() + Duration::from_secs(8);
        while Instant::now() < until {
            if let Some(h) = health(l).await
                && h.state == "ready"
            {
                return Some(h.version);
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
        None
    }

    fn ensure(cond: bool, what: &str) -> Result<()> {
        if cond { Ok(()) } else { bail!("{what}") }
    }

    // ---------- 시험 ----------

    async fn u01_normal(k: &Keys) -> Result<()> {
        let e = Env::new(k, "ok").await?;
        e.publish(k, "0.2.0", "ok", Pub::default())?;
        let (code, err) = e.check().await?;
        ensure(code == 0, &format!("종료 코드 {code}: {err}"))?;
        ensure(e.bin_version().await? == "rust-0.2.0", "bin 이 새 판이 아님")?;
        let l = e.layout();
        let prev = std::fs::read_to_string(l.prev_bridge())?;
        ensure(prev.contains("fake-bridge 0.1.0"), "prev/ 에 옛 판이 없음")?;
        let s = e.state()?;
        ensure(s["phase"] == "done", &format!("phase {}", s["phase"]))?;
        ensure(e.last_event()?["kind"] == "installed", "installed 사건 없음")?;
        ensure(running_version(&l).await.as_deref() == Some("rust-0.2.0"), "새 판이 돌고 있지 않음")?;
        ensure(!l.staging().exists(), "staging 이 남음")?;
        // 같은 목록으로 다시 돌면(ETag 304) 할 일 없음
        let (code2, err2) = e.check().await?;
        ensure(code2 == 0 && err2.contains("not_newer"), &format!("두 번째: {code2} {err2}"))?;
        Ok(())
    }

    async fn expect_refused(e: &Env, reason: &str) -> Result<()> {
        let (code, err) = e.check().await?;
        ensure(err.contains(reason), &format!("이유 {reason} 가 없음 (코드 {code}): {err}"))?;
        ensure(e.bin_version().await? == "rust-0.1.0", "bin 이 바뀜")?;
        ensure(!e.layout().staged_bridge("0.2.0").exists(), "staging 에 받은 파일이 남음")?;
        ensure(running_version(&e.layout()).await.as_deref() == Some("rust-0.1.0"), "옛 판이 계속 돌지 않음")?;
        Ok(())
    }

    async fn u02_bad_sig(k: &Keys) -> Result<()> {
        let e = Env::new(k, "ok").await?;
        e.publish(k, "0.2.0", "ok", Pub { tamper: true, ..Pub::default() })?;
        expect_refused(&e, "sig_bad").await?;
        ensure(!e.layout().staging().exists(), "staging 이 있음")?;
        let ev = e.last_event()?;
        ensure(ev["kind"] == "sig_failed" && ev["reason"] == "sig_bad", &format!("사건 {ev}"))?;
        Ok(())
    }

    async fn u03_key_and_comment(k: &Keys) -> Result<()> {
        let e = Env::new(k, "ok").await?;
        e.publish(k, "0.2.0", "ok", Pub { other_key: true, ..Pub::default() })?;
        expect_refused(&e, "sig_key_unknown").await?;
        e.publish(k, "0.2.0", "ok", Pub { comment: Some("pes-bridge 0.9.0 stable".into()), ..Pub::default() })?;
        expect_refused(&e, "sig_comment_mismatch").await?;
        Ok(())
    }

    async fn u04_hash_size_net(k: &Keys) -> Result<()> {
        let e = Env::new(k, "ok").await?;
        e.publish(k, "0.2.0", "ok", Pub { sha_wrong: true, ..Pub::default() })?;
        expect_refused(&e, "hash_mismatch").await?;
        e.publish(k, "0.2.0", "ok", Pub { size_short: true, ..Pub::default() })?;
        expect_refused(&e, "size_mismatch").await?;
        e.publish(k, "0.2.0", "ok", Pub { status500: true, ..Pub::default() })?;
        expect_refused(&e, "net").await?;
        Ok(())
    }

    async fn u05_not_newer(k: &Keys) -> Result<()> {
        let e = Env::new(k, "ok").await?;
        e.publish(k, "0.1.0", "ok", Pub::default())?;
        expect_refused(&e, "not_newer").await?;
        e.publish(k, "0.0.9", "ok", Pub::default())?;
        expect_refused(&e, "not_newer").await?;
        Ok(())
    }

    async fn u06_platform_schema(k: &Keys) -> Result<()> {
        let e = Env::new(k, "ok").await?;
        e.publish(k, "0.2.0", "ok", Pub { platform: Some("plan9-mips".into()), ..Pub::default() })?;
        expect_refused(&e, "no_platform").await?;
        e.publish(k, "0.2.0", "ok", Pub { schema: Some(2), ..Pub::default() })?;
        expect_refused(&e, "schema_unknown").await?;
        e.publish(k, "0.2.0", "ok", Pub { updater_min: Some("9.0.0".into()), ..Pub::default() })?;
        expect_refused(&e, "updater_too_old").await?;
        Ok(())
    }

    async fn u07_busy_then_apply(k: &Keys) -> Result<()> {
        let e = Env::new(k, "ok").await?;
        let busy = e.home.join("fake-busy");
        std::fs::write(&busy, b"1")?;
        tokio::time::sleep(Duration::from_millis(400)).await;
        e.publish(k, "0.2.0", "ok", Pub::default())?;
        let (code, err) = e.check().await?;
        ensure(code == 2 && err.contains("busy"), &format!("바쁨이 아님: {code} {err}"))?;
        ensure(e.state()?["phase"] == "waiting_idle", "waiting_idle 아님")?;
        ensure(e.layout().staged_bridge("0.2.0").is_file(), "받아 둔 파일 없음")?;
        ensure(e.bin_version().await? == "rust-0.1.0", "바쁜데 bin 이 바뀜")?;
        std::fs::remove_file(&busy)?;
        tokio::time::sleep(Duration::from_millis(400)).await;
        let (code2, err2) = e.updater(&["apply"], &[], true).await?;
        ensure(code2 == 0, &format!("apply: {code2} {err2}"))?;
        ensure(err2.contains("받아 둔 파일을 다시 확인"), "staging 을 다시 쓰지 않음")?;
        ensure(e.bin_version().await? == "rust-0.2.0", "apply 뒤 새 판 아님")?;
        Ok(())
    }

    async fn broken(k: &Keys, mode: &str, reason: &str) -> Result<Env> {
        let e = Env::new(k, "ok").await?;
        e.publish(k, "0.2.0", mode, Pub::default())?;
        let (code, err) = e.check().await?;
        ensure(code == 1 && err.contains(reason), &format!("{mode}: 코드 {code}, 이유 {reason} 없음: {err}"))?;
        ensure(e.bin_version().await? == "rust-0.1.0", &format!("{mode}: bin 이 옛 판으로 돌아오지 않음"))?;
        ensure(running_version(&e.layout()).await.as_deref() == Some("rust-0.1.0"), &format!("{mode}: 옛 판이 돌고 있지 않음"))?;
        let bad = e.bad();
        ensure(bad["0.2.0"]["reason"] == reason, &format!("{mode}: bad-versions {bad}"))?;
        // 다음 실행은 같은 판을 다시 시도하지 않는다
        let (code2, err2) = e.check().await?;
        ensure(code2 == 0 && err2.contains("bad_version"), &format!("{mode}: 다시 시도함 {code2} {err2}"))?;
        Ok(e)
    }

    async fn u08_broken_new(k: &Keys) -> Result<()> {
        for (mode, reason) in [("die", "not_ready"), ("badver_health", "wrong_version"), ("notready", "not_ready"), ("dielater", "crashed")] {
            let e = broken(k, mode, reason).await?;
            if mode != "die" {
                continue;
            }
            let ev = e.last_event()?;
            ensure(ev["kind"] == "rolled_back", &format!("rolled_back 사건 없음 {ev}"))?;
            ensure(e.state()?["phase"] == "rolled_back", "phase rolled_back 아님")?;
        }
        // 미리 띄우기 실패는 교체 전에 거른다(옛 프로세스 그대로)
        for mode in ["badver_cli", "selftest_fail"] {
            let e = Env::new(k, "ok").await?;
            let pid0 = health(&e.layout()).await.map(|h| h.pid);
            e.publish(k, "0.2.0", mode, Pub::default())?;
            let (code, err) = e.check().await?;
            ensure(code == 1 && err.contains("trial_failed"), &format!("{mode}: {code} {err}"))?;
            ensure(health(&e.layout()).await.map(|h| h.pid) == pid0, &format!("{mode}: 옛 프로세스가 바뀜"))?;
            ensure(e.bad()["0.2.0"]["reason"] == "trial_failed", &format!("{mode}: bad-versions"))?;
        }
        Ok(())
    }

    async fn u08b_live(k: &Keys) -> Result<()> {
        // 교체 전 알림에 붙어 있었는데 새 판은 안 붙음 + PES 에 닿음 → 되돌림
        let e = Env::new(k, "live").await?;
        e.publish(k, "0.2.0", "ok", Pub::default())?;
        let base = e.base.to_string();
        let (code, err) = e.updater(&["check", "--now"], &[("PES_BASE", &base)], true).await?;
        ensure(code == 1 && err.contains("no_live"), &format!("no_live 아님: {code} {err}"))?;
        // PES 에 닿지 않으면 새 판 탓으로 보지 않는다
        let e2 = Env::new(k, "live").await?;
        e2.publish(k, "0.2.0", "ok", Pub::default())?;
        let (code2, err2) = e2.check().await?;
        ensure(code2 == 0 && err2.contains("확인 못 함"), &format!("PES 없음 예외: {code2} {err2}"))?;
        Ok(())
    }

    async fn u09_newer_after_bad(k: &Keys) -> Result<()> {
        let e = broken(k, "die", "not_ready").await?;
        e.publish(k, "0.3.0", "ok", Pub::default())?;
        let (code, err) = e.check().await?;
        ensure(code == 0, &format!("더 새 판: {code} {err}"))?;
        ensure(e.bin_version().await? == "rust-0.3.0", "0.3.0 이 아님")?;
        Ok(())
    }

    async fn u10_crash_midway(k: &Keys) -> Result<()> {
        for phase in ["draining", "swapped", "health_wait"] {
            let e = Env::new(k, "ok").await?;
            e.publish(k, "0.2.0", "ok", Pub::default())?;
            let (code, err) = e.updater(&["check", "--now"], &[("PES_UPDATE_TEST_CRASH_AT", phase)], true).await?;
            ensure(code == 9, &format!("{phase}: 시험 멈춤이 안 됨 {code} {err}"))?;
            let (code2, err2) = e.check().await?;
            ensure(code2 == 0, &format!("{phase}: 정리 실행 {code2} {err2}"))?;
            ensure(err2.contains("recover"), &format!("{phase}: 정리하지 않음 {err2}"))?;
            ensure(e.bin_version().await? == "rust-0.2.0", &format!("{phase}: bin 이 새 판이 아님"))?;
            ensure(running_version(&e.layout()).await.as_deref() == Some("rust-0.2.0"), &format!("{phase}: 새 판이 돌지 않음"))?;
            ensure(e.state()?["phase"] == "done", &format!("{phase}: done 아님"))?;
        }
        Ok(())
    }

    async fn u11_lock(k: &Keys) -> Result<()> {
        let e = Env::new(k, "ok").await?;
        e.publish(k, "0.2.0", "ok", Pub::default())?;
        let g = pes_update_core::lock::try_lock(&e.layout().lock_file())?.ok_or_else(|| anyhow!("잠금 못 잡음"))?;
        let (code, err) = e.check().await?;
        ensure(code == 0 && err.contains("locked"), &format!("잠금 무시: {code} {err}"))?;
        ensure(e.bin_version().await? == "rust-0.1.0", "잠금 중에 바뀜")?;
        drop(g);
        let (code2, _) = e.check().await?;
        ensure(code2 == 0 && e.bin_version().await? == "rust-0.2.0", "잠금 풀린 뒤 설치 안 됨")?;
        Ok(())
    }

    async fn u13_updater_self(k: &Keys) -> Result<()> {
        let e = Env::new(k, "ok").await?;
        let l = e.layout();
        let trust = Trust::from_keys(&[&e.pk]).map_err(|f| anyhow!("{f}"))?;
        // 업데이터가 서명을 확인해 남긴 목록(state/) 을 브리지가 쓴다
        let cache = |e: &Env, uver: &'static str, umode: &'static str| -> Result<()> {
            e.publish(k, "0.1.0", "ok", Pub { updater: Some((uver, umode)), ..Pub::default() })?;
            let g = e.files.lock().map_err(|_| anyhow!("잠금"))?;
            let m = g.get("manifest.json").ok_or_else(|| anyhow!("목록 없음"))?;
            let s = g.get("manifest.json.minisig").ok_or_else(|| anyhow!("서명 없음"))?;
            std::fs::create_dir_all(l.state())?;
            std::fs::write(l.manifest_cache(), &m.body)?;
            std::fs::write(l.manifest_sig_cache(), &s.body)?;
            Ok(())
        };
        cache(&e, "0.2.0", "ok")?;
        let o = update_updater(&l, &trust, &e.url).await.map_err(|f| anyhow!("{f}"))?;
        ensure(o == UpdaterOutcome::Updated { from: "0.1.0".into(), to: "0.2.0".into() }, &format!("{o:?}"))?;
        ensure(std::fs::read_to_string(l.prev_updater())?.contains("fake-updater 0.1.0"), "prev 에 옛 업데이터 없음")?;
        let again = update_updater(&l, &trust, &e.url).await.map_err(|f| anyhow!("{f}"))?;
        ensure(again == UpdaterOutcome::NotNeeded, &format!("같은 판인데 {again:?}"))?;
        // bin 에 들어간 뒤 --self-test 실패 → 옛 업데이터로
        cache(&e, "0.3.0", "fail_in_bin")?;
        let o2 = update_updater(&l, &trust, &e.url).await.map_err(|f| anyhow!("{f}"))?;
        ensure(matches!(o2, UpdaterOutcome::RolledBack { .. }), &format!("{o2:?}"))?;
        ensure(std::fs::read_to_string(l.updater_bin())?.contains("fake-updater 0.2.0"), "되돌린 업데이터가 0.2.0 이 아님")?;
        // 미리 띄우기 실패는 넣지 않는다
        cache(&e, "0.4.0", "selftest_fail")?;
        let o3 = update_updater(&l, &trust, &e.url).await;
        ensure(matches!(&o3, Err(f) if f.reason.code() == "trial_failed"), &format!("{o3:?}"))?;
        // 업데이터가 돌고 있으면(잠금) 다음에
        cache(&e, "0.5.0", "ok")?;
        let g = pes_update_core::lock::try_lock(&l.lock_file())?.ok_or_else(|| anyhow!("잠금 못 잡음"))?;
        let o4 = update_updater(&l, &trust, &e.url).await.map_err(|f| anyhow!("{f}"))?;
        ensure(o4 == UpdaterOutcome::Locked, &format!("{o4:?}"))?;
        drop(g);
        // 서명이 틀린 목록이면 업데이터를 바꾸지 않는다
        std::fs::write(l.manifest_cache(), b"{\"schema\":1}")?;
        let o5 = update_updater(&l, &trust, &e.url).await;
        ensure(matches!(&o5, Err(f) if f.reason.code() == "sig_bad"), &format!("{o5:?}"))?;
        Ok(())
    }

    async fn u14_needs_reinstall(k: &Keys) -> Result<()> {
        let e = Env::new(k, "ok").await?;
        e.publish(k, "0.2.0", "ok", Pub { needs_reinstall: true, ..Pub::default() })?;
        expect_refused(&e, "needs_reinstall").await?;
        ensure(e.last_event()?["kind"] == "needs_reinstall", "안내 사건 없음")?;
        // 하루 한 번만 올린다
        expect_refused(&e, "needs_reinstall").await?;
        let n = e.state()?["events"].as_array().map_or(0, |a| a.iter().filter(|v| v["kind"] == "needs_reinstall").count());
        ensure(n == 1, &format!("안내가 {n}번"))?;
        Ok(())
    }

    async fn u15_production_trust(k: &Keys) -> Result<()> {
        // 운영 키만 믿는 확인기는 시험 키 서명을 거부한다
        let e = Env::new(k, "ok").await?;
        e.publish(k, "0.2.0", "ok", Pub::default())?;
        let (m, s) = {
            let g = e.files.lock().map_err(|_| anyhow!("잠금"))?;
            let m = g.get("manifest.json").map(|i| i.body.to_vec()).unwrap_or_default();
            let s = g.get("manifest.json.minisig").map(|i| i.body.to_vec()).unwrap_or_default();
            (m, s)
        };
        let prod = Trust::production().map_err(|f| anyhow!("{f}"))?;
        let r = prod.verify(&m, &String::from_utf8(s)?);
        ensure(matches!(&r, Err(f) if f.reason.code() == "sig_key_unknown"), "운영 확인기가 시험 서명을 받음")?;
        // 시험 키를 주지 않은 업데이터 실행도 거부
        let (code, err) = e.updater(&["check", "--now"], &[], false).await?;
        ensure(code == 1 && err.contains("sig_key_unknown"), &format!("{code} {err}"))?;
        ensure(e.bin_version().await? == "rust-0.1.0", "bin 이 바뀜")?;
        Ok(())
    }

    async fn u16_no_secrets(k: &Keys) -> Result<()> {
        let e = Env::new(k, "ok").await?;
        let token = control::read_info(&e.layout()).map(|i| i.token).unwrap_or_default();
        e.publish(k, "0.2.0", "die", Pub::default())?;
        let _ = e.check().await?;
        let sk = k.main.sk.to_box(None).map_err(|x| anyhow!("{x}"))?.to_string();
        let sk_head = sk.lines().next().unwrap_or_default().to_string();
        let sk_line = sk.lines().nth(1).unwrap_or_default().to_string();
        let mut bad = Vec::new();
        for f in [e.layout().update_json(), e.layout().bad_versions(), e.layout().state().join("update.log"), e.layout().manifest_cache(), e.layout().manifest_sig_cache()] {
            let t = std::fs::read_to_string(&f).with_context(|| format!("{} 읽기", f.display()))?;
            if !token.is_empty() && t.contains(&token) {
                bad.push(format!("{}: 제어 토큰", f.display()));
            }
            if !sk_line.is_empty() && t.contains(&sk_line) {
                bad.push(format!("{}: 비밀 키", f.display()));
            }
            if !sk_head.is_empty() && t.contains(&sk_head) || t.contains(&["minisign encrypted ", "secret key"].concat()) {
                bad.push(format!("{}: 비밀 키 꼴", f.display()));
            }
        }
        ensure(bad.is_empty(), &format!("{bad:?}"))?;
        Ok(())
    }

    /// 서명 비밀 키를 저장소에 두지 않는다(설계 6-4) — minisign 비밀 키 첫 줄 꼴이 저장소 파일에 없어야 한다
    async fn repo_no_secret_key(_k: &Keys) -> Result<()> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().ok_or_else(|| anyhow!("저장소 뿌리"))?;
        // 비밀 키 파일 첫 줄 꼴(암호 걸림 · 안 걸림). 서명 파일의 「signature from minisign secret key」 는 비밀이 아니다
        let pats = [["untrusted comment: minisign encrypted ", "secret key"].concat(), ["untrusted comment: minisign ", "secret key"].concat()];
        let mut stack = vec![root.to_path_buf()];
        let mut hits = Vec::new();
        while let Some(d) = stack.pop() {
            for ent in std::fs::read_dir(&d)? {
                let p = ent?.path();
                let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                if name == "target" || name == ".git" || name == "node_modules" {
                    continue;
                }
                if p.is_dir() {
                    stack.push(p);
                } else if let Ok(t) = std::fs::read_to_string(&p)
                    && pats.iter().any(|x| t.contains(x.as_str()))
                {
                    hits.push(p.display().to_string());
                }
            }
        }
        ensure(hits.is_empty(), &format!("비밀 키 꼴이 저장소에 있음: {hits:?}"))
    }

    type TestFn = for<'a> fn(&'a Keys) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<()>> + 'a>>;

    macro_rules! tests {
        ($($f:ident),* $(,)?) => { vec![$((stringify!($f), (|k| Box::pin($f(k))) as TestFn)),*] };
    }

    pub fn run_all(filter: Option<&str>) -> i32 {
        let Ok(rt) = tokio::runtime::Runtime::new() else { return 3 };
        let keys = match (minisign::KeyPair::generate_unencrypted_keypair(), minisign::KeyPair::generate_unencrypted_keypair()) {
            (Ok(main), Ok(other)) => Keys { main, other },
            _ => return 3,
        };
        let all = tests![
            u01_normal, u02_bad_sig, u03_key_and_comment, u04_hash_size_net, u05_not_newer, u06_platform_schema,
            u07_busy_then_apply, u08_broken_new, u08b_live, u09_newer_after_bad, u10_crash_midway, u11_lock,
            u13_updater_self, u14_needs_reinstall, u15_production_trust, u16_no_secrets, repo_no_secret_key,
        ];
        let (mut pass, mut fail) = (0, 0);
        for (name, f) in all {
            if filter.is_some_and(|x| !name.contains(x)) {
                continue;
            }
            let t = Instant::now();
            match rt.block_on(f(&keys)) {
                Ok(()) => {
                    pass += 1;
                    println!("test {name} ... ok ({:.1}s)", t.elapsed().as_secs_f32());
                }
                Err(e) => {
                    fail += 1;
                    println!("test {name} ... FAILED ({:.1}s)\n    {e:#}", t.elapsed().as_secs_f32());
                }
            }
        }
        println!("\ntest result: {}. {pass} passed; {fail} failed", if fail == 0 { "ok" } else { "FAILED" });
        i32::from(fail > 0)
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    #[cfg(unix)]
    {
        match args.get(1).map(String::as_str) {
            Some("fake-bridge") if args.len() >= 5 => std::process::exit(t::fake_bridge(&args[2], &args[3], &args[5..])),
            Some("fake-updater") if args.len() >= 5 => std::process::exit(t::fake_updater(&args[2], &args[3], &args[4], &args[5..])),
            _ => {}
        }
        // cargo test 가 주는 --nocapture 등은 건너뛰고, 첫 일반 인자를 이름 거르개로
        let filter = args.iter().skip(1).find(|a| !a.starts_with('-')).map(String::as_str);
        std::process::exit(t::run_all(filter));
    }
    #[cfg(not(unix))]
    {
        let _ = args;
        println!("업데이터 시험은 유닉스(macOS)에서만 돈다 — Windows 는 설계 11-4 수동 확인");
    }
}
