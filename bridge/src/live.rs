//! PES 알림 웹소켓(GET /mcp/live) — 붙어 있다가 「일 생김」 알림이 오면 라운드 일을 확인한다(Node 브리지와 같은 방식).
//! 시간마다 돌지 않는다. 붙을 때 한 번 밀린 일(라운드 · 채팅 · 다듬기)을 확인한다.
//! 알림 갈래: 「<slug> chat」 → 채팅, 「<slug> polish」 → 다듬기, 「<slug> rag」(내 자료 다듬기)는 옮기지 않아 무시, 그 밖은 라운드.
use crate::log::line;
use crate::pes::Pes;
use crate::updater::{Required, Updater};
use anyhow::{Context, Result};
use futures_util::{SinkExt, StreamExt};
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

/// 한 번 붙어 끊길 때까지. 돌려주는 값: 다음에 붙기 전 기다릴 시간
async fn once(pes: &Pes, machine: &str, tx: &Sender<Work>) -> Result<Duration> {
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
                && let Some(req) = r
                    .body()
                    .as_deref()
                    .and_then(|b| serde_json::from_slice::<Value>(b).ok())
                    .as_ref()
                    .and_then(Required::from_json)
            {
                return Err(anyhow::Error::new(req));
            }
            return Err(anyhow::Error::new(e).context("PES 알림에 붙지 못했어요"));
        }
    };
    line(&format!("[{}] PES 알림에 붙었어요", pes.account.id));
    for w in [
        Work::Round("붙음 · 밀린 일 확인".to_string()),
        Work::Chat("붙음 · 밀린 채팅".to_string()),
        Work::Polish("붙음 · 밀린 다듬기".to_string()),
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
/// 붙지 못했을 때 PES 가 이 키를 받지 않으면(401) 토큰을 갱신해 보고, 안 되면(다른 곳에서 새로 「허용」했거나 연결 취소)
/// 죽은 키로 두드리지 않는다 — 다시 붙이라고 한 번 알리고 10분마다만 본다(Node 브리지 failed 와 같다).
pub async fn run(pes: &Pes, machine: &str, updater: &Updater, tx: Sender<Work>) {
    let mut retry: u32 = 0;
    let mut dead = false;
    loop {
        let wait = match once(pes, machine, &tx).await {
            Ok(w) => {
                retry = 0;
                dead = false;
                w
            }
            Err(e) if e.is::<Required>() => {
                if let Some(r) = e.downcast_ref::<Required>() {
                    updater.report(pes, r).await;
                }
                retry = 0;
                Duration::from_secs(600)
            }
            Err(e) if let (401, stale) = pes.me_status().await => {
                if !pes.account.uses_file_key()
                    && pes
                        .account
                        .refresh_now(pes.http(), &pes.base, &stale)
                        .await
                        .is_ok()
                {
                    retry = 0;
                    Duration::from_secs(1)
                } else {
                    if !dead {
                        line(&format!(
                            "[{}] PES 가 이 연결을 받지 않아요(401) — 다른 곳에서 새로 「허용」했거나 연결이 취소됐어요. 이 계정은 다시 붙여야 해요: pes-bridge --remove {} 뒤 --add. 10분마다 다시 확인해요. ({e:#})",
                            pes.account.id, pes.account.id
                        ));
                    }
                    dead = true;
                    Duration::from_secs(600)
                }
            }
            Err(e) => {
                let w = Duration::from_secs(60.min(1u64 << retry.min(6)));
                retry += 1;
                line(&format!(
                    "[{}] {e:#} — {}초 뒤 다시",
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
