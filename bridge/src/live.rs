//! PES 알림 웹소켓(GET /mcp/live) — 붙어 있다가 「일 생김」 알림이 오면 라운드 일을 확인한다(Node 브리지와 같은 방식).
//! 시간마다 돌지 않는다. 붙을 때 한 번 밀린 일(라운드 · 채팅 · 다듬기)을 확인한다.
//! 알림 갈래: 「<slug> chat」 → 채팅, 「<slug> polish」 → 다듬기, 「<slug> rag」(내 자료 다듬기)는 옮기지 않아 무시, 그 밖은 라운드.
use crate::log::line;
use crate::pes::{MeStatus, Pes};
use crate::ready::Ready;
use crate::updater::{Required, Updater};
use anyhow::{Context, Result};
use futures_util::{SinkExt, StreamExt};
use pes_update_core::control::RunState;
use serde_json::Value;
use std::time::Duration;
use tokio::sync::mpsc::Sender;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::HeaderValue;

/// 알림이 깨운 일 — 갈래마다 따로 돈다(한 계정이 라운드를 쓰는 동안에도 채팅에 답한다)
#[derive(Debug, PartialEq, Eq)]
pub enum Work {
    Round(String),
    Chat(String),
    Polish(String),
    /// 모델 목록 올리기(붙을 때 — Node 브리지 ws.onopen 의 sendModels)
    Models,
}

/// 알림의 stage 글 → 일 갈래(내 자료 다듬기는 None)
pub fn route(stage: &str) -> Option<Work> {
    if stage.ends_with(" chat") {
        Some(Work::Chat(stage.to_string()))
    } else if stage.ends_with(" polish") {
        Some(Work::Polish(stage.to_string()))
    } else if stage.ends_with(" rag") {
        None
    } else {
        Some(Work::Round(stage.to_string()))
    }
}

/// 알림 403 의 본문을 HTTP 로 다시 읽는다(웹소켓 손잡기 머리글을 같이 보내 PES 가 같은 길로 답하게) — update_required 면 그 안내
async fn late_required(pes: &Pes, key: &str, machine: &str) -> Option<Required> {
    let r = pes
        .http()
        .get(format!("{}/mcp/live", pes.base))
        .bearer_auth(key)
        .header("x-pes-device-id", machine)
        .header("x-pes-account", &pes.account.id)
        .header("connection", "Upgrade")
        .header("upgrade", "websocket")
        .header("sec-websocket-version", "13")
        .header("sec-websocket-key", "cGVzLWJyaWRnZS1sYXRlLTQwMw==")
        .timeout(Duration::from_secs(15))
        .send()
        .await
        .ok()?;
    if r.status().as_u16() != 403 {
        return None;
    }
    let v: Value = r.json().await.ok()?;
    Required::from_json(&v)
}

/// 한 번 붙어 끊길 때까지. 돌려주는 값: 다음에 붙기 전 기다릴 시간
async fn once(pes: &Pes, machine: &str, tx: &Sender<Work>, ready: &Ready) -> Result<Duration> {
    let key = pes.key().await?;
    let url = format!("{}/mcp/live", pes.base.replacen("http", "ws", 1));
    let mut req = url
        .into_client_request()
        .context("알림 주소가 맞지 않아요")?;
    let h = req.headers_mut();
    h.insert(
        "authorization",
        HeaderValue::from_str(&format!("Bearer {key}")).context("키 글자가 맞지 않아요")?,
    );
    if let Ok(v) = HeaderValue::from_str(machine) {
        h.insert("x-pes-device-id", v);
    }
    if let Ok(v) = HeaderValue::from_str(&pes.account.id) {
        h.insert("x-pes-account", v);
    }
    let (ws, _) = match tokio_tungstenite::connect_async(req).await {
        Ok(x) => x,
        Err(e) => {
            // 판이 낮으면 PES 는 403 + {reason: update_required, min, message} 로 답한다
            if let tokio_tungstenite::tungstenite::Error::Http(r) = &e
                && r.status().as_u16() == 403
            {
                let now = r
                    .body()
                    .as_deref()
                    .and_then(|b| serde_json::from_slice::<Value>(b).ok())
                    .as_ref()
                    .and_then(Required::from_json);
                // 본문이 머리글보다 늦게 오면 웹소켓 쪽은 본문 없이 끝난다 — 같은 요청을 HTTP 로 한 번 더 보내 본문까지 읽는다
                let req = match now {
                    Some(r) => Some(r),
                    None => late_required(pes, &key, machine).await,
                };
                if let Some(req) = req {
                    return Err(anyhow::Error::new(req));
                }
            }
            return Err(anyhow::Error::new(e).context("PES 알림에 붙지 못했어요"));
        }
    };
    line(&format!("[{}] PES 알림에 붙었어요", pes.account.id));
    // 업데이터 건강 확인의 「알림 연결」 — 끊기면 run 이 내린다.
    // 「준비됨」은 컴퓨터 확인(daemon::wait_allowed)을 통과하고 여기서 처음 붙었을 때 — 한 번 준비되면 끊겨도 준비됨으로 둔다(잠깐 끊김을 고장으로 보지 않게)
    ready.live(&pes.account.id, true);
    for w in [
        Work::Round("붙음 · 밀린 일 확인".to_string()),
        Work::Chat("붙음 · 밀린 채팅".to_string()),
        Work::Polish("붙음 · 밀린 다듬기".to_string()),
        Work::Models,
    ] {
        let _ = tx.send(w).await;
    }
    let (mut w, mut r) = ws.split();
    let mut ping = tokio::time::interval(Duration::from_secs(25));
    loop {
        tokio::select! {
            m = r.next() => match m {
                Some(Ok(Message::Text(t))) => {
                    if t.as_str() == "pong" { continue }
                    let Ok(v) = serde_json::from_str::<Value>(t.as_str()) else { continue };
                    if v.get("kind").and_then(Value::as_str) != Some("work") { continue }
                    let stage = v.get("stage").and_then(Value::as_str).unwrap_or_default();
                    line(&format!("[{}] 알림: {stage}", pes.account.id));
                    if let Some(w) = route(stage) { let _ = tx.send(w).await; }
                }
                Some(Ok(Message::Close(f))) => {
                    let code = f.as_ref().map(|x| u16::from(x.code)).unwrap_or(0);
                    let reason = f.as_ref().map(|x| x.reason.as_str().to_string()).unwrap_or_default();
                    if code == 4003 {
                        ready.not_ready(&pes.account.id, RunState::Blocked);
                        line(&format!("[{}] PES 관리자가 이 컴퓨터를 막아 연결이 끊겼어요 {reason} — 10분 뒤 다시 확인해요", pes.account.id));
                        return Ok(Duration::from_secs(600));
                    }
                    line(&format!("[{}] 알림 연결 끊김({code})", pes.account.id));
                    return Ok(Duration::from_secs(1));
                }
                Some(Ok(_)) => {}
                Some(Err(e)) => { line(&format!("[{}] 알림 연결 오류: {e}", pes.account.id)); return Ok(Duration::from_secs(1)) }
                None => return Ok(Duration::from_secs(1)),
            },
            _ = ping.tick() => {
                if w.send(Message::Text("ping".into())).await.is_err() { return Ok(Duration::from_secs(1)) }
            }
        }
    }
}

/// 끊기면 다시 붙는다(1초 ~ 60초, 막혔거나 판이 낮으면 10분 — 판이 낮으면 업데이터에 「지금 확인」을 부탁한다).
/// 붙지 못했을 때 PES 가 이 키를 받지 않으면(401) 토큰을 한 번 갱신해 보고, 안 되면(갱신 거절 · 갱신한 토큰도 401 ·
/// 다른 곳에서 새로 「허용」했거나 연결 취소) 죽은 키로 두드리지 않는다 — 다시 붙이라고 한 번 알리고 10분마다만 본다(Node 브리지 failed 와 같다).
pub async fn run(pes: &Pes, machine: &str, updater: &Updater, tx: Sender<Work>, ready: &Ready) {
    let mut retry: u32 = 0;
    let mut dead = false;
    // 바로 앞에서 401 때문에 토큰을 갱신했다 — 또 401 이면 갱신을 되풀이하지 않고 죽은 것으로 본다
    let mut refreshed = false;
    loop {
        let r = once(pes, machine, &tx, ready).await;
        ready.live(&pes.account.id, false);
        let err = match r {
            Ok(w) => {
                retry = 0;
                dead = false;
                refreshed = false;
                tokio::time::sleep(w).await;
                continue;
            }
            Err(e) => e,
        };
        // 아직 준비되기 전이면 왜 붙지 못했는지 알린다(업데이터가 판 탓인지 가린다). 준비된 뒤면 Ready 가 무시한다
        let err = match err.downcast::<Required>() {
            Ok(r) => {
                // 판이 낮다 — 막힘이 아니라 outdated(업데이터가 더 새 판을 찾는다)
                ready.not_ready(&pes.account.id, RunState::Outdated);
                updater.report(pes, &r).await;
                retry = 0;
                tokio::time::sleep(Duration::from_secs(600)).await;
                continue;
            }
            Err(e) => e,
        };
        let status = if err.downcast_ref::<crate::account::Rejected>().is_some() {
            // 키를 찾다 갱신이 거절됐다 — PES 에 다시 묻지 않는다(물으면 또 갱신한다)
            MeStatus::Rejected(None)
        } else {
            pes.me_status().await
        };
        let wait = match status {
            MeStatus::Rejected(stale) => {
                let again = match stale {
                    Some(stale) if !refreshed && !pes.account.uses_file_key() => pes
                        .account
                        .refresh_now(pes.http(), &pes.base, &stale)
                        .await
                        .is_ok_and(|k| k != stale),
                    _ => false,
                };
                if again {
                    ready.not_ready(&pes.account.id, RunState::Offline);
                    refreshed = true;
                    retry = 0;
                    Duration::from_secs(1)
                } else {
                    // 일할 수 없는 키 — 판 탓이 아니다(unlinked)
                    ready.not_ready(&pes.account.id, RunState::Unlinked);
                    if !dead {
                        line(&format!(
                            "[{}] PES 가 이 연결을 받지 않아요(401) — 다른 곳에서 새로 「허용」했거나 연결이 취소됐어요. 이 계정은 다시 붙여야 해요: pes-bridge --remove {} 뒤 --add. 10분마다 다시 확인해요. ({err:#})",
                            pes.account.id, pes.account.id
                        ));
                    }
                    dead = true;
                    // 10분 뒤에는 한 번 더 갱신해 볼 수 있다(그사이 PES 쪽이 풀렸을 수 있다)
                    refreshed = false;
                    Duration::from_secs(600)
                }
            }
            MeStatus::Ok | MeStatus::Unreachable(_) => {
                ready.not_ready(&pes.account.id, RunState::Offline);
                // 401 이 아닌 실패를 지났다 — 다음 401 은 새 일이니 다시 한 번 갱신해 볼 수 있다(재검수 3 · 5)
                refreshed = false;
                let w = Duration::from_secs(60.min(1u64 << retry.min(6)));
                retry += 1;
                line(&format!(
                    "[{}] {err:#} — {}초 뒤 다시",
                    pes.account.id,
                    w.as_secs()
                ));
                w
            }
        };
        tokio::time::sleep(wait).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stages_route_to_lanes() {
        assert_eq!(route("p1 chat"), Some(Work::Chat("p1 chat".to_string())));
        assert_eq!(
            route("p1 polish"),
            Some(Work::Polish("p1 polish".to_string()))
        );
        assert_eq!(route("p1 rag"), None);
        assert_eq!(
            route("p1 research"),
            Some(Work::Round("p1 research".to_string()))
        );
    }
}

#[cfg(test)]
mod dead_key {
    //! 죽은 연결(토큰 갱신 거절 · 갱신해도 401)이면 두드리지 않는다 — 1초마다 갱신을 되풀이하던 회귀(FIX-t23-t24-2 ticket-23 1)
    use super::*;
    use crate::account::Account;
    use serde_json::json;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// 가짜 PES — /oauth/token(갱신) 부른 수를 센다. reject: 갱신을 거절(400 invalid_grant), 아니면 새 토큰을 주지만 PES 는 그 토큰도 받지 않는다(401)
    async fn fake(reject: bool) -> anyhow::Result<(String, Arc<AtomicUsize>)> {
        let n = Arc::new(AtomicUsize::new(0));
        // clone: Arc — 서버 작업과 시험이 같은 셈을 본다
        let n2 = Arc::clone(&n);
        let app = axum::Router::new()
            .route(
                "/oauth/token",
                axum::routing::post(move |_body: axum::body::Bytes| {
                    let n = Arc::clone(&n2);
                    async move {
                        let k = n.fetch_add(1, Ordering::SeqCst) + 1;
                        if reject {
                            (axum::http::StatusCode::BAD_REQUEST, axum::Json(json!({ "error": "invalid_grant" })))
                        } else {
                            (axum::http::StatusCode::OK, axum::Json(json!({ "access_token": format!("acc-{k}"), "refresh_token": format!("ref-{k}"), "expires_in": 604800 })))
                        }
                    }
                }),
            )
            .fallback(|| async { axum::http::StatusCode::UNAUTHORIZED });
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let base = format!("http://{}", l.local_addr()?);
        tokio::spawn(async move {
            let _ = axum::serve(l, app).await;
        });
        Ok((base, n))
    }

    async fn refreshes_in_3s(reject: bool, exp: i64) -> anyhow::Result<usize> {
        let (base, n) = fake(reject).await?;
        let d = tempfile::tempdir()?;
        let dir = d.path().join("a1");
        std::fs::create_dir_all(&dir)?;
        std::fs::write(
            dir.join("token.json"),
            json!({ "client_id": "cid", "access": "acc-0", "refresh": "ref-0", "exp": exp })
                .to_string(),
        )?;
        let pes = Pes::new(
            base,
            Account {
                id: "a1".to_string(),
                dir,
            },
        )?;
        let (tx, _rx) = tokio::sync::mpsc::channel(8);
        let up = Updater::new();
        let ready = Ready::new(pes_update_core::control::Control::new("t"));
        let _ = tokio::time::timeout(Duration::from_secs(3), run(&pes, "m", &up, tx, &ready)).await;
        Ok(n.load(Ordering::SeqCst))
    }

    /// (브리지 재검수 3 · 5) 401 로 갱신한 뒤 PES 가 잠깐 답하지 못했다(/mcp/me 503) — 그다음 401 은 새 일이다.
    /// 앞의 갱신 표시가 남아 있으면 갱신해 보지도 않고 죽은 키로 본다(예전). 닿지 않음을 지나면 한 번 더 갱신해 본다
    #[tokio::test(flavor = "multi_thread")]
    async fn unreachable_between_401s_allows_another_refresh() -> anyhow::Result<()> {
        let n = Arc::new(AtomicUsize::new(0));
        let me = Arc::new(AtomicUsize::new(0));
        // clone: Arc — 서버 작업과 시험이 같은 셈을 본다
        let (n2, me2) = (Arc::clone(&n), Arc::clone(&me));
        let app = axum::Router::new()
            .route(
                "/oauth/token",
                axum::routing::post(move |_body: axum::body::Bytes| {
                    let n = Arc::clone(&n2);
                    async move {
                        let k = n.fetch_add(1, Ordering::SeqCst) + 1;
                        axum::Json(json!({ "access_token": format!("acc-{k}"), "refresh_token": format!("ref-{k}"), "expires_in": 604800 }))
                    }
                }),
            )
            .route(
                "/mcp/me",
                axum::routing::get(move || {
                    let me = Arc::clone(&me2);
                    async move {
                        // 두 번째 물음만 503(PES 가 잠깐 답하지 못함), 나머지는 401
                        if me.fetch_add(1, Ordering::SeqCst) == 1 {
                            axum::http::StatusCode::SERVICE_UNAVAILABLE
                        } else {
                            axum::http::StatusCode::UNAUTHORIZED
                        }
                    }
                }),
            )
            .fallback(|| async { axum::http::StatusCode::UNAUTHORIZED });
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let base = format!("http://{}", l.local_addr()?);
        tokio::spawn(async move {
            let _ = axum::serve(l, app).await;
        });
        let d = tempfile::tempdir()?;
        let dir = d.path().join("a1");
        std::fs::create_dir_all(&dir)?;
        std::fs::write(
            dir.join("token.json"),
            json!({ "client_id": "cid", "access": "acc-0", "refresh": "ref-0", "exp": crate::time::now_ms() + 3 * 86_400_000 })
                .to_string(),
        )?;
        let pes = Pes::new(
            base,
            Account {
                id: "a1".to_string(),
                dir,
            },
        )?;
        let (tx, _rx) = tokio::sync::mpsc::channel(8);
        let up = Updater::new();
        let ready = Ready::new(pes_update_core::control::Control::new("t"));
        let _ = tokio::time::timeout(Duration::from_secs(5), run(&pes, "m", &up, tx, &ready)).await;
        assert_eq!(
            n.load(Ordering::SeqCst),
            2,
            "닿지 않음 뒤의 401 에서 한 번 더 갱신해요(/mcp/me {}번)",
            me.load(Ordering::SeqCst)
        );
        // 끝내 받지 않는 키 — 업데이터에는 판 탓이 아닌 「계정 없음」
        assert_eq!(ready.ctrl().health().state, "unlinked");
        Ok(())
    }

    /// 만료된 토큰 + 갱신 거절 → 한 번 알리고 10분 기다린다(예전: 1초마다 갱신을 두 번씩)
    #[tokio::test(flavor = "multi_thread")]
    async fn rejected_refresh_does_not_loop() -> anyhow::Result<()> {
        let n = refreshes_in_3s(true, crate::time::now_ms() - 1000).await?;
        assert!(n <= 1, "갱신을 되풀이하지 않아요: {n}번");
        Ok(())
    }

    /// 갱신은 되지만 새 토큰도 401 → 한 번만 갱신해 보고 죽은 것으로(예전: 1초마다 갱신)
    #[tokio::test(flavor = "multi_thread")]
    async fn refreshed_but_still_401_does_not_loop() -> anyhow::Result<()> {
        let n = refreshes_in_3s(false, crate::time::now_ms() + 3 * 86_400_000).await?;
        assert!(n <= 1, "갱신을 되풀이하지 않아요: {n}번");
        Ok(())
    }
}

#[cfg(test)]
mod late_body {
    //! 알림 403 의 본문(update_required)이 머리글보다 늦게 와도 읽는다(FIX-t23-t24-2 ticket-23 5)
    use super::*;
    use crate::account::Account;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    /// 머리글을 먼저 보내고 0.3초 뒤에 본문을 보내는 가짜 PES(/mcp/live 403 + update_required)
    async fn slow_403() -> anyhow::Result<String> {
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let base = format!("http://{}", l.local_addr()?);
        tokio::spawn(async move {
            while let Ok((mut s, _)) = l.accept().await {
                tokio::spawn(async move {
                    // 요청 머리글을 끝(빈 줄)까지 다 읽고 답한다 — 덜 읽은 채 닫으면 Windows 는 RST(os error 10054)로 끊는다(win-d-0001)
                    let mut buf = vec![0u8; 8192];
                    let mut got = Vec::new();
                    while !got.windows(4).any(|w| w == b"\r\n\r\n") {
                        match s.read(&mut buf).await {
                            Ok(0) | Err(_) => return,
                            Ok(n) => got.extend_from_slice(buf.get(..n).unwrap_or_default()),
                        }
                    }
                    let body = r#"{"error":"update_required","reason":"update_required","min":"9.0.0","message":"판이 낮아요"}"#;
                    let head = format!(
                        "HTTP/1.1 403 Forbidden\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
                        body.len()
                    );
                    let _ = s.write_all(head.as_bytes()).await;
                    let _ = s.flush().await;
                    tokio::time::sleep(Duration::from_millis(300)).await;
                    let _ = s.write_all(body.as_bytes()).await;
                    let _ = s.flush().await;
                    // 받는 쪽이 먼저 닫을 때까지 둔다(이쪽이 먼저 닫으면 Windows 에서 가끔 RST 가 가 받던 본문을 잃는다)
                    while let Ok(n) = s.read(&mut buf).await {
                        if n == 0 {
                            break;
                        }
                    }
                });
            }
        });
        Ok(base)
    }

    #[tokio::test]
    async fn update_required_read_even_when_body_is_late() -> anyhow::Result<()> {
        let base = slow_403().await?;
        let d = tempfile::tempdir()?;
        let dir = d.path().join("a1");
        std::fs::create_dir_all(&dir)?;
        std::fs::write(dir.join("key"), "pes_testkey0123456789abcdefgh")?;
        let pes = Pes::new(
            base,
            Account {
                id: "a1".to_string(),
                dir,
            },
        )?;
        let (tx, _rx) = tokio::sync::mpsc::channel(8);
        let ready = Ready::new(pes_update_core::control::Control::new("t"));
        let e = match once(&pes, "m", &tx, &ready).await {
            Ok(_) => anyhow::bail!("붙으면 안 돼요"),
            Err(e) => e,
        };
        let r = e.downcast_ref::<Required>();
        assert_eq!(r.map(|r| r.min.as_str()), Some("9.0.0"), "{e:#}");
        Ok(())
    }
}
