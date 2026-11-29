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
        let shown = if mode == "badver_cli" {
            "rust-9.9.9".to_string()
        } else {
            format!("rust-{ver}")
        };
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
        let Ok(rt) = tokio::runtime::Runtime::new() else {
            return 3;
        };
        rt.block_on(async move {
            let v = if mode == "badver_health" {
                "rust-7.7.7".to_string()
            } else {
                format!("rust-{ver}")
            };
            let ctrl = Control::new(&v);
            let Some(l) = Layout::from_env() else {
                return 4;
            };
            if control::serve(&ctrl, &l).await.is_err() {
                return 5;
            }
            // offline: PES 에 닿지 않아 준비되지 않은 판(교체 순간 PES 가 끊김 흉내) — fake-pes-up 파일이 생기면 준비됨
            let pes_up = l.root.join("fake-pes-up");
            if mode == "acct_offline" {
                // 계정을 읽어 돌리는데 PES 가 끊겨 알림에 못 붙은 옛 판(교체 순간 PES 끊김)
                ctrl.set_state(RunState::Offline);
                ctrl.set_accounts(1);
            } else if mode == "acct_dead" {
                // 계정은 있는데 키가 죽어 일할 계정이 없는 옛 판 — 새 판도 unlinked 면 판 탓이 아니다
                ctrl.set_state(RunState::Unlinked);
                ctrl.set_accounts(1);
            } else if mode == "outdated" {
                // PES 가 이 판도 낮다고 함(update_required) — 더 새 판이 있어야 붙는다
                ctrl.set_state(RunState::Outdated);
            } else if mode == "unlinked" {
                // 붙은 계정이 없거나 키가 죽음 — 판 탓이 아니다
                ctrl.set_state(RunState::Unlinked);
            } else if mode == "offline" || mode == "blocked" {
                ctrl.set_state(if mode == "offline" {
                    RunState::Offline
                } else {
                    RunState::Blocked
                });
                // clone: Arc — PES 돌아옴 감시 작업이 같은 제어 상태를 쓴다
                let c3 = Arc::clone(&ctrl);
                tokio::spawn(async move {
                    while !pes_up.exists() {
                        tokio::time::sleep(Duration::from_millis(100)).await;
                    }
                    c3.set_state(RunState::Ready);
                });
            } else if mode != "notready" {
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
            if mode == "noexit" {
                // 끝내라는 말을 듣지 않는 판 — 강제로 끝낼 때까지 돈다
                loop {
                    tokio::time::sleep(Duration::from_secs(3600)).await;
                }
            }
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
            let in_bin = me.contains("/bin/");
            if mode == "fail_in_bin_rm_prev" && in_bin {
                // 되돌리기에 쓸 옛 업데이터를 지워 되돌리기 복사를 실패시킨다
                let prev = Path::new(me)
                    .parent()
                    .and_then(Path::parent)
                    .map(|r| r.join("prev").join("pes-bridge-update"));
                if let Some(p) = prev {
                    let _ = std::fs::remove_file(p);
                }
                return 1;
            }
            let fail = mode == "selftest_fail" || (mode == "fail_in_bin" && in_bin);
            return if fail { 1 } else { 0 };
        }
        0
    }

    fn script(kind: &str, ver: &str, mode: &str) -> Result<Vec<u8>> {
        let me = std::env::current_exe()?;
        Ok(format!(
            "#!/bin/sh\nexec '{}' {kind} {ver} {mode} \"$0\" \"$@\"\n",
            me.display()
        )
        .into_bytes())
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

    async fn serve_file(
        State(f): State<Files>,
        AxPath(name): AxPath<String>,
        h: HeaderMap,
    ) -> Response {
        let item = f.lock().ok().and_then(|g| g.get(&name).cloned());
        let Some(it) = item else {
            return StatusCode::NOT_FOUND.into_response();
        };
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
        channel: Option<&'static str>,
    }

    struct Env {
        _dir: tempfile::TempDir,
        home: PathBuf,
        files: Files,
        url: String,
        base: String,
        pk: String,
        old: Option<u32>,
        /// launchd 흉내 관리자(끝나면 bin/pes-bridge 를 바로 다시 띄움)를 멈추는 표
        sup: Option<Arc<std::sync::atomic::AtomicBool>>,
    }

    impl Drop for Env {
        fn drop(&mut self) {
            if let Some(s) = &self.sup {
                s.store(true, std::sync::atomic::Ordering::SeqCst);
            }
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
            Self::new_with(keys, old_mode, false).await
        }

        /// supervised: 업데이터 대신 launchd 흉내 관리자가 브리지를 켠다(KeepAlive — 끝나면 bin 을 바로 다시 띄움)
        async fn new_with(keys: &Keys, old_mode: &str, supervised: bool) -> Result<Self> {
            let dir = tempfile::tempdir()?;
            let home = dir.path().join("bridge");
            let files: Files = Arc::new(Mutex::new(HashMap::new()));
            // clone: Arc — 서버 작업과 시험이 같은 파일 목록을 쓴다
            // /latest/{이름} → 첫 번째는 /rel/v2/, 그다음부터는 /rel/v3/(없는 릴리스)로 넘겨준다 — 받는 도중 새 릴리스가 나온 흉내
            let hits = Arc::new(std::sync::atomic::AtomicU32::new(0));
            let latest = axum::routing::get(move |AxPath(name): AxPath<String>| {
                // clone: Arc — 요청마다 같은 횟수 표를 쓴다
                let hits = Arc::clone(&hits);
                async move {
                    let n = hits.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    let tag = if n == 0 { "v2" } else { "v3" };
                    (
                        StatusCode::FOUND,
                        [("location", format!("/rel/{tag}/{name}"))],
                    )
                        .into_response()
                }
            });
            let rel = axum::routing::get(
                |State(f): State<Files>,
                 AxPath((tag, name)): AxPath<(String, String)>,
                 h: HeaderMap| async move {
                    if tag != "v2" {
                        return StatusCode::NOT_FOUND.into_response();
                    }
                    serve_file(State(f), AxPath(name), h).await
                },
            );
            let app = Router::new()
                .route("/dl/{name}", axum::routing::get(serve_file))
                .route("/latest/{name}", latest)
                .route("/rel/{tag}/{name}", rel)
                // Cloudflare 앞단이 PES 점검 중에 주는 꼴(502) — PES 에 닿은 것이 아니다
                .route(
                    "/pes502",
                    axum::routing::get(|| async { StatusCode::BAD_GATEWAY }),
                )
                .with_state(Arc::clone(&files));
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
                sup: None,
            };
            let l = e.layout();
            put_exe(&l.bridge_bin(), &script("fake-bridge", "0.1.0", old_mode)?)?;
            put_exe(&l.updater_bin(), &script("fake-updater", "0.1.0", "ok")?)?;
            if supervised {
                e.start_supervisor().await?;
            } else {
                e.start_old().await?;
            }
            Ok(e)
        }

        /// launchd KeepAlive 흉내 — bin/pes-bridge 를 띄우고, 끝나면 20ms 뒤 그때 bin 에 있는 것을 다시 띄운다
        async fn start_supervisor(&mut self) -> Result<()> {
            let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
            // clone: Arc — 관리자 스레드와 Env(Drop 에서 멈춤)가 같은 표를 쓴다
            let s2 = Arc::clone(&stop);
            let bin = self.layout().bridge_bin();
            let home = self.home.to_path_buf();
            std::thread::spawn(move || {
                while !s2.load(std::sync::atomic::Ordering::SeqCst) {
                    let c = std::process::Command::new(&bin)
                        .env("PES_UPDATE_HOME", &home)
                        .stdin(std::process::Stdio::null())
                        .stdout(std::process::Stdio::null())
                        .stderr(std::process::Stdio::null())
                        .spawn();
                    if let Ok(mut c) = c {
                        let _ = c.wait();
                    }
                    std::thread::sleep(Duration::from_millis(20));
                }
            });
            self.sup = Some(stop);
            let l = self.layout();
            if running_version(&l).await.is_none() {
                bail!("관리자가 옛 가짜 브리지를 켜지 못했어요");
            }
            Ok(())
        }

        /// 옛 브리지를 다른 실행 경로로 켠다(이미 돌던 옛 판은 끈다) — 업데이터가 「우리 브리지」로 알아보는지 시험
        async fn restart_old_at(&mut self, exe: &Path, mode: &str) -> Result<()> {
            if let Some(p) = self.old.take() {
                pes_update_core::proc::kill(p);
            }
            tokio::time::sleep(Duration::from_millis(300)).await;
            put_exe(exe, &script("fake-bridge", "0.1.0", mode)?)?;
            let mut c = std::process::Command::new(exe)
                .env("PES_UPDATE_HOME", &self.home)
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn()?;
            self.old = Some(c.id());
            std::thread::spawn(move || {
                let _ = c.wait();
            });
            let l = self.layout();
            let until = Instant::now() + Duration::from_secs(10);
            while Instant::now() < until {
                if health(&l).await.is_some_and(|h| Some(h.pid) == self.old) {
                    return Ok(());
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
            bail!("다른 경로의 옛 가짜 브리지가 켜지지 않았어요")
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
                if health(&l).await.is_some_and(|h| {
                    matches!(
                        h.state.as_str(),
                        "ready" | "starting" | "blocked" | "offline" | "unlinked"
                    )
                }) {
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
            let plat = o
                .platform
                .as_deref()
                .map_or_else(platform_key, str::to_string);
            let bridge = script("fake-bridge", ver, mode)?;
            let (uver, umode) = o.updater.unwrap_or(("0.1.0", "ok"));
            let updater = script("fake-updater", uver, umode)?;
            let bname = format!("pes-bridge-{ver}-{plat}");
            let uname = format!("pes-bridge-update-{uver}-{plat}");
            let mut bsha = hex::encode(Sha256::digest(&bridge));
            if o.sha_wrong {
                bsha = hex::encode(Sha256::digest(b"other"));
            }
            let channel = o.channel.unwrap_or("stable");
            let m = json!({
                "schema": o.schema.unwrap_or(1), "channel": channel, "version": ver, "released_at": "2026-11-28T00:00:00Z",
                "needs_reinstall": o.needs_reinstall, "updater_min": o.updater_min.as_deref().unwrap_or("0.1.0"), "notes_ko": "시험",
                "artifacts": { plat: {
                    "bridge": { "file": bname, "sha256": bsha, "size": bridge.len() },
                    "updater": { "file": uname, "sha256": hex::encode(Sha256::digest(&updater)), "size": updater.len() },
                    "updater_version": uver,
                } }
            });
            let mut mbytes = serde_json::to_vec_pretty(&m)?;
            let kp = if o.other_key { &keys.other } else { &keys.main };
            let comment = o
                .comment
                .unwrap_or_else(|| format!("pes-bridge {ver} {channel}"));
            let sig = minisign::sign(
                Some(&kp.pk),
                &kp.sk,
                std::io::Cursor::new(&mbytes),
                Some(&comment),
                None,
            )
            .map_err(|e| anyhow!("서명 실패: {e}"))?;
            if o.tamper {
                mbytes = String::from_utf8(mbytes)?
                    .replace("시험", "변조")
                    .into_bytes();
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

        async fn updater(
            &self,
            args: &[&str],
            extra: &[(&str, &str)],
            with_key: bool,
        ) -> Result<(i32, String)> {
            let mut c = tokio::process::Command::new(env!("CARGO_BIN_EXE_pes-bridge-update"));
            c.kill_on_drop(true);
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
            Ok((
                o.status.code().unwrap_or(-1),
                String::from_utf8_lossy(&o.stderr).into_owned(),
            ))
        }

        async fn check(&self) -> Result<(i32, String)> {
            self.updater(&["check", "--now"], &[], true).await
        }

        /// PES 에 닿는 확인(PES_BASE = 가짜 배포 서버 — 아무 답이나 오면 닿는 것). 준비되지 못한 판을 판 탓으로 보는 시험에 쓴다
        async fn check_pes_up(&self) -> Result<(i32, String)> {
            let base = self.base.to_string();
            self.updater(&["check", "--now"], &[("PES_BASE", &base)], true)
                .await
        }

        /// PES_BASE 를 정해 돌린다(가짜 배포 서버의 다른 길 등)
        async fn check_pes_at(&self, path: &str) -> Result<(i32, String)> {
            let base = format!("{}{path}", self.base);
            self.updater(&["check", "--now"], &[("PES_BASE", &base)], true)
                .await
        }

        fn state(&self) -> Result<Value> {
            Ok(serde_json::from_slice(&std::fs::read(
                self.layout().update_json(),
            )?)?)
        }

        fn bad(&self) -> Value {
            std::fs::read(self.layout().bad_versions())
                .ok()
                .and_then(|b| serde_json::from_slice(&b).ok())
                .unwrap_or(Value::Null)
        }

        async fn bin_version(&self) -> Result<String> {
            let o = pes_update_core::proc::run_capture(
                &self.layout().bridge_bin(),
                &["--version"],
                Duration::from_secs(10),
            )
            .await?;
            Ok(o.stdout.trim().to_string())
        }

        fn last_event(&self) -> Result<Value> {
            let s = self.state()?;
            s["events"]
                .as_array()
                .and_then(|a| a.last().cloned())
                .ok_or_else(|| anyhow!("사건 없음: {s}"))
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
        ensure(
            e.bin_version().await? == "rust-0.2.0",
            "bin 이 새 판이 아님",
        )?;
        let l = e.layout();
        let prev = std::fs::read_to_string(l.prev_bridge())?;
        ensure(prev.contains("fake-bridge 0.1.0"), "prev/ 에 옛 판이 없음")?;
        let s = e.state()?;
        ensure(s["phase"] == "done", &format!("phase {}", s["phase"]))?;
        ensure(
            e.last_event()?["kind"] == "installed",
            "installed 사건 없음",
        )?;
        ensure(
            running_version(&l).await.as_deref() == Some("rust-0.2.0"),
            "새 판이 돌고 있지 않음",
        )?;
        ensure(!l.staging().exists(), "staging 이 남음")?;
        // 같은 목록으로 다시 돌면(ETag 304) 할 일 없음
        let (code2, err2) = e.check().await?;
        ensure(
            code2 == 0 && err2.contains("not_newer"),
            &format!("두 번째: {code2} {err2}"),
        )?;
        Ok(())
    }

    async fn expect_refused(e: &Env, reason: &str) -> Result<()> {
        let (code, err) = e.check().await?;
        ensure(
            err.contains(reason),
            &format!("이유 {reason} 가 없음 (코드 {code}): {err}"),
        )?;
        ensure(e.bin_version().await? == "rust-0.1.0", "bin 이 바뀜")?;
        ensure(
            !e.layout().staged_bridge("0.2.0").exists(),
            "staging 에 받은 파일이 남음",
        )?;
        ensure(
            running_version(&e.layout()).await.as_deref() == Some("rust-0.1.0"),
            "옛 판이 계속 돌지 않음",
        )?;
        Ok(())
    }

    async fn u02_bad_sig(k: &Keys) -> Result<()> {
        let e = Env::new(k, "ok").await?;
        e.publish(
            k,
            "0.2.0",
            "ok",
            Pub {
                tamper: true,
                ..Pub::default()
            },
        )?;
        expect_refused(&e, "sig_bad").await?;
        ensure(!e.layout().staging().exists(), "staging 이 있음")?;
        let ev = e.last_event()?;
        ensure(
            ev["kind"] == "sig_failed" && ev["reason"] == "sig_bad",
            &format!("사건 {ev}"),
        )?;
        Ok(())
    }

    async fn u03_key_and_comment(k: &Keys) -> Result<()> {
        let e = Env::new(k, "ok").await?;
        e.publish(
            k,
            "0.2.0",
            "ok",
            Pub {
                other_key: true,
                ..Pub::default()
            },
        )?;
        expect_refused(&e, "sig_key_unknown").await?;
        e.publish(
            k,
            "0.2.0",
            "ok",
            Pub {
                comment: Some("pes-bridge 0.9.0 stable".into()),
                ..Pub::default()
            },
        )?;
        expect_refused(&e, "sig_comment_mismatch").await?;
        // 12. 서명 · 주석이 맞아도 채널이 stable 이 아니면 받지 않는다
        e.publish(
            k,
            "0.2.0",
            "ok",
            Pub {
                channel: Some("beta"),
                ..Pub::default()
            },
        )?;
        expect_refused(&e, "channel_mismatch").await?;
        Ok(())
    }

    async fn u04_hash_size_net(k: &Keys) -> Result<()> {
        let e = Env::new(k, "ok").await?;
        e.publish(
            k,
            "0.2.0",
            "ok",
            Pub {
                sha_wrong: true,
                ..Pub::default()
            },
        )?;
        expect_refused(&e, "hash_mismatch").await?;
        e.publish(
            k,
            "0.2.0",
            "ok",
            Pub {
                size_short: true,
                ..Pub::default()
            },
        )?;
        expect_refused(&e, "size_mismatch").await?;
        e.publish(
            k,
            "0.2.0",
            "ok",
            Pub {
                status500: true,
                ..Pub::default()
            },
        )?;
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
        e.publish(
            k,
            "0.2.0",
            "ok",
            Pub {
                platform: Some("plan9-mips".into()),
                ..Pub::default()
            },
        )?;
        expect_refused(&e, "no_platform").await?;
        e.publish(
            k,
            "0.2.0",
            "ok",
            Pub {
                schema: Some(2),
                ..Pub::default()
            },
        )?;
        expect_refused(&e, "schema_unknown").await?;
        e.publish(
            k,
            "0.2.0",
            "ok",
            Pub {
                updater_min: Some("9.0.0".into()),
                ..Pub::default()
            },
        )?;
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
        ensure(
            code == 2 && err.contains("busy"),
            &format!("바쁨이 아님: {code} {err}"),
        )?;
        ensure(e.state()?["phase"] == "waiting_idle", "waiting_idle 아님")?;
        ensure(
            e.layout().staged_bridge("0.2.0").is_file(),
            "받아 둔 파일 없음",
        )?;
        ensure(e.bin_version().await? == "rust-0.1.0", "바쁜데 bin 이 바뀜")?;
        std::fs::remove_file(&busy)?;
        tokio::time::sleep(Duration::from_millis(400)).await;
        let (code2, err2) = e.updater(&["apply"], &[], true).await?;
        ensure(code2 == 0, &format!("apply: {code2} {err2}"))?;
        ensure(
            err2.contains("받아 둔 파일을 다시 확인"),
            "staging 을 다시 쓰지 않음",
        )?;
        ensure(
            e.bin_version().await? == "rust-0.2.0",
            "apply 뒤 새 판 아님",
        )?;
        Ok(())
    }

    async fn broken(k: &Keys, mode: &str, reason: &str) -> Result<Env> {
        let e = Env::new(k, "ok").await?;
        e.publish(k, "0.2.0", mode, Pub::default())?;
        let (code, err) = e.check_pes_up().await?;
        ensure(
            code == 1 && err.contains(reason),
            &format!("{mode}: 코드 {code}, 이유 {reason} 없음: {err}"),
        )?;
        ensure(
            e.bin_version().await? == "rust-0.1.0",
            &format!("{mode}: bin 이 옛 판으로 돌아오지 않음"),
        )?;
        ensure(
            running_version(&e.layout()).await.as_deref() == Some("rust-0.1.0"),
            &format!("{mode}: 옛 판이 돌고 있지 않음"),
        )?;
        let bad = e.bad();
        ensure(
            bad["0.2.0"]["reason"] == reason,
            &format!("{mode}: bad-versions {bad}"),
        )?;
        // 다음 실행은 같은 판을 다시 시도하지 않는다
        let (code2, err2) = e.check().await?;
        ensure(
            code2 == 0 && err2.contains("bad_version"),
            &format!("{mode}: 다시 시도함 {code2} {err2}"),
        )?;
        Ok(e)
    }

    async fn u08_broken_new(k: &Keys) -> Result<()> {
        for (mode, reason) in [
            ("die", "not_ready"),
            ("badver_health", "wrong_version"),
            ("notready", "not_ready"),
            ("dielater", "crashed"),
        ] {
            let e = broken(k, mode, reason).await?;
            if mode != "die" {
                continue;
            }
            let ev = e.last_event()?;
            ensure(
                ev["kind"] == "rolled_back",
                &format!("rolled_back 사건 없음 {ev}"),
            )?;
            ensure(
                e.state()?["phase"] == "rolled_back",
                "phase rolled_back 아님",
            )?;
        }
        // 미리 띄우기 실패는 교체 전에 거른다(옛 프로세스 그대로)
        for mode in ["badver_cli", "selftest_fail"] {
            let e = Env::new(k, "ok").await?;
            let pid0 = health(&e.layout()).await.map(|h| h.pid);
            e.publish(k, "0.2.0", mode, Pub::default())?;
            let (code, err) = e.check().await?;
            ensure(
                code == 1 && err.contains("trial_failed"),
                &format!("{mode}: {code} {err}"),
            )?;
            ensure(
                health(&e.layout()).await.map(|h| h.pid) == pid0,
                &format!("{mode}: 옛 프로세스가 바뀜"),
            )?;
            ensure(
                e.bad()["0.2.0"]["reason"] == "trial_failed",
                &format!("{mode}: bad-versions"),
            )?;
        }
        Ok(())
    }

    async fn u08b_live(k: &Keys) -> Result<()> {
        // 교체 전 알림에 붙어 있었는데 새 판은 안 붙음 + PES 에 닿음 → 되돌림
        let e = Env::new(k, "live").await?;
        e.publish(k, "0.2.0", "ok", Pub::default())?;
        let base = e.base.to_string();
        let (code, err) = e
            .updater(&["check", "--now"], &[("PES_BASE", &base)], true)
            .await?;
        ensure(
            code == 1 && err.contains("no_live"),
            &format!("no_live 아님: {code} {err}"),
        )?;
        // PES 에 닿지 않으면 새 판 탓으로 보지 않는다
        let e2 = Env::new(k, "live").await?;
        e2.publish(k, "0.2.0", "ok", Pub::default())?;
        let (code2, err2) = e2.check().await?;
        ensure(
            code2 == 0 && err2.contains("확인 못 함"),
            &format!("PES 없음 예외: {code2} {err2}"),
        )?;
        Ok(())
    }

    /// 1. launchd(KeepAlive) 아래 되돌리기 — 새 판을 끄면 관리자가 bin 을 바로 다시 띄운다. bin 에 옛 판이 먼저 들어가 있어야 옛 판이 켜진다
    async fn u17_rollback_under_keepalive(k: &Keys) -> Result<()> {
        let e = Env::new_with(k, "ok", true).await?;
        e.publish(k, "0.2.0", "notready", Pub::default())?;
        let base = e.base.to_string();
        let (code, err) = e
            .updater(
                &["check", "--now"],
                &[("PES_UPDATE_SERVICE", "keepalive"), ("PES_BASE", &base)],
                true,
            )
            .await?;
        ensure(
            code == 1 && err.contains("not_ready"),
            &format!("not_ready 되돌림 아님: {code} {err}"),
        )?;
        ensure(
            e.bin_version().await? == "rust-0.1.0",
            "bin 이 옛 판으로 돌아오지 않음",
        )?;
        ensure(
            running_version(&e.layout()).await.as_deref() == Some("rust-0.1.0"),
            &format!("관리자가 옛 판을 켜지 않음(새 판이 다시 켜짐): {err}"),
        )?;
        ensure(
            e.state()?["phase"] == "rolled_back",
            &format!("phase {}", e.state()?["phase"]),
        )?;
        ensure(e.bad()["0.2.0"]["reason"] == "not_ready", "bad-versions")?;
        Ok(())
    }

    /// (리뷰 13) latest 주소는 한 번만 따라가 실제 릴리스 주소(/rel/v2/)를 정하고, 서명 · 실행 파일은 그 릴리스에서 받는다 —
    /// 도중에 latest 가 새 릴리스(v3)로 바뀌어도 목록과 서명이 다른 릴리스에서 섞이지 않는다
    async fn u23_latest_resolved_once(k: &Keys) -> Result<()> {
        let mut e = Env::new(k, "ok").await?;
        e.publish(k, "0.2.0", "ok", Pub::default())?;
        e.url = format!("{}latest/manifest.json", e.base);
        let (code, err) = e.check().await?;
        ensure(code == 0, &format!("{code} {err}"))?;
        ensure(
            e.bin_version().await? == "rust-0.2.0",
            "bin 이 새 판이 아님",
        )?;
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
            let (code, err) = e
                .updater(
                    &["check", "--now"],
                    &[("PES_UPDATE_TEST_CRASH_AT", phase)],
                    true,
                )
                .await?;
            ensure(
                code == 9,
                &format!("{phase}: 시험 멈춤이 안 됨 {code} {err}"),
            )?;
            let (code2, err2) = e.check().await?;
            ensure(code2 == 0, &format!("{phase}: 정리 실행 {code2} {err2}"))?;
            ensure(
                err2.contains("recover"),
                &format!("{phase}: 정리하지 않음 {err2}"),
            )?;
            ensure(
                e.bin_version().await? == "rust-0.2.0",
                &format!("{phase}: bin 이 새 판이 아님"),
            )?;
            ensure(
                running_version(&e.layout()).await.as_deref() == Some("rust-0.2.0"),
                &format!("{phase}: 새 판이 돌지 않음"),
            )?;
            ensure(
                e.state()?["phase"] == "done",
                &format!("{phase}: done 아님"),
            )?;
        }
        Ok(())
    }

    async fn u11_lock(k: &Keys) -> Result<()> {
        let e = Env::new(k, "ok").await?;
        e.publish(k, "0.2.0", "ok", Pub::default())?;
        let g = pes_update_core::lock::try_lock(&e.layout().lock_file())?
            .ok_or_else(|| anyhow!("잠금 못 잡음"))?;
        let (code, err) = e.check().await?;
        ensure(
            code == 0 && err.contains("locked"),
            &format!("잠금 무시: {code} {err}"),
        )?;
        ensure(e.bin_version().await? == "rust-0.1.0", "잠금 중에 바뀜")?;
        drop(g);
        let (code2, _) = e.check().await?;
        ensure(
            code2 == 0 && e.bin_version().await? == "rust-0.2.0",
            "잠금 풀린 뒤 설치 안 됨",
        )?;
        Ok(())
    }

    async fn u13_updater_self(k: &Keys) -> Result<()> {
        let e = Env::new(k, "ok").await?;
        let l = e.layout();
        let trust = Trust::from_keys(&[&e.pk]).map_err(|f| anyhow!("{f}"))?;
        // 업데이터가 서명을 확인해 남긴 목록(state/) 을 브리지가 쓴다
        let cache = |e: &Env, uver: &'static str, umode: &'static str| -> Result<()> {
            e.publish(
                k,
                "0.1.0",
                "ok",
                Pub {
                    updater: Some((uver, umode)),
                    ..Pub::default()
                },
            )?;
            let g = e.files.lock().map_err(|_| anyhow!("잠금"))?;
            let m = g.get("manifest.json").ok_or_else(|| anyhow!("목록 없음"))?;
            let s = g
                .get("manifest.json.minisig")
                .ok_or_else(|| anyhow!("서명 없음"))?;
            std::fs::create_dir_all(l.state())?;
            std::fs::write(l.manifest_cache(), &m.body)?;
            std::fs::write(l.manifest_sig_cache(), &s.body)?;
            Ok(())
        };
        cache(&e, "0.2.0", "ok")?;
        let o = update_updater(&l, &trust, &e.url)
            .await
            .map_err(|f| anyhow!("{f}"))?;
        ensure(
            o == UpdaterOutcome::Updated {
                from: "0.1.0".into(),
                to: "0.2.0".into(),
            },
            &format!("{o:?}"),
        )?;
        ensure(
            std::fs::read_to_string(l.prev_updater())?.contains("fake-updater 0.1.0"),
            "prev 에 옛 업데이터 없음",
        )?;
        let again = update_updater(&l, &trust, &e.url)
            .await
            .map_err(|f| anyhow!("{f}"))?;
        ensure(
            again == UpdaterOutcome::NotNeeded,
            &format!("같은 판인데 {again:?}"),
        )?;
        // bin 에 들어간 뒤 --self-test 실패 → 옛 업데이터로
        cache(&e, "0.3.0", "fail_in_bin")?;
        let o2 = update_updater(&l, &trust, &e.url)
            .await
            .map_err(|f| anyhow!("{f}"))?;
        ensure(
            matches!(o2, UpdaterOutcome::RolledBack { .. }),
            &format!("{o2:?}"),
        )?;
        ensure(
            std::fs::read_to_string(l.updater_bin())?.contains("fake-updater 0.2.0"),
            "되돌린 업데이터가 0.2.0 이 아님",
        )?;
        // 14. 되돌리기 복사가 실패하면 실패로 돌려준다(되돌렸다고 하지 않는다)
        cache(&e, "0.3.1", "fail_in_bin_rm_prev")?;
        let o2b = update_updater(&l, &trust, &e.url).await;
        ensure(
            matches!(&o2b, Err(f) if f.reason.code() == "swap_failed"),
            &format!("되돌리기 실패를 성공으로: {o2b:?}"),
        )?;
        // 다음 시험을 위해 bin 을 0.2.0 으로
        put_exe(&l.updater_bin(), &script("fake-updater", "0.2.0", "ok")?)?;
        // 미리 띄우기 실패는 넣지 않는다
        cache(&e, "0.4.0", "selftest_fail")?;
        let o3 = update_updater(&l, &trust, &e.url).await;
        ensure(
            matches!(&o3, Err(f) if f.reason.code() == "trial_failed"),
            &format!("{o3:?}"),
        )?;
        // 업데이터가 돌고 있으면(잠금) 다음에
        cache(&e, "0.5.0", "ok")?;
        let g = pes_update_core::lock::try_lock(&l.lock_file())?
            .ok_or_else(|| anyhow!("잠금 못 잡음"))?;
        let o4 = update_updater(&l, &trust, &e.url)
            .await
            .map_err(|f| anyhow!("{f}"))?;
        ensure(o4 == UpdaterOutcome::Locked, &format!("{o4:?}"))?;
        drop(g);
        // 서명이 틀린 목록이면 업데이터를 바꾸지 않는다
        std::fs::write(l.manifest_cache(), b"{\"schema\":1}")?;
        let o5 = update_updater(&l, &trust, &e.url).await;
        ensure(
            matches!(&o5, Err(f) if f.reason.code() == "sig_bad"),
            &format!("{o5:?}"),
        )?;
        Ok(())
    }

    async fn u14_needs_reinstall(k: &Keys) -> Result<()> {
        let e = Env::new(k, "ok").await?;
        e.publish(
            k,
            "0.2.0",
            "ok",
            Pub {
                needs_reinstall: true,
                ..Pub::default()
            },
        )?;
        expect_refused(&e, "needs_reinstall").await?;
        ensure(
            e.last_event()?["kind"] == "needs_reinstall",
            "안내 사건 없음",
        )?;
        // 하루 한 번만 올린다
        expect_refused(&e, "needs_reinstall").await?;
        let n = e.state()?["events"].as_array().map_or(0, |a| {
            a.iter().filter(|v| v["kind"] == "needs_reinstall").count()
        });
        ensure(n == 1, &format!("안내가 {n}번"))?;
        Ok(())
    }

    async fn u15_production_trust(k: &Keys) -> Result<()> {
        // 운영 키만 믿는 확인기는 시험 키 서명을 거부한다
        let e = Env::new(k, "ok").await?;
        e.publish(k, "0.2.0", "ok", Pub::default())?;
        let (m, s) = {
            let g = e.files.lock().map_err(|_| anyhow!("잠금"))?;
            let m = g
                .get("manifest.json")
                .map(|i| i.body.to_vec())
                .unwrap_or_default();
            let s = g
                .get("manifest.json.minisig")
                .map(|i| i.body.to_vec())
                .unwrap_or_default();
            (m, s)
        };
        let prod = Trust::production().map_err(|f| anyhow!("{f}"))?;
        let r = prod.verify(&m, &String::from_utf8(s)?);
        ensure(
            matches!(&r, Err(f) if matches!(f.reason.code(), "sig_key_unknown" | "no_trust_keys")),
            "운영 확인기가 시험 서명을 받음",
        )?;
        // 11. 믿는 키가 하나도 없는 빌드(시험 키를 주지 않은 실행)는 목록을 받지도 않고 no_trust_keys 로 건너뛴다 — PES 사건도 남기지 않는다
        let (code, err) = e.updater(&["check", "--now"], &[], false).await?;
        ensure(
            code == 0 && err.contains("no_trust_keys"),
            &format!("{code} {err}"),
        )?;
        ensure(e.bin_version().await? == "rust-0.1.0", "bin 이 바뀜")?;
        let n = e
            .state()
            .map(|s| s["events"].as_array().map_or(0, Vec::len))
            .unwrap_or(0);
        ensure(n == 0, &format!("키 0개인데 사건 {n}개"))?;
        Ok(())
    }

    async fn u16_no_secrets(k: &Keys) -> Result<()> {
        let e = Env::new(k, "ok").await?;
        let token = control::read_info(&e.layout())
            .map(|i| i.token)
            .unwrap_or_default();
        e.publish(k, "0.2.0", "die", Pub::default())?;
        let _ = e.check().await?;
        let sk = k
            .main
            .sk
            .to_box(None)
            .map_err(|x| anyhow!("{x}"))?
            .to_string();
        let sk_head = sk.lines().next().unwrap_or_default().to_string();
        let sk_line = sk.lines().nth(1).unwrap_or_default().to_string();
        let mut bad = Vec::new();
        for f in [
            e.layout().update_json(),
            e.layout().bad_versions(),
            e.layout().state().join("update.log"),
            e.layout().manifest_cache(),
            e.layout().manifest_sig_cache(),
        ] {
            let t = std::fs::read_to_string(&f).with_context(|| format!("{} 읽기", f.display()))?;
            if !token.is_empty() && t.contains(&token) {
                bad.push(format!("{}: 제어 토큰", f.display()));
            }
            if !sk_line.is_empty() && t.contains(&sk_line) {
                bad.push(format!("{}: 비밀 키", f.display()));
            }
            if !sk_head.is_empty() && t.contains(&sk_head)
                || t.contains(&["minisign encrypted ", "secret key"].concat())
            {
                bad.push(format!("{}: 비밀 키 꼴", f.display()));
            }
        }
        ensure(bad.is_empty(), &format!("{bad:?}"))?;
        Ok(())
    }

    /// 서명 비밀 키를 저장소에 두지 않는다(설계 6-4) — minisign 비밀 키 첫 줄 꼴이 저장소 파일에 없어야 한다
    async fn repo_no_secret_key(_k: &Keys) -> Result<()> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .ok_or_else(|| anyhow!("저장소 뿌리"))?;
        // 비밀 키 파일 첫 줄 꼴(암호 걸림 · 안 걸림). 서명 파일의 「signature from minisign secret key」 는 비밀이 아니다
        let pats = [
            ["untrusted comment: minisign encrypted ", "secret key"].concat(),
            ["untrusted comment: minisign ", "secret key"].concat(),
        ];
        let mut stack = vec![root.to_path_buf()];
        let mut hits = Vec::new();
        while let Some(d) = stack.pop() {
            for ent in std::fs::read_dir(&d)? {
                let p = ent?.path();
                let name = p
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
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
        ensure(
            hits.is_empty(),
            &format!("비밀 키 꼴이 저장소에 있음: {hits:?}"),
        )
    }

    /// 2. 배포 검사 스크립트 — 시험 빌드(trust=test)나 운영 키 0개 빌드는 내보내지 않는다
    async fn release_check_script(_k: &Keys) -> Result<()> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .ok_or_else(|| anyhow!("저장소 뿌리"))?;
        let sh = root.join("scripts").join("release-check.sh");
        ensure(sh.is_file(), &format!("{} 가 없음", sh.display()))?;
        let run = |exe: &Path| -> Result<(i32, String)> {
            let o = std::process::Command::new("sh")
                .arg(&sh)
                .arg(exe)
                .output()?;
            Ok((
                o.status.code().unwrap_or(-1),
                format!(
                    "{}{}",
                    String::from_utf8_lossy(&o.stdout),
                    String::from_utf8_lossy(&o.stderr)
                ),
            ))
        };
        // 이 시험이 쓰는 업데이터는 debug 빌드(시험 키를 믿음) — 거부해야 한다
        let (c1, o1) = run(Path::new(env!("CARGO_BIN_EXE_pes-bridge-update")))?;
        ensure(
            c1 != 0 && o1.contains("trust=test"),
            &format!("시험 빌드를 받아 줌: {c1} {o1}"),
        )?;
        let dir = tempfile::tempdir()?;
        let fake = |name: &str, info: &str| -> Result<PathBuf> {
            let p = dir.path().join(name);
            put_exe(
                &p,
                format!("#!/bin/sh\n[ \"$1\" = --build-info ] && echo '{info}'\n").as_bytes(),
            )?;
            Ok(p)
        };
        let good = fake(
            "good",
            "pes-bridge-update 0.2.0 trust=production production_keys=1 platform=macos-aarch64",
        )?;
        let (c2, o2) = run(&good)?;
        ensure(c2 == 0, &format!("운영 빌드를 거부함: {c2} {o2}"))?;
        let nokey = fake(
            "nokey",
            "pes-bridge-update 0.2.0 trust=production production_keys=0 platform=macos-aarch64",
        )?;
        let (c3, o3) = run(&nokey)?;
        ensure(
            c3 != 0 && o3.contains("production_keys"),
            &format!("운영 키 0개를 받아 줌: {c3} {o3}"),
        )?;
        let silent = fake("silent", "")?;
        let (c4, _) = run(&silent)?;
        ensure(c4 != 0, "--build-info 가 없는 실행 파일을 받아 줌")?;
        // (재검수 3 · 4) #!/bin/sh 로 적었으니 POSIX sh(dash — Ubuntu CI 의 sh)에서도 돈다(pipefail 은 dash 에 없다)
        let dash = Path::new("/bin/dash");
        if dash.is_file() {
            let o = std::process::Command::new(dash)
                .arg(&sh)
                .arg(&good)
                .output()?;
            let t = format!(
                "{}{}",
                String::from_utf8_lossy(&o.stdout),
                String::from_utf8_lossy(&o.stderr)
            );
            ensure(
                o.status.success(),
                &format!("dash 에서 운영 빌드를 거부함: {t}"),
            )?;
            let o = std::process::Command::new(dash)
                .arg(&sh)
                .arg(&silent)
                .output()?;
            ensure(
                !o.status.success(),
                "dash 에서 --build-info 없는 실행 파일을 받아 줌",
            )?;
            // 운영 꼴 줄을 찍고도 실패로 끝나는 실행 파일은 거부(pipefail 이 하던 일)
            let liar = dir.path().join("liar");
            put_exe(
                &liar,
                b"#!/bin/sh\necho 'pes-bridge 0.2.0 trust=production production_keys=1 platform=x'\nexit 7\n",
            )?;
            for shell in [dash, Path::new("/bin/sh")] {
                let o = std::process::Command::new(shell)
                    .arg(&sh)
                    .arg(&liar)
                    .output()?;
                ensure(
                    !o.status.success(),
                    &format!("{}: 실패로 끝난 실행 파일을 받아 줌", shell.display()),
                )?;
            }
        }
        Ok(())
    }

    /// (재검수 3) 시험 키를 믿는 빌드가 기능(test-trust) 통합으로 배포 빌드에 섞이지 않게 — 기능을 없애고 debug 빌드에서만 믿는다.
    /// 배포 워크플로는 살아 있는 러너만 쓴다(macos-13 은 GitHub 에서 내려감)
    async fn release_config(_k: &Keys) -> Result<()> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .ok_or_else(|| anyhow!("저장소 뿌리"))?;
        for m in [
            "Cargo.toml",
            "update/Cargo.toml",
            "update-core/Cargo.toml",
            "bridge/Cargo.toml",
        ] {
            let t = std::fs::read_to_string(root.join(m))?;
            ensure(
                !t.contains("test-trust"),
                &format!("{m} 에 시험 기능 test-trust 가 남음"),
            )?;
        }
        let wf = std::fs::read_to_string(root.join(".github/workflows/release-build.yml"))?;
        ensure(
            !wf.contains("macos-13"),
            "release-build.yml 이 내려간 러너 macos-13 을 씀",
        )?;
        ensure(
            wf.contains("macos-15-intel"),
            "release-build.yml 에 인텔 Mac 러너(macos-15-intel)가 없음",
        )?;
        let rc = std::fs::read_to_string(root.join("scripts/release-check.sh"))?;
        // (브리지 재검수 3 · 4) #!/bin/sh 로 도니 pipefail 은 쓰지 않는다(dash 에 없음) — 대신 set -eu 와 파이프 없는 종료 코드 확인
        ensure(
            rc.starts_with("#!/bin/sh")
                && rc.contains("\nset -eu\n")
                && !rc.contains("-o pipefail")
                && !rc.contains("set -euo"),
            "release-check.sh 가 #!/bin/sh · set -eu(pipefail 없음)가 아님",
        )?;
        Ok(())
    }

    fn chmod(p: &Path, mode: u32) -> Result<()> {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(p, std::fs::Permissions::from_mode(mode))?;
        Ok(())
    }

    /// 3. 교체 전 실패(prev 보관 실패) — 되돌리기를 돌리지 않는다: 오래된 prev 로 내려가지 않고, 옛 프로세스가 그대로 일을 받는다
    async fn u18_preswap_failure(k: &Keys) -> Result<()> {
        let e = Env::new(k, "ok").await?;
        let l = e.layout();
        let pid0 = health(&l).await.map(|h| h.pid);
        // 지난 업데이트가 남긴 오래된 prev(0.0.5) — 쓰지 못하게 막아 「옛 판 보관」을 실패시킨다
        put_exe(&l.prev_bridge(), &script("fake-bridge", "0.0.5", "ok")?)?;
        std::fs::write(l.prev_version(), "rust-0.0.5")?;
        chmod(&l.prev(), 0o555)?;
        e.publish(k, "0.2.0", "ok", Pub::default())?;
        let r = e.check().await;
        chmod(&l.prev(), 0o755)?;
        let (code, err) = r?;
        ensure(code == 1, &format!("실패로 끝나지 않음: {code} {err}"))?;
        ensure(
            !err.contains("rollback"),
            &format!("교체 전 실패인데 되돌리기를 돌림: {err}"),
        )?;
        ensure(
            e.bin_version().await? == "rust-0.1.0",
            &format!(
                "bin 이 바뀜(오래된 prev 로 내려감?): {}",
                e.bin_version().await?
            ),
        )?;
        let h = health(&l).await;
        ensure(h.as_ref().map(|h| h.pid) == pid0, "옛 프로세스가 바뀜")?;
        ensure(h.is_some_and(|h| !h.draining), "drain 이 풀리지 않음")?;
        ensure(
            e.bad().get("0.2.0").is_none(),
            &format!("새 판 탓이 아닌데 bad-versions: {}", e.bad()),
        )?;
        Ok(())
    }

    /// 3. 되돌리기 전 prev/version.txt 가 교체 전 판과 같은지 본다 — 다르면(오래된 prev) bin 에 넣지 않는다
    async fn u19_prev_mismatch(k: &Keys) -> Result<()> {
        let e = Env::new(k, "ok").await?;
        let l = e.layout();
        e.publish(k, "0.2.0", "die", Pub::default())?;
        let (code, err) = e
            .updater(
                &["check", "--now"],
                &[("PES_UPDATE_TEST_CRASH_AT", "swapped")],
                true,
            )
            .await?;
        ensure(code == 9, &format!("시험 멈춤이 안 됨 {code} {err}"))?;
        // prev 가 교체 전 판이 아닌 것으로 바뀜(예: 오래된 prev)
        put_exe(&l.prev_bridge(), &script("fake-bridge", "0.0.5", "ok")?)?;
        std::fs::write(l.prev_version(), "rust-0.0.5")?;
        let (code2, err2) = e.check().await?;
        ensure(
            code2 == 1 && err2.contains("old_also_down"),
            &format!("{code2} {err2}"),
        )?;
        ensure(
            e.bin_version().await? != "rust-0.0.5",
            "오래된 prev 를 bin 에 넣음",
        )?;
        ensure(e.state()?["phase"] == "failed", "phase failed 아님")?;
        Ok(())
    }

    /// 4. 교체 전 브리지가 꺼져 있었으면 건강 확인 · bad 기록을 하지 않는다(멀쩡한 판을 bad 로 적지 않게)
    async fn u20_bridge_was_off(k: &Keys) -> Result<()> {
        let mut e = Env::new(k, "ok").await?;
        if let Some(p) = e.old.take() {
            pes_update_core::proc::kill(p);
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
        ensure(health(&e.layout()).await.is_none(), "옛 브리지가 아직 돎")?;
        // 새 판은 켜면 바로 죽는다 — 그래도 브리지가 꺼져 있던 컴퓨터에서는 판 탓으로 보지 않는다
        e.publish(k, "0.2.0", "die", Pub::default())?;
        let (code, err) = e.check().await?;
        ensure(code == 0, &format!("{code} {err}"))?;
        ensure(
            e.bin_version().await? == "rust-0.2.0",
            "bin 이 새 판이 아님",
        )?;
        ensure(
            e.bad().get("0.2.0").is_none(),
            &format!("꺼져 있었는데 bad-versions: {}", e.bad()),
        )?;
        ensure(
            e.state()?["phase"] == "done",
            &format!("phase {}", e.state()?["phase"]),
        )?;
        let ev = e.last_event()?;
        ensure(
            ev["kind"] == "installed" && ev["detail"].as_str().is_some_and(|d| d.contains("꺼져")),
            &format!("사건 {ev}"),
        )?;
        Ok(())
    }

    /// 5. Windows 이름 바꾸기 둘 사이에 죽음(bin 없음 · prev 있음) 흉내 — 정리 단계가 prev 를 bin 으로 되살리고 다시 한다
    async fn u21_bin_missing_after_crash(k: &Keys) -> Result<()> {
        let e = Env::new(k, "ok").await?;
        let l = e.layout();
        e.publish(k, "0.2.0", "ok", Pub::default())?;
        let (code, err) = e
            .updater(
                &["check", "--now"],
                &[("PES_UPDATE_TEST_CRASH_AT", "swapped")],
                true,
            )
            .await?;
        ensure(code == 9, &format!("시험 멈춤이 안 됨 {code} {err}"))?;
        // bin → prev 는 됐고 staging → bin 은 못 한 상태
        std::fs::remove_file(l.bridge_bin())?;
        ensure(l.prev_bridge().is_file(), "prev 없음")?;
        let (code2, err2) = e.check().await?;
        ensure(code2 == 0, &format!("{code2} {err2}"))?;
        ensure(l.bridge_bin().is_file(), &format!("bin 이 없음: {err2}"))?;
        ensure(
            e.bin_version().await? == "rust-0.2.0",
            "bin 이 새 판이 아님",
        )?;
        ensure(
            running_version(&l).await.as_deref() == Some("rust-0.2.0"),
            "새 판이 돌지 않음",
        )?;
        ensure(e.state()?["phase"] == "done", "done 아님")?;
        Ok(())
    }

    /// 6 · 재검수 2. 교체 전 브리지가 「준비됨」이 아니었어도(PES 가 컴퓨터를 막음) 준비됨 확인을 건너뛰지 않는다 —
    /// 새 판도 막혀 있으면 판 탓이 아니므로 bad 로 적지 않고 기다리고(computer_blocked), 풀려 준비되면 그때 done
    async fn u22_old_was_not_ready(k: &Keys) -> Result<()> {
        let e = Env::new(k, "blocked").await?;
        e.publish(k, "0.2.0", "blocked", Pub::default())?;
        let (code, err) = e.check_pes_up().await?;
        ensure(
            code == 2 && err.contains("computer_blocked"),
            &format!("막힌 채로 준비됨 확인을 건너뜀: {code} {err}"),
        )?;
        ensure(
            e.state()?["phase"] == "health_wait",
            &format!("phase {}", e.state()?["phase"]),
        )?;
        ensure(
            e.bin_version().await? == "rust-0.2.0",
            "bin 이 새 판이 아님",
        )?;
        ensure(
            e.bad().get("0.2.0").is_none(),
            &format!("bad-versions: {}", e.bad()),
        )?;
        std::fs::write(e.home.join("fake-pes-up"), b"1")?;
        let (code1, err1) = e.check_pes_up().await?;
        ensure(
            code1 == 0 && e.state()?["phase"] == "done",
            &format!("풀린 뒤 done 아님: {code1} {err1}"),
        )?;
        // 막힌 컴퓨터에서 준비됨도 막힘도 알리지 않는 판(starting 그대로)은 판 탓
        let e1 = Env::new(k, "blocked").await?;
        e1.publish(k, "0.2.0", "notready", Pub::default())?;
        let (code3, err3) = e1.check_pes_up().await?;
        ensure(
            code3 == 1 && err3.contains("not_ready"),
            &format!("준비되지 않는 판을 받아 줌: {code3} {err3}"),
        )?;
        // 그래도 바로 죽는 판은 되돌린다
        let e2 = Env::new(k, "blocked").await?;
        e2.publish(k, "0.2.0", "die", Pub::default())?;
        let (code2, err2) = e2.check().await?;
        ensure(
            code2 == 1 && e2.bin_version().await? == "rust-0.1.0",
            &format!("죽는 판을 받아 줌: {code2} {err2}"),
        )?;
        ensure(
            err2.contains("rollback ok"),
            &format!("옛 판(준비됨 아님)이 돌아왔는데 old_also_down: {err2}"),
        )?;
        Ok(())
    }

    /// (재검수 1) 교체 순간 PES 가 끊겨 새 판이 준비 시간 안에 「준비됨」이 되지 못함 — PES 에 닿지 않으면 판 탓이 아니다.
    /// bad 로 적지 않고 되돌리지도 않고 기다린다(health_wait). PES 가 돌아오면 다음 실행이 마저 확인해 done.
    async fn u24_pes_down_at_swap(k: &Keys) -> Result<()> {
        let e = Env::new(k, "ok").await?;
        e.publish(k, "0.2.0", "offline", Pub::default())?;
        // PES_BASE 는 닿지 않는 주소(기본)
        let (code, err) = e.check().await?;
        ensure(
            e.bad().get("0.2.0").is_none(),
            &format!("PES 가 끊겼을 뿐인데 bad-versions: {} / {err}", e.bad()),
        )?;
        ensure(
            !err.contains("rollback"),
            &format!("PES 가 끊겼을 뿐인데 되돌림: {err}"),
        )?;
        ensure(code == 2, &format!("기다림(2)이 아님: {code} {err}"))?;
        ensure(
            e.bin_version().await? == "rust-0.2.0",
            "bin 이 새 판이 아님",
        )?;
        ensure(
            e.state()?["phase"] == "health_wait",
            &format!("phase {}", e.state()?["phase"]),
        )?;
        // PES 가 돌아옴 → 다음 실행이 정리 단계에서 건강 확인을 마저 한다
        std::fs::write(e.home.join("fake-pes-up"), b"1")?;
        let (code2, err2) = e.check().await?;
        ensure(code2 == 0, &format!("PES 돌아온 뒤: {code2} {err2}"))?;
        ensure(
            e.state()?["phase"] == "done",
            &format!("phase {}", e.state()?["phase"]),
        )?;
        ensure(
            running_version(&e.layout()).await.as_deref() == Some("rust-0.2.0"),
            "새 판이 돌지 않음",
        )?;
        ensure(e.bad().get("0.2.0").is_none(), "bad-versions")?;
        Ok(())
    }

    /// (재검수 1) 업데이터는 PES 에 닿는데 새 판만 「PES 에 닿지 않음(offline)」이라고 하면 3번까지만 미루고, 그다음은 판 탓(not_ready)으로 되돌린다
    async fn u25_offline_wait_is_bounded(k: &Keys) -> Result<()> {
        let e = Env::new(k, "ok").await?;
        e.publish(k, "0.2.0", "offline", Pub::default())?;
        for i in 1..=3 {
            let (code, err) = e.check_pes_up().await?;
            ensure(
                code == 2 && err.contains("pes_unreachable"),
                &format!("{i}번째: 기다림이 아님 {code} {err}"),
            )?;
            ensure(
                e.bad().get("0.2.0").is_none(),
                &format!("{i}번째: bad-versions"),
            )?;
        }
        let (code, err) = e.check_pes_up().await?;
        ensure(
            code == 1 && err.contains("not_ready") && err.contains("rollback ok"),
            &format!("4번째: 되돌리지 않음 {code} {err}"),
        )?;
        ensure(
            e.bad()["0.2.0"]["reason"] == "not_ready",
            "bad-versions not_ready 아님",
        )?;
        ensure(
            running_version(&e.layout()).await.as_deref() == Some("rust-0.1.0"),
            "옛 판이 돌지 않음",
        )?;
        Ok(())
    }

    /// (재검수 3 · 1) PES 앞단이 5xx(점검 중 502 등)로 답하면 PES 에 닿은 것이 아니다 — 새 판이 offline 이어도 몇 번이든 기다리고 bad 로 적지 않는다
    async fn u33_pes_5xx_is_unreachable(k: &Keys) -> Result<()> {
        let e = Env::new(k, "ok").await?;
        e.publish(k, "0.2.0", "offline", Pub::default())?;
        for i in 1..=4 {
            let (code, err) = e.check_pes_at("pes502").await?;
            ensure(
                code == 2 && err.contains("pes_unreachable"),
                &format!("{i}번째: PES 가 502 인데 기다림이 아님 {code} {err}"),
            )?;
            ensure(
                e.bad().get("0.2.0").is_none(),
                &format!("{i}번째: PES 가 502 인데 bad-versions {}", e.bad()),
            )?;
        }
        ensure(
            e.bin_version().await? == "rust-0.2.0",
            "PES 가 502 인데 되돌림",
        )?;
        Ok(())
    }

    /// (재검수 3 · 2) 새 판도 PES 가 낮다고 하면(update_required → outdated) 막힘(blocked)처럼 끝없이 기다리지 않는다 —
    /// 깐 것으로 끝내고(bad 아님) 바로 더 새 판을 확인한다. 더 새 판이 있으면 같은 실행에서 그 판으로 바꾼다
    async fn u34_outdated_new_version_looks_for_newer(k: &Keys) -> Result<()> {
        let e = Env::new(k, "ok").await?;
        e.publish(k, "0.2.0", "outdated", Pub::default())?;
        let base = e.base.to_string();
        let mut c = tokio::process::Command::new(env!("CARGO_BIN_EXE_pes-bridge-update"));
        c.kill_on_drop(true)
            .args(["check", "--now"])
            .env("PES_UPDATE_HOME", &e.home)
            .env("PES_UPDATE_URL", &e.url)
            .env("PES_UPDATE_SERVICE", "direct")
            .env("PES_UPDATE_READY_SEC", "8")
            .env("PES_UPDATE_STABLE_SEC", "3")
            .env("PES_BASE", &base)
            .env("PES_UPDATE_TEST_PUBKEY", &e.pk)
            .env_remove("PES_BRIDGE_NO_UPDATE")
            .env_remove("PES_UPDATE_TEST_CRASH_AT")
            .env_remove("PES_UPDATE_LOG");
        let child = c.output();
        let swapped = async {
            // 0.2.0 으로 바꾼 뒤(준비 확인 8초 동안) 0.3.0 을 낸다
            let until = Instant::now() + Duration::from_secs(20);
            while Instant::now() < until {
                if e.bin_version().await.ok().as_deref() == Some("rust-0.2.0") {
                    return e.publish(k, "0.3.0", "ok", Pub::default()).map(|()| true);
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
            Ok(false)
        };
        let (o, swapped) = tokio::join!(child, swapped);
        let o = o?;
        let err = String::from_utf8_lossy(&o.stderr).into_owned();
        ensure(swapped?, &format!("0.2.0 으로 바꾸지 않음: {err}"))?;
        ensure(
            e.bad().get("0.2.0").is_none(),
            &format!(
                "판이 낮다는 것은 깨진 판이 아닌데 bad-versions: {} / {err}",
                e.bad()
            ),
        )?;
        ensure(
            !err.contains("rollback"),
            &format!("판이 낮다고 되돌림: {err}"),
        )?;
        ensure(
            o.status.code() == Some(0),
            &format!("종료 코드 {:?}: {err}", o.status.code()),
        )?;
        ensure(
            e.bin_version().await? == "rust-0.3.0",
            &format!("더 새 판(0.3.0)을 확인하지 않음: {err}"),
        )?;
        ensure(
            e.state()?["phase"] == "done",
            &format!("phase {}", e.state()?["phase"]),
        )?;
        ensure(
            running_version(&e.layout()).await.as_deref() == Some("rust-0.3.0"),
            "0.3.0 이 돌지 않음",
        )?;
        Ok(())
    }

    /// (재검수 3 · 3) 붙은 계정이 없거나 키가 죽어(unlinked) 준비되지 못한 새 판은 판 탓이 아니다 — 깐 것으로 끝내고 bad 로 적지 않는다.
    /// 다만 교체 전 판은 알림에 붙어 있었는데 새 판만 unlinked 면 판 탓으로 되돌린다
    async fn u35_unlinked_is_not_the_versions_fault(k: &Keys) -> Result<()> {
        let e = Env::new(k, "ok").await?;
        e.publish(k, "0.2.0", "unlinked", Pub::default())?;
        let (code, err) = e.check_pes_up().await?;
        ensure(
            code == 0 && !err.contains("rollback"),
            &format!("계정이 없을 뿐인데: {code} {err}"),
        )?;
        ensure(
            e.bad().get("0.2.0").is_none(),
            &format!("계정이 없을 뿐인데 bad-versions: {}", e.bad()),
        )?;
        ensure(
            e.state()?["phase"] == "done",
            &format!("phase {}", e.state()?["phase"]),
        )?;
        ensure(
            e.bin_version().await? == "rust-0.2.0",
            "bin 이 새 판이 아님",
        )?;
        // 다음 판도 그대로 받는다(앞 판을 건너뛰지 않는다)
        e.publish(k, "0.3.0", "unlinked", Pub::default())?;
        let (code1, err1) = e.check_pes_up().await?;
        ensure(
            code1 == 0 && e.bin_version().await? == "rust-0.3.0",
            &format!("다음 판: {code1} {err1}"),
        )?;
        // 옛 판은 붙어 있었는데 새 판만 연결이 없다 — 판 탓
        let e2 = Env::new(k, "live").await?;
        e2.publish(k, "0.2.0", "unlinked", Pub::default())?;
        let (code2, err2) = e2.check_pes_up().await?;
        ensure(
            code2 == 1 && err2.contains("rollback ok"),
            &format!("붙어 있던 계정이 새 판에서 끊겼는데 받아 줌: {code2} {err2}"),
        )?;
        Ok(())
    }

    /// (브리지 재검수 4 · A) 교체 전 판은 계정을 읽어 돌리고 있었는데(accounts > 0) PES 가 끊겨 알림에는 못 붙었다 —
    /// 새 판만 unlinked(계정 폴더 · 토큰을 못 읽음)면 판 탓으로 되돌린다. 옛 판도 키가 죽어 unlinked 였으면 판 탓 아님
    async fn u36_unlinked_after_old_had_accounts(k: &Keys) -> Result<()> {
        let e = Env::new(k, "acct_offline").await?;
        e.publish(k, "0.2.0", "unlinked", Pub::default())?;
        let (code, err) = e.check_pes_up().await?;
        ensure(
            code == 1 && err.contains("rollback ok"),
            &format!("옛 판은 계정을 읽었는데 새 판만 계정이 없다는데 받아 줌: {code} {err}"),
        )?;
        ensure(
            e.bin_version().await? == "rust-0.1.0",
            "bin 이 옛 판으로 돌아오지 않음",
        )?;
        let e2 = Env::new(k, "acct_dead").await?;
        e2.publish(k, "0.2.0", "unlinked", Pub::default())?;
        let (code2, err2) = e2.check_pes_up().await?;
        ensure(
            code2 == 0 && !err2.contains("rollback"),
            &format!("옛 판도 일할 계정이 없었는데 판 탓으로 봄: {code2} {err2}"),
        )?;
        Ok(())
    }

    /// (브리지 재검수 4 · B) 교체 전 판은 PES 가 받아 알림에 붙어 있었는데 새 판만 「판이 낮다」(outdated) — 새 판의 판 글자 고장으로 되돌린다
    async fn u37_outdated_after_old_was_live(k: &Keys) -> Result<()> {
        let e = Env::new(k, "live").await?;
        e.publish(k, "0.2.0", "outdated", Pub::default())?;
        let (code, err) = e.check_pes_up().await?;
        ensure(
            code == 1 && err.contains("rollback ok"),
            &format!("옛 판은 받았는데 새 판만 낮다는데 받아 줌: {code} {err}"),
        )?;
        ensure(
            e.bin_version().await? == "rust-0.1.0",
            "bin 이 옛 판으로 돌아오지 않음",
        )?;
        Ok(())
    }

    /// (브리지 재검수 4 · C) 깐 판도 낮다고 해 바로 다시 확인했는데 그 확인이 실패했다(배포 서버 고장) —
    /// 앞의 설치는 성공으로 남고(종료 코드 0), 다시 확인의 실패는 따로 기록한다
    async fn u38_recheck_failure_keeps_install_ok(k: &Keys) -> Result<()> {
        let e = Env::new(k, "ok").await?;
        e.publish(k, "0.2.0", "outdated", Pub::default())?;
        let base = e.base.to_string();
        let mut c = tokio::process::Command::new(env!("CARGO_BIN_EXE_pes-bridge-update"));
        c.kill_on_drop(true)
            .args(["check", "--now"])
            .env("PES_UPDATE_HOME", &e.home)
            .env("PES_UPDATE_URL", &e.url)
            .env("PES_UPDATE_SERVICE", "direct")
            .env("PES_UPDATE_READY_SEC", "8")
            .env("PES_UPDATE_STABLE_SEC", "3")
            .env("PES_BASE", &base)
            .env("PES_UPDATE_TEST_PUBKEY", &e.pk)
            .env_remove("PES_BRIDGE_NO_UPDATE")
            .env_remove("PES_UPDATE_TEST_CRASH_AT")
            .env_remove("PES_UPDATE_LOG");
        let child = c.output();
        let broke = async {
            // 0.2.0 으로 바꾼 뒤(준비 확인 동안) 배포 서버가 고장 난다 — 다시 확인은 목록을 받지 못한다
            let until = Instant::now() + Duration::from_secs(20);
            while Instant::now() < until {
                if e.bin_version().await.ok().as_deref() == Some("rust-0.2.0") {
                    if let Ok(mut g) = e.files.lock() {
                        for it in g.values_mut() {
                            it.status = 500;
                        }
                    }
                    return true;
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
            false
        };
        let (o, broke) = tokio::join!(child, broke);
        let o = o?;
        let err = String::from_utf8_lossy(&o.stderr).into_owned();
        ensure(broke, &format!("0.2.0 으로 바꾸지 않음: {err}"))?;
        ensure(
            o.status.code() == Some(0),
            &format!("깐 것은 성공인데 종료 코드 {:?}: {err}", o.status.code()),
        )?;
        ensure(
            err.contains("check fail"),
            &format!("다시 확인의 실패를 기록하지 않음: {err}"),
        )?;
        ensure(
            e.bin_version().await? == "rust-0.2.0",
            &format!("깐 판이 그대로가 아님: {err}"),
        )?;
        Ok(())
    }

    /// (재검수 4) 옛 브리지가 끝내라는 말을 듣지 않고 우리 설치의 프로세스로도 확인되지 않으면(강제로 끄지 않음) —
    /// 말없이 넘어가지 않고 교체 실패로 적는다. bin 은 옛 판으로 되돌리고(판 탓 아님 · bad 없음) 옛 프로세스는 그대로 일한다
    async fn u26_old_refuses_to_stop(k: &Keys) -> Result<()> {
        let mut e = Env::new(k, "ok").await?;
        let other = e.home.join("elsewhere").join("pes-bridge");
        e.restart_old_at(&other, "noexit").await?;
        let pid0 = e.old;
        e.publish(k, "0.2.0", "ok", Pub::default())?;
        let (code, err) = e
            .updater(&["check", "--now"], &[("PES_UPDATE_STOP_SEC", "2")], true)
            .await?;
        ensure(
            code == 1 && err.contains("swap fail"),
            &format!("끝나지 않은 옛 판을 말없이 넘김: {code} {err}"),
        )?;
        ensure(
            e.bin_version().await? == "rust-0.1.0",
            "bin 이 옛 판으로 돌아오지 않음",
        )?;
        ensure(
            e.bad().get("0.2.0").is_none(),
            &format!("판 탓이 아닌데 bad-versions: {}", e.bad()),
        )?;
        let h = health(&e.layout()).await;
        ensure(
            h.as_ref().map(|h| h.pid) == pid0 && h.is_some_and(|h| !h.draining),
            "옛 프로세스가 그대로 일하지 않음(drain 풀림)",
        )?;
        ensure(
            e.state()?["phase"] == "failed",
            &format!("phase {}", e.state()?["phase"]),
        )?;
        Ok(())
    }

    /// (재검수 4) 실행 경로 비교는 정규화한다 — /var 와 /private/var(심볼릭 링크)처럼 같은 파일을 다른 경로로 켠 브리지도 우리 것
    async fn u27_stop_matches_canonical_path(k: &Keys) -> Result<()> {
        let mut e = Env::new(k, "ok").await?;
        // 설치 폴더를 가리키는 심볼릭 링크(alias → bridge)로 켠다 — 실행 줄의 경로 글자는 설치 폴더 bin/ 과 다르다
        let alias = e.home.with_file_name("alias");
        std::os::unix::fs::symlink(&e.home, &alias)?;
        let via = alias.join("bin").join("pes-bridge");
        e.restart_old_at(&via, "noexit").await?;
        e.publish(k, "0.2.0", "ok", Pub::default())?;
        let (code, err) = e
            .updater(&["check", "--now"], &[("PES_UPDATE_STOP_SEC", "2")], true)
            .await?;
        ensure(
            code == 0,
            &format!("정규화한 경로의 옛 판을 끄지 못함: {code} {err}"),
        )?;
        let old = e.old.ok_or_else(|| anyhow!("옛 pid 없음"))?;
        ensure(
            !pes_update_core::proc::pid_alive(old),
            &format!("옛 프로세스 {old} 가 아직 돎(우리 것으로 알아보지 못해 끄지 않음): {err}"),
        )?;
        ensure(
            running_version(&e.layout()).await.as_deref() == Some("rust-0.2.0"),
            "새 판이 돌지 않음",
        )?;
        Ok(())
    }

    /// (재검수 5 · ticket-23 3번 짝) 브리지가 쓴 「지금 확인」 표시(run/check-now)가 있으면 업데이터는 흩기(0~300초) 없이 바로 확인하고 표시를 지운다
    async fn u28_check_now_marker(k: &Keys) -> Result<()> {
        let e = Env::new(k, "ok").await?;
        let l = e.layout();
        e.publish(k, "0.2.0", "ok", Pub::default())?;
        let mark = l.run().join("check-now");
        std::fs::write(&mark, b"")?;
        // --now 없이(launchd 가 깨운 것처럼) — 표시가 없으면 흩기를 탄다
        let r =
            tokio::time::timeout(Duration::from_secs(40), e.updater(&["check"], &[], true)).await;
        let (code, err) =
            r.map_err(|_| anyhow!("40초 안에 끝나지 않음 — 표시를 보고도 흩기를 탐"))??;
        ensure(code == 0, &format!("{code} {err}"))?;
        ensure(!mark.exists(), "확인한 뒤에도 표시가 남음")?;
        ensure(e.bin_version().await? == "rust-0.2.0", "바로 확인하지 않음")?;
        ensure(
            l.check_now() == mark,
            "update-core Layout::check_now 가 run/check-now 가 아님",
        )?;
        Ok(())
    }

    /// (재검수 6) 브리지가 켜져 있는데 제어 창구가 없으면(열지 못함 · control.json 없음) 「꺼져 있음」으로 보고 바꾸지 않는다 — 쉬는지 물을 수 없으니 기다린다
    async fn u29_running_without_control(k: &Keys) -> Result<()> {
        let e = Env::new(k, "ok").await?;
        let l = e.layout();
        std::fs::remove_file(l.control_json())?;
        e.publish(k, "0.2.0", "ok", Pub::default())?;
        let (code, err) = e.check().await?;
        ensure(
            code == 2 && err.contains("no_response"),
            &format!("켜져 있는 브리지를 꺼진 것으로 봄: {code} {err}"),
        )?;
        ensure(
            e.bin_version().await? == "rust-0.1.0",
            "제어 창구 없이 bin 을 바꿈",
        )?;
        ensure(
            e.old.is_some_and(pes_update_core::proc::pid_alive),
            "옛 브리지가 끝남",
        )?;
        Ok(())
    }

    /// (재검수 6) 업데이터 자신 갱신은 업데이터가 서명을 확인할 때 따라간 릴리스 주소를 쓴다 — latest 를 다시 따라가 다른 릴리스와 섞지 않는다
    async fn u30_self_update_uses_resolved_release(k: &Keys) -> Result<()> {
        let mut e = Env::new(k, "ok").await?;
        e.publish(
            k,
            "0.2.0",
            "ok",
            Pub {
                updater: Some(("0.2.0", "ok")),
                ..Pub::default()
            },
        )?;
        e.url = format!("{}latest/manifest.json", e.base);
        let (code, err) = e.check().await?;
        ensure(code == 0, &format!("{code} {err}"))?;
        // 이제 latest 는 없는 릴리스(v3)를 가리킨다
        let trust = Trust::from_keys(&[&e.pk]).map_err(|f| anyhow!("{f}"))?;
        let o = update_updater(&e.layout(), &trust, &e.url)
            .await
            .map_err(|f| anyhow!("{f}"))?;
        ensure(
            o == UpdaterOutcome::Updated {
                from: "0.1.0".into(),
                to: "0.2.0".into(),
            },
            &format!("{o:?}"),
        )?;
        Ok(())
    }

    /// (재검수 6) prev/version.txt 를 읽지 못하면 그 까닭(파일 오류)을 적는다 — 「판이 다르다」로 잘못 알리지 않는다
    async fn u31_prev_version_unreadable(k: &Keys) -> Result<()> {
        let e = Env::new(k, "ok").await?;
        let l = e.layout();
        e.publish(k, "0.2.0", "die", Pub::default())?;
        let (code, err) = e
            .updater(
                &["check", "--now"],
                &[("PES_UPDATE_TEST_CRASH_AT", "swapped")],
                true,
            )
            .await?;
        ensure(code == 9, &format!("시험 멈춤이 안 됨 {code} {err}"))?;
        std::fs::remove_file(l.prev_version())?;
        let (code2, err2) = e.check_pes_up().await?;
        ensure(
            code2 == 1 && err2.contains("prev/version.txt 를 읽지 못했어요"),
            &format!("파일 오류를 알리지 않음: {code2} {err2}"),
        )?;
        Ok(())
    }

    /// (재검수 6) 정리 단계가 bin 을 prev 로 되살렸는데 옛 판이 준비되지 않으면 말없이 넘어가지 않고 알린다(old_also_down 사건)
    async fn u32_recover_old_not_ready(k: &Keys) -> Result<()> {
        let e = Env::new(k, "ok").await?;
        let l = e.layout();
        e.publish(k, "0.2.0", "ok", Pub::default())?;
        let (code, err) = e
            .updater(
                &["check", "--now"],
                &[("PES_UPDATE_TEST_CRASH_AT", "swapped")],
                true,
            )
            .await?;
        ensure(code == 9, &format!("시험 멈춤이 안 됨 {code} {err}"))?;
        std::fs::remove_file(l.bridge_bin())?;
        // 되살릴 옛 판이 켜자마자 죽는다
        put_exe(&l.prev_bridge(), &script("fake-bridge", "0.1.0", "die")?)?;
        let (_code2, err2) = e.check().await?;
        ensure(
            err2.contains("recover fail old_also_down"),
            &format!("옛 판 준비 실패를 알리지 않음: {err2}"),
        )?;
        let n = e.state()?["events"].as_array().map_or(0, |a| {
            a.iter().filter(|v| v["kind"] == "old_also_down").count()
        });
        ensure(n >= 1, "old_also_down 사건 없음")?;
        Ok(())
    }

    type TestFn = for<'a> fn(
        &'a Keys,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = Result<()>> + 'a>,
    >;

    macro_rules! tests {
        ($($f:ident),* $(,)?) => { vec![$((stringify!($f), (|k| Box::pin($f(k))) as TestFn)),*] };
    }

    pub fn run_all(filter: Option<&str>) -> i32 {
        let Ok(rt) = tokio::runtime::Runtime::new() else {
            return 3;
        };
        let keys = match (
            minisign::KeyPair::generate_unencrypted_keypair(),
            minisign::KeyPair::generate_unencrypted_keypair(),
        ) {
            (Ok(main), Ok(other)) => Keys { main, other },
            _ => return 3,
        };
        let all = tests![
            u01_normal,
            u02_bad_sig,
            u03_key_and_comment,
            u04_hash_size_net,
            u05_not_newer,
            u06_platform_schema,
            u07_busy_then_apply,
            u08_broken_new,
            u08b_live,
            u09_newer_after_bad,
            u10_crash_midway,
            u11_lock,
            u13_updater_self,
            u14_needs_reinstall,
            u17_rollback_under_keepalive,
            release_check_script,
            release_config,
            u18_preswap_failure,
            u19_prev_mismatch,
            u20_bridge_was_off,
            u21_bin_missing_after_crash,
            u22_old_was_not_ready,
            u23_latest_resolved_once,
            u24_pes_down_at_swap,
            u25_offline_wait_is_bounded,
            u26_old_refuses_to_stop,
            u27_stop_matches_canonical_path,
            u28_check_now_marker,
            u29_running_without_control,
            u30_self_update_uses_resolved_release,
            u31_prev_version_unreadable,
            u32_recover_old_not_ready,
            u33_pes_5xx_is_unreachable,
            u34_outdated_new_version_looks_for_newer,
            u35_unlinked_is_not_the_versions_fault,
            u36_unlinked_after_old_had_accounts,
            u37_outdated_after_old_was_live,
            u38_recheck_failure_keeps_install_ok,
            u15_production_trust,
            u16_no_secrets,
            repo_no_secret_key,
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
                    println!(
                        "test {name} ... FAILED ({:.1}s)\n    {e:#}",
                        t.elapsed().as_secs_f32()
                    );
                }
            }
        }
        println!(
            "\ntest result: {}. {pass} passed; {fail} failed",
            if fail == 0 { "ok" } else { "FAILED" }
        );
        i32::from(fail > 0)
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    #[cfg(unix)]
    {
        match args.get(1).map(String::as_str) {
            Some("fake-bridge") if args.len() >= 5 => {
                std::process::exit(t::fake_bridge(&args[2], &args[3], &args[5..]))
            }
            Some("fake-updater") if args.len() >= 5 => {
                std::process::exit(t::fake_updater(&args[2], &args[3], &args[4], &args[5..]))
            }
            _ => {}
        }
        // cargo test 가 주는 --nocapture 등은 건너뛰고, 첫 일반 인자를 이름 거르개로
        let filter = args
            .iter()
            .skip(1)
            .find(|a| !a.starts_with('-'))
            .map(String::as_str);
        std::process::exit(t::run_all(filter));
    }
    #[cfg(not(unix))]
    {
        let _ = args;
        println!("업데이터 시험은 유닉스(macOS)에서만 돈다 — Windows 는 설계 11-4 수동 확인");
    }
}
