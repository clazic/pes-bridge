//! 브리지 로컬 제어 창구(설계 5-2). 브리지가 127.0.0.1 에 열고, 업데이터가 쉬는지 묻고(drain) 끝내라(exit)고 한다.
//! - run/control.json: {port, token, pid, version, started_at}, 권한 0600. 요청마다 x-pes-control-token 머리글 필수.
//! - GET /control/health · POST /control/drain {ttl_sec} · POST /control/undrain · POST /control/exit(drain 중일 때만)
//! - drain 은 ttl 이 지나면 저절로 풀린다(업데이터가 도중에 죽어도 브리지가 영영 일을 안 받는 일이 없게).
use crate::layout::Layout;
use axum::Json;
use axum::Router;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub const TOKEN_HEADER: &str = "x-pes-control-token";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ControlInfo {
    pub port: u16,
    pub token: String,
    pub pid: u32,
    pub version: String,
    pub started_at: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Health {
    pub version: String,
    pub pid: u32,
    /// starting · ready · degraded · offline · blocked · outdated · unlinked(RunState::name)
    pub state: String,
    pub busy: usize,
    pub draining: bool,
    #[serde(default)]
    pub accounts: usize,
    #[serde(default)]
    pub live_connected: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunState {
    Starting = 0,
    Ready = 1,
    Degraded = 2,
    /// 아직 준비되지 않았고 PES 에 닿지 않음(컴퓨터 확인 · 알림 연결 실패)
    Offline = 3,
    /// 아직 준비되지 않았고 PES 가 이 컴퓨터를 막음(사람이 막음 — 업데이터는 제한 없이 기다린다)
    Blocked = 4,
    /// 아직 준비되지 않았고 PES 가 이 판이 낮다고 함(update_required) — 판이 깨진 것이 아니다. 업데이터는 더 새 판을 찾는다
    Outdated = 5,
    /// 아직 준비되지 않았고 일할 계정이 없음(붙은 계정 없음 · 로그인 기다림 · 키가 죽음) — 판 탓이 아니다
    Unlinked = 6,
}

impl RunState {
    fn from_u8(v: u8) -> Self {
        match v {
            1 => RunState::Ready,
            2 => RunState::Degraded,
            3 => RunState::Offline,
            4 => RunState::Blocked,
            5 => RunState::Outdated,
            6 => RunState::Unlinked,
            _ => RunState::Starting,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            RunState::Ready => "ready",
            RunState::Degraded => "degraded",
            RunState::Offline => "offline",
            RunState::Blocked => "blocked",
            RunState::Outdated => "outdated",
            RunState::Unlinked => "unlinked",
            RunState::Starting => "starting",
        }
    }

    /// 제어 창구 글자 → 상태(모르는 글자는 starting — 준비됨으로 치지 않는다)
    pub fn parse(s: &str) -> Self {
        match s {
            "ready" => RunState::Ready,
            "degraded" => RunState::Degraded,
            "offline" => RunState::Offline,
            "blocked" => RunState::Blocked,
            "outdated" => RunState::Outdated,
            "unlinked" => RunState::Unlinked,
            _ => RunState::Starting,
        }
    }
}

impl Health {
    pub fn run_state(&self) -> RunState {
        RunState::parse(&self.state)
    }
}

struct Inner {
    busy: usize,
    drain_until: Option<Instant>,
}

/// 브리지 쪽 상태. 일을 시작할 때 work() 로 「바쁨」 표를 받고, 끝나면 표가 사라지며 풀린다.
pub struct Control {
    version: String,
    token: String,
    state: AtomicU8,
    live: AtomicBool,
    accounts: std::sync::atomic::AtomicUsize,
    inner: Mutex<Inner>,
    exit: tokio::sync::Notify,
    exit_flag: AtomicBool,
}

/// 「바쁨」 표 — 놓으면 바쁨이 하나 준다
pub struct Busy {
    ctrl: Arc<Control>,
}

impl Drop for Busy {
    fn drop(&mut self) {
        if let Ok(mut g) = self.ctrl.inner.lock() {
            g.busy = g.busy.saturating_sub(1);
        }
    }
}

impl Control {
    pub fn new(version: &str) -> Arc<Self> {
        let mut b = [0u8; 32];
        for x in &mut b {
            *x = rand::random();
        }
        Arc::new(Self {
            version: version.to_string(),
            token: hex::encode(b),
            state: AtomicU8::new(RunState::Starting as u8),
            live: AtomicBool::new(false),
            accounts: std::sync::atomic::AtomicUsize::new(0),
            inner: Mutex::new(Inner {
                busy: 0,
                drain_until: None,
            }),
            exit: tokio::sync::Notify::new(),
            exit_flag: AtomicBool::new(false),
        })
    }

    pub fn set_state(&self, s: RunState) {
        self.state.store(s as u8, Ordering::SeqCst);
    }
    pub fn state(&self) -> RunState {
        RunState::from_u8(self.state.load(Ordering::SeqCst))
    }
    pub fn set_live(&self, v: bool) {
        self.live.store(v, Ordering::SeqCst);
    }
    pub fn set_accounts(&self, n: usize) {
        self.accounts.store(n, Ordering::SeqCst);
    }

    fn draining_locked(g: &mut Inner) -> bool {
        match g.drain_until {
            Some(t) if Instant::now() < t => true,
            Some(_) => {
                g.drain_until = None;
                false
            }
            None => false,
        }
    }

    pub fn draining(&self) -> bool {
        self.inner
            .lock()
            .map(|mut g| Self::draining_locked(&mut g))
            .unwrap_or(true)
    }

    /// 새 일을 시작해도 되면 「바쁨」 표. drain 중이면 None — 일을 시작하지 않는다.
    pub fn work(self: &Arc<Self>) -> Option<Busy> {
        let mut g = self.inner.lock().ok()?;
        if Self::draining_locked(&mut g) {
            return None;
        }
        g.busy += 1;
        drop(g);
        // clone: Arc — 표가 살아 있는 동안 같은 상태를 가리킨다
        Some(Busy {
            ctrl: Arc::clone(self),
        })
    }

    /// 쉬는 중이면 drain 을 걸고 Ok, 바쁘면 Err(바쁨 수)
    pub fn drain(&self, ttl: Duration) -> Result<(), usize> {
        let mut g = self.inner.lock().map_err(|_| 1usize)?;
        if g.busy > 0 {
            return Err(g.busy);
        }
        g.drain_until = Some(Instant::now() + ttl);
        Ok(())
    }

    pub fn undrain(&self) {
        if let Ok(mut g) = self.inner.lock() {
            g.drain_until = None;
        }
    }

    pub fn health(&self) -> Health {
        let (busy, draining) = self
            .inner
            .lock()
            .map(|mut g| (g.busy, Self::draining_locked(&mut g)))
            .unwrap_or((0, false));
        Health {
            version: self.version.to_string(),
            pid: std::process::id(),
            state: self.state().name().to_string(),
            busy,
            draining,
            accounts: self.accounts.load(Ordering::SeqCst),
            live_connected: self.live.load(Ordering::SeqCst),
        }
    }

    /// 업데이터가 /control/exit 를 부를 때까지 기다린다
    pub async fn exit_requested(&self) {
        loop {
            let n = self.exit.notified();
            if self.exit_flag.load(Ordering::SeqCst) {
                return;
            }
            n.await;
        }
    }
}

fn authed(c: &Control, h: &HeaderMap) -> bool {
    h.get(TOKEN_HEADER)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|t| t == c.token)
}

fn deny() -> Response {
    (StatusCode::UNAUTHORIZED, Json(json!({"error": "token"}))).into_response()
}

async fn health(State(c): State<Arc<Control>>, h: HeaderMap) -> Response {
    if !authed(&c, &h) {
        return deny();
    }
    Json(c.health()).into_response()
}

#[derive(Deserialize)]
struct DrainBody {
    #[serde(default)]
    ttl_sec: Option<u64>,
}

async fn drain(State(c): State<Arc<Control>>, h: HeaderMap, body: axum::body::Bytes) -> Response {
    if !authed(&c, &h) {
        return deny();
    }
    let ttl = serde_json::from_slice::<DrainBody>(&body)
        .ok()
        .and_then(|b| b.ttl_sec)
        .unwrap_or(600)
        .clamp(1, 3600);
    match c.drain(Duration::from_secs(ttl)) {
        Ok(()) => Json(json!({"ok": true})).into_response(),
        Err(n) => (StatusCode::CONFLICT, Json(json!({"ok": false, "busy": n}))).into_response(),
    }
}

async fn undrain(State(c): State<Arc<Control>>, h: HeaderMap) -> Response {
    if !authed(&c, &h) {
        return deny();
    }
    c.undrain();
    Json(json!({"ok": true})).into_response()
}

/// exit 답을 보낸 뒤 끝내라고 알리기까지
const EXIT_AFTER: Duration = Duration::from_millis(300);

async fn exit(State(c): State<Arc<Control>>, h: HeaderMap) -> Response {
    if !authed(&c, &h) {
        return deny();
    }
    if !c.draining() {
        return (
            StatusCode::CONFLICT,
            Json(json!({"ok": false, "error": "not_draining"})),
        )
            .into_response();
    }
    // 답을 먼저 보내고 조금 뒤에 끝내라고 알린다 — 바로 알리면 브리지가 답을 보내기 전에 끝나
    // 업데이터가 답 대신 RST(Windows os error 10054)를 받는다(FIX-bridge-win-2, d 첫 실행 exit_while_waiting_for_computer)
    // clone: Arc — 답과 따로 도는 알림 작업이 같은 제어 상태를 쓴다
    let c2 = Arc::clone(&c);
    tokio::spawn(async move {
        tokio::time::sleep(EXIT_AFTER).await;
        c2.exit_flag.store(true, Ordering::SeqCst);
        c2.exit.notify_waiters();
    });
    Json(json!({"ok": true})).into_response()
}

/// 제어 창구를 열고 run/control.json 을 쓴다. 못 쓰면 Err — 업데이터가 쉬는지 물을 수 없으니 알린다.
pub async fn serve(ctrl: &Arc<Control>, layout: &Layout) -> anyhow::Result<ControlInfo> {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let port = listener.local_addr()?.port();
    let info = ControlInfo {
        port,
        token: ctrl.token.to_string(),
        pid: std::process::id(),
        version: ctrl.version.to_string(),
        started_at: crate::now(),
    };
    let app = Router::new()
        .route("/control/health", get(health))
        .route("/control/drain", post(drain))
        .route("/control/undrain", post(undrain))
        .route("/control/exit", post(exit))
        // clone: Arc — 창구 작업과 브리지 본체가 같은 상태를 함께 쓴다
        .with_state(Arc::clone(ctrl));
    tokio::spawn(async move {
        if let Err(e) = axum::serve(listener, app).await {
            eprintln!("제어 창구가 멈췄어요 — {e}");
        }
    });
    let bytes = serde_json::to_vec(&info)?;
    crate::fsops::create_private_dir(&layout.run())?;
    crate::fsops::write_atomic(&layout.control_json(), &bytes, true)?;
    Ok(info)
}

/// 브리지가 끝날 때 — control.json 이 이 프로세스가 쓴 것이면 지운다(업데이터가 죽은 창구를 묻지 않게)
/// 지우지 못하면 Err — 부르는 쪽이 기록한다(남은 기록은 업데이터가 pid · 시작 시각으로 거른다)
pub fn remove_info(layout: &Layout) -> std::io::Result<()> {
    if read_info(layout).is_some_and(|i| i.pid == std::process::id()) {
        std::fs::remove_file(layout.control_json())?;
    }
    Ok(())
}

// ---- 업데이터 쪽 ----

pub fn read_info(layout: &Layout) -> Option<ControlInfo> {
    std::fs::read(layout.control_json())
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
}

pub enum DrainResult {
    Ok,
    Busy(usize),
}

pub struct Client {
    http: reqwest::Client,
    base: String,
    token: String,
    pub info: ControlInfo,
}

impl Client {
    pub fn new(info: ControlInfo) -> anyhow::Result<Self> {
        let http = reqwest::Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(5))
            .build()?;
        Ok(Self {
            http,
            base: format!("http://127.0.0.1:{}", info.port),
            token: info.token.to_string(),
            info,
        })
    }

    pub async fn health(&self) -> anyhow::Result<Health> {
        let r = self
            .http
            .get(format!("{}/control/health", self.base))
            .header(TOKEN_HEADER, &self.token)
            .send()
            .await?
            .error_for_status()?;
        Ok(r.json().await?)
    }

    pub async fn drain(&self, ttl_sec: u64) -> anyhow::Result<DrainResult> {
        let r = self
            .http
            .post(format!("{}/control/drain", self.base))
            .header(TOKEN_HEADER, &self.token)
            .json(&json!({"ttl_sec": ttl_sec}))
            .send()
            .await?;
        if r.status() == StatusCode::CONFLICT {
            let v: serde_json::Value = r.json().await.unwrap_or_default();
            let n = v
                .get("busy")
                .and_then(serde_json::Value::as_u64)
                .unwrap_or(1);
            return Ok(DrainResult::Busy(usize::try_from(n).unwrap_or(1)));
        }
        r.error_for_status()?;
        Ok(DrainResult::Ok)
    }

    pub async fn undrain(&self) -> anyhow::Result<()> {
        self.http
            .post(format!("{}/control/undrain", self.base))
            .header(TOKEN_HEADER, &self.token)
            .send()
            .await?
            .error_for_status()?;
        Ok(())
    }

    pub async fn exit(&self) -> anyhow::Result<()> {
        self.http
            .post(format!("{}/control/exit", self.base))
            .header(TOKEN_HEADER, &self.token)
            .send()
            .await?
            .error_for_status()?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// U12: drain 뒤 업데이터가 사라져도 ttl 이 지나면 다시 일을 받는다
    #[test]
    fn drain_expires() {
        let c = Control::new("rust-0.1.0");
        assert!(c.drain(Duration::from_millis(200)).is_ok());
        assert!(c.work().is_none());
        std::thread::sleep(Duration::from_millis(300));
        assert!(!c.draining());
        assert!(c.work().is_some());
    }

    #[test]
    fn busy_blocks_drain() {
        let c = Control::new("rust-0.1.0");
        let b = c.work();
        assert!(b.is_some());
        assert_eq!(c.drain(Duration::from_secs(5)), Err(1));
        drop(b);
        assert!(c.drain(Duration::from_secs(5)).is_ok());
        assert!(c.health().draining);
    }

    #[tokio::test]
    async fn http_roundtrip() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let l = Layout::new(dir.path().to_path_buf());
        let c = Control::new("rust-0.1.0");
        c.set_state(RunState::Ready);
        serve(&c, &l).await?;
        let info = read_info(&l).ok_or_else(|| anyhow::anyhow!("control.json 없음"))?;
        // clone: 틀린 토큰으로 한 번 더 묻는 시험용 사본
        let mut bad = info.clone();
        bad.token = "x".into();
        assert!(Client::new(bad)?.health().await.is_err());
        let cl = Client::new(info)?;
        let h = cl.health().await?;
        assert_eq!(h.state, "ready");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            // 9. run 폴더는 0700(control.json 토큰을 남이 못 보게)
            let mode = std::fs::metadata(l.run())?.permissions().mode() & 0o777;
            assert_eq!(mode, 0o700, "run 폴더 {mode:o}");
        }
        assert!(cl.exit().await.is_err(), "drain 전에는 exit 거절");
        assert!(matches!(cl.drain(60).await?, DrainResult::Ok));
        cl.exit().await?;
        tokio::time::timeout(Duration::from_secs(2), c.exit_requested()).await?;
        Ok(())
    }

    /// (재검수 6) control.json 을 지우지 못하면 Err 로 알린다(브리지가 로그에 적는다)
    /// 유닉스만: 폴더 권한(chmod)으로 지우기를 막아 본다 — Windows 는 같은 방법이 없다
    #[cfg(unix)]
    #[tokio::test]
    async fn remove_info_reports_failure() -> anyhow::Result<()> {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir()?;
        let l = Layout::new(dir.path().to_path_buf());
        let c = Control::new("rust-0.1.0");
        serve(&c, &l).await?;
        std::fs::set_permissions(l.run(), std::fs::Permissions::from_mode(0o500))?;
        let r = remove_info(&l);
        std::fs::set_permissions(l.run(), std::fs::Permissions::from_mode(0o700))?;
        assert!(r.is_err(), "지우지 못했는데 Ok");
        Ok(())
    }

    /// 10. 브리지가 끝날 때 자기 control.json 만 지운다(다른 프로세스가 새로 쓴 것은 두고)
    #[tokio::test]
    async fn remove_own_info_only() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let l = Layout::new(dir.path().to_path_buf());
        let c = Control::new("rust-0.1.0");
        serve(&c, &l).await?;
        assert!(l.control_json().is_file());
        remove_info(&l)?;
        assert!(!l.control_json().is_file(), "자기 control.json 이 남음");
        let other = ControlInfo {
            port: 1,
            token: "x".into(),
            pid: std::process::id().wrapping_add(1),
            version: "v".into(),
            started_at: 0,
        };
        crate::fsops::write_atomic(&l.control_json(), &serde_json::to_vec(&other)?, true)?;
        remove_info(&l)?;
        assert!(
            l.control_json().is_file(),
            "다른 프로세스의 control.json 을 지움"
        );
        Ok(())
    }
}
