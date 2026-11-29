//! 라운드 한 바퀴 시험 — 실제 브리지 실행 파일을 띄워 가짜 PES(로컬 HTTP · 웹소켓)에 붙이고, 가짜 AI(tests/fake/fake-ai.mjs)로 돌린다.
//! 확인: 일 받기(알림 → pending_work) · 막는 인자 · pes_local 도구 호출 · 원본 올리기 · 올리기 실패 시 실패 처리 · 옛 판 거부 · 감지 표시 · 작업 로그.
//! 티켓 23: 여러 계정(붙이기 · 목록 · 떼기 · 같은 사람 하나로) · 키 중계(가짜 기관 서버) · 채팅 답 · 다듬기.
//! 실제 AI 는 부르지 않는다. 가짜 AI 는 Node 로 돈다(Codex · OpenCode 를 쓰는 PC 에는 Node 가 있다 — 명세).
use aes_gcm::aead::{Aead, KeyInit, Payload};
use aes_gcm::{Aes256Gcm, Nonce};
use axum::Router;
use axum::body::Bytes;
use axum::extract::State;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{any, get, post};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use hkdf::Hkdf;
use p256::PublicKey;
use p256::ecdh::EphemeralSecret;
use p256::ecdsa::signature::Verifier;
use p256::ecdsa::{Signature, VerifyingKey};
use p256::elliptic_curve::sec1::ToEncodedPoint;
use serde_json::{Value, json};
use sha2::Sha256;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

type R<T> = Result<T, Box<dyn std::error::Error>>;
const KEY: &str = "pes_testkey0123456789abcdefgh";
const SLUG: &str = "t22-proj";
/// 이 컴퓨터 kosis 설정에 넣어 둔 가짜 키 — 가짜 kosis 가 일부러 출력에 섞는다(브리지가 지워야 한다)
const FAKE_KOSIS_KEY: &str = "fakekosiskey0123456789";
/// 다른 사람(8 · 10)의 개인 키, 끊긴 키, OAuth 로 받는 접속 토큰(사람 7 · 9)
const KEY2: &str = "pes_testkeytwo0123456789abcdef";
const KEY3: &str = "pes_testkeythree0123456789abcd";
const KEY_DEAD: &str = "pes_testkeydead0123456789abcde";
/// PES 가 잠깐 답하지 못하는 키(/mcp/me 503) — 끊긴 것인지 모른다
const KEY_FLAKY: &str = "pes_testkeyflaky0123456789abcd";
const OAUTH_7: &str = "oauth-access-seven-0123456789";
const OAUTH_9: &str = "oauth-access-nine-0123456789";
/// PES 에 등록된 KOSIS 키(키 중계 시험) — 조사 CLI 에는 가지 않고 가짜 기관 서버에만 닿아야 한다
const RELAY_KOSIS_KEY: &str = "RELAYKOSIS-0123456789abcdef";
/// 판이 낮을 때 PES 가 주는 최소 판 · 안내(pes-web src/bridgever.ts updateMessage 꼴)
const MIN_VER: &str = "9.0.0";
const MIN_MSG: &str = "PES 브리지 판이 낮아 일을 받지 않아요(최소 판 9.0.0) — 곧 스스로 업데이트해요. 안 되면 설치 명령을 다시 실행해 주세요.";

/// 토큰 → (사람 번호, 이메일)
fn user(token: &str) -> Option<(i64, &'static str)> {
    match token {
        KEY | OAUTH_7 => Some((7, "t22@example.com")),
        KEY2 => Some((8, "two@example.com")),
        KEY3 => Some((10, "ten@example.com")),
        OAUTH_9 => Some((9, "nine@example.com")),
        _ => None,
    }
}

#[derive(Default)]
struct Fake {
    engine: String,
    evidence_fail: bool,
    device_pub: Option<String>,
    paths: Vec<String>,
    evidence: Vec<Value>,
    merges: Vec<Value>,
    submits: Vec<Value>,
    beats: Vec<Value>,
    logs: Vec<Value>,
    bad_sig: u32,
    /// 토큰마다 묶은 기기 키(계정마다 device.json 이 따로다)
    device_by_token: HashMap<String, String>,
    /// 라운드 일을 줄지(채팅 · 계정 시험은 끈다)
    no_round: bool,
    chat_on: bool,
    polish_on: bool,
    tool_keys: bool,
    answers: Vec<Value>,
    polished: Vec<Value>,
    usage: Vec<Value>,
    /// 알림에 붙은 계정(x-pes-account) · 끊긴 계정
    live_open: Vec<String>,
    live_closed: Vec<String>,
    /// /mcp/me 가 503 으로 답할 토큰(PES 가 잠깐 답하지 못함)
    me_503: Vec<String>,
    /// 브리지 판이 낮다(update_required)고 답할 곳: "computer" · "live" · "pending" (빈 글 = 막지 않음)
    min_at: &'static str,
    /// /mcp/live 에 붙으려 한 수(막힌 것까지)
    live_tries: u32,
    /// /mcp/computer 가 「이 컴퓨터는 안 됨」으로 답한다
    deny_computer: bool,
    /// /mcp/computer 가 500(PES 고장 · 끊김 흉내)
    computer_down: bool,
    /// /mcp/live 가 503(알림에 붙지 못함)
    live_down: bool,
    /// 받은 모델 목록(POST /mcp/models) — {headers: {authorization, content-type, user-agent}, body}
    models: Vec<Value>,
    /// /mcp/models 가 답할 HTTP 상태(0 = 200 {ok: true}) — 실패 시험
    models_status: u16,
}

type St = Arc<Mutex<Fake>>;

fn lock(s: &St) -> MutexGuard<'_, Fake> {
    s.lock().unwrap_or_else(PoisonError::into_inner)
}

fn token(h: &HeaderMap) -> String {
    h.get("authorization")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .unwrap_or_default()
        .to_string()
}

fn authed(h: &HeaderMap) -> bool {
    user(&token(h)).is_some()
}

fn jr(status: StatusCode, v: Value) -> Response {
    (
        status,
        [("content-type", "application/json")],
        v.to_string(),
    )
        .into_response()
}

fn ev_id(n: usize) -> String {
    const B32: &[u8] = b"abcdefghijklmnopqrstuvwxyz234567";
    let mut s = String::from("ev_test");
    let mut x = n;
    for _ in 0..12 {
        s.push(char::from(B32.get(x % 32).copied().unwrap_or(b'a')));
        x /= 32;
    }
    s
}

fn verify(pubb64: &str, msg: &str, sig: &str) -> bool {
    let Ok(pk) = STANDARD.decode(pubb64) else {
        return false;
    };
    let Ok(vk) = VerifyingKey::from_sec1_bytes(&pk) else {
        return false;
    };
    let Ok(sb) = STANDARD.decode(sig) else {
        return false;
    };
    let Ok(s) = Signature::from_slice(&sb) else {
        return false;
    };
    vk.verify(msg.as_bytes(), &s).is_ok()
}

/// 기기 키로 서명한 몸통 {ts, nonce, r, sig} 을 확인하고 r 을 돌려준다
fn signed(st: &St, h: &HeaderMap, purpose: &str, body: &Value) -> Option<Value> {
    let r = body.get("r")?.as_str()?;
    let msg = format!(
        "{purpose}\n{}\n{}\n{r}",
        body.get("ts")?.as_i64()?,
        body.get("nonce")?.as_str()?
    );
    let mut f = lock(st);
    let pubk = f.device_by_token.get(&token(h))?.to_string();
    if !verify(&pubk, &msg, body.get("sig")?.as_str()?) {
        f.bad_sig += 1;
        return None;
    }
    serde_json::from_str(r).ok()
}

async fn mcp(State(st): State<St>, h: HeaderMap, body: Bytes) -> Response {
    if !authed(&h) {
        return jr(StatusCode::UNAUTHORIZED, json!({ "error": "unauthorized" }));
    }
    let mut m: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
    let id = m.get_mut("id").map(Value::take).unwrap_or(Value::Null);
    let method = m.get("method").and_then(Value::as_str).unwrap_or_default();
    let ok = |v: Value| {
        jr(
            StatusCode::OK,
            json!({ "jsonrpc": "2.0", "id": id, "result": { "content": [{ "type": "text", "text": v.to_string() }], "structuredContent": v } }),
        )
    };
    if method == "initialize" {
        return jr(
            StatusCode::OK,
            json!({ "jsonrpc": "2.0", "id": id, "result": { "protocolVersion": "2025-06-18", "capabilities": {}, "serverInfo": { "name": "fake-pes" } } }),
        );
    }
    let args = m
        .pointer_mut("/params/arguments")
        .map(Value::take)
        .unwrap_or(Value::Null);
    let name = m
        .pointer("/params/name")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let mut f = lock(&st);
    f.paths.push(format!("mcp:{name}"));
    if name == "pending_work" && f.min_at == "pending" {
        // PES 서버(pes-web src/mcp.ts pending_work): 판이 낮은 브리지에는 빈 목록 + 이유 코드 · 안내
        return ok(
            json!({ "chats": [], "polish": [], "start": [], "review": [], "new": [], "open": [], "reason": "update_required", "min": MIN_VER, "note": MIN_MSG }),
        );
    }
    match name {
        "pending_work" => {
            let chats = if f.chat_on && f.answers.is_empty() {
                json!([{ "slug": SLUG, "id": 1, "text": "지금 어디까지 했나요?", "engine": f.engine }])
            } else {
                json!([])
            };
            let polish = if f.polish_on && f.polished.is_empty() {
                json!([{ "slug": SLUG, "engine": f.engine, "left": 1 }])
            } else {
                json!([])
            };
            let new = if f.submits.is_empty() && !f.no_round {
                json!([{ "slug": SLUG, "topic": "시험 주제", "engine": f.engine, "stage": "research", "stage_name": "조사", "kind": "stage_start", "next": "start_round" }])
            } else {
                json!([])
            };
            ok(
                json!({ "chats": chats, "polish": polish, "start": [], "review": [], "open": [], "new": new }),
            )
        }
        "answer_chat" => {
            f.answers.push(args);
            ok(json!({ "ok": true }))
        }
        "get_project" => {
            ok(json!({ "slug": SLUG, "stage": "research", "progress": "조사 1라운드" }))
        }
        "get_polish" => ok(
            json!({ "slug": SLUG, "rules": "규칙", "skill": "스킬", "pieces": [{ "id": "p1", "text": "다듬을 글이다[^ev_abcdefgh234567qr]." }] }),
        ),
        "submit_polish" => {
            f.polished.push(args);
            ok(json!({ "ok": true }))
        }
        "start_round" => ok(
            json!({ "round": 1, "stage": "research", "instructions": "시험 지시", "context": "", "items": [] }),
        ),
        "merge_items" => {
            f.merges.push(args);
            ok(json!({ "ok": [1] }))
        }
        "submit_round" => {
            f.submits.push(args);
            ok(json!({ "ok": true, "round": 1, "questions": 0 }))
        }
        _ => jr(
            StatusCode::OK,
            json!({ "jsonrpc": "2.0", "id": id, "result": { "isError": true, "content": [{ "type": "text", "text": "없는 도구" }] } }),
        ),
    }
}

/// PES 쪽 키 내주기(POST /mcp/tool-keys)를 흉내 낸다 — 기기 키 서명 확인 → 일회용 키로 AES-256-GCM
fn seal_tool_keys(epk: &str, nonce: &str, ts: i64) -> Option<Value> {
    let peer = PublicKey::from_sec1_bytes(&STANDARD.decode(epk).ok()?).ok()?;
    let srv = EphemeralSecret::random(&mut rand::rngs::OsRng);
    let shared = srv.diffie_hellman(&peer);
    let hk = Hkdf::<Sha256>::new(Some(nonce.as_bytes()), shared.raw_secret_bytes());
    let mut okm = [0u8; 32];
    hk.expand(b"pes-tool-keys v1", &mut okm).ok()?;
    let aes = Aes256Gcm::new_from_slice(&okm).ok()?;
    let iv: [u8; 12] = rand::random();
    let plain = json!({ "tools": { "kosis": { "keys": [{ "id": 11, "key": RELAY_KOSIS_KEY }] }, "sgis": { "keys": [] } } }).to_string();
    let aad = format!("{ts}.{nonce}");
    let ct = aes
        .encrypt(
            &Nonce::from(iv),
            Payload {
                msg: plain.as_bytes(),
                aad: aad.as_bytes(),
            },
        )
        .ok()?;
    Some(
        json!({ "spk": STANDARD.encode(srv.public_key().to_encoded_point(false).as_bytes()), "iv": STANDARD.encode(iv), "ct": STANDARD.encode(ct) }),
    )
}

async fn plain(State(st): State<St>, uri: axum::http::Uri, h: HeaderMap, body: Bytes) -> Response {
    let path = uri.path();
    lock(&st).paths.push(path.to_string());
    // PES 로그인 연결(OAuth) — 토큰 없이 부르는 길
    if path == "/oauth/register" {
        return jr(StatusCode::OK, json!({ "client_id": "cid-test" }));
    }
    if path == "/oauth/token" {
        let form: HashMap<String, String> =
            url::form_urlencoded::parse(&body).into_owned().collect();
        let ok_form = form.get("grant_type").map(String::as_str) == Some("authorization_code")
            && form.get("client_id").map(String::as_str) == Some("cid-test")
            && form.get("code_verifier").is_some_and(|v| v.len() >= 43);
        let access = match form.get("code").map(String::as_str) {
            Some("c7") if ok_form => OAUTH_7,
            Some("c9") if ok_form => OAUTH_9,
            _ => return jr(StatusCode::BAD_REQUEST, json!({ "error": "invalid_grant" })),
        };
        return jr(
            StatusCode::OK,
            json!({ "access_token": access, "refresh_token": "r-test", "expires_in": 604800 }),
        );
    }
    if path == "/page.html" {
        // 길이가 한 쪽(PAGE)보다 길어 read_more 로 이어 읽어야 하는 원문
        let body = format!(
            "<html><head><title>시험 원문</title></head><body><h1>인구 현황</h1><p>{}</p><a href=\"/att.pdf\">첨부</a><p>끝 문장 표시</p></body></html>",
            "통계 ".repeat(15_000)
        );
        return (
            StatusCode::OK,
            [("content-type", "text/html; charset=utf-8")],
            body,
        )
            .into_response();
    }
    if path == "/att.pdf" {
        return (
            StatusCode::OK,
            [("content-type", "application/pdf")],
            b"%PDF-1.4 test".to_vec(),
        )
            .into_response();
    }
    if path == "/mcp/me" && lock(&st).me_503.contains(&token(&h)) {
        return jr(
            StatusCode::SERVICE_UNAVAILABLE,
            json!({ "error": "잠깐 쉬어요" }),
        );
    }
    if !authed(&h) {
        return jr(StatusCode::UNAUTHORIZED, json!({ "error": "unauthorized" }));
    }
    let b: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
    match path {
        "/mcp/models" => {
            let hv = |k: &str| {
                h.get(k)
                    .and_then(|v| v.to_str().ok())
                    .unwrap_or_default()
                    .to_string()
            };
            let mut f = lock(&st);
            f.models.push(json!({
                "headers": { "authorization": hv("authorization"), "content-type": hv("content-type"), "user-agent": hv("user-agent") },
                "body": b,
            }));
            match f.models_status {
                0 => jr(StatusCode::OK, json!({ "ok": true })),
                s => jr(
                    StatusCode::from_u16(s).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR),
                    json!({ "error": "시험 실패" }),
                ),
            }
        }
        "/mcp/me" => {
            let (id, email) = user(&token(&h)).unwrap_or((0, ""));
            jr(
                StatusCode::OK,
                json!({ "id": id, "email": email, "engine": lock(&st).engine }),
            )
        }
        "/mcp/tool-keys" => {
            if !lock(&st).tool_keys {
                return jr(StatusCode::NOT_FOUND, json!({ "error": "없는 주소" }));
            }
            let (Some(ts), Some(nonce), Some(epk), Some(sig)) = (
                b.get("ts").and_then(Value::as_i64),
                b.get("nonce").and_then(Value::as_str),
                b.get("epk").and_then(Value::as_str),
                b.get("sig").and_then(Value::as_str),
            ) else {
                return jr(StatusCode::BAD_REQUEST, json!({ "error": "몸통" }));
            };
            let pubk = lock(&st)
                .device_by_token
                .get(&token(&h))
                .cloned()
                .unwrap_or_default();
            if !verify(&pubk, &format!("pes-tool-keys\n{ts}\n{nonce}\n{epk}"), sig) {
                lock(&st).bad_sig += 1;
                return jr(
                    StatusCode::BAD_REQUEST,
                    json!({ "error": "서명이 맞지 않아요" }),
                );
            }
            match seal_tool_keys(epk, nonce, ts) {
                Some(v) => jr(StatusCode::OK, v),
                None => jr(StatusCode::BAD_REQUEST, json!({ "error": "epk" })),
            }
        }
        "/mcp/tool-usage" => {
            let (Some(ts), Some(nonce), Some(u), Some(sig)) = (
                b.get("ts").and_then(Value::as_i64),
                b.get("nonce").and_then(Value::as_str),
                b.get("u").and_then(Value::as_str),
                b.get("sig").and_then(Value::as_str),
            ) else {
                return jr(StatusCode::BAD_REQUEST, json!({ "error": "몸통" }));
            };
            let pubk = lock(&st)
                .device_by_token
                .get(&token(&h))
                .cloned()
                .unwrap_or_default();
            if !verify(&pubk, &format!("pes-tool-usage\n{ts}\n{nonce}\n{u}"), sig) {
                lock(&st).bad_sig += 1;
                return jr(
                    StatusCode::BAD_REQUEST,
                    json!({ "error": "서명이 맞지 않아요" }),
                );
            }
            lock(&st)
                .usage
                .push(serde_json::from_str(u).unwrap_or(Value::Null));
            jr(StatusCode::OK, json!({ "ok": true }))
        }
        "/mcp/computer" => {
            if lock(&st).computer_down {
                lock(&st).paths.push("/mcp/computer".to_string());
                return jr(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    json!({ "error": "시험: PES 고장" }),
                );
            }
            if lock(&st).deny_computer {
                return jr(
                    StatusCode::OK,
                    json!({ "allowed": false, "reason": "시험: 막힌 컴퓨터", "machine": b.get("machine") }),
                );
            }
            if lock(&st).min_at == "computer" {
                return jr(
                    StatusCode::OK,
                    json!({ "allowed": false, "reason": "update_required", "min": MIN_VER, "message": MIN_MSG, "access": "", "machine": b.get("machine") }),
                );
            }
            jr(
                StatusCode::OK,
                json!({ "allowed": true, "machine": b.get("machine") }),
            )
        }
        "/mcp/beat" => {
            lock(&st).beats.push(b);
            jr(StatusCode::OK, json!({ "ok": true }))
        }
        "/mcp/device" => {
            let (Some(p), Some(ts), Some(sig)) = (
                b.get("pub").and_then(Value::as_str),
                b.get("ts").and_then(Value::as_i64),
                b.get("sig").and_then(Value::as_str),
            ) else {
                return jr(StatusCode::BAD_REQUEST, json!({ "error": "pub" }));
            };
            if !verify(p, &format!("pes-device\n{ts}\n{p}"), sig) {
                return jr(
                    StatusCode::BAD_REQUEST,
                    json!({ "error": "서명이 맞지 않아요" }),
                );
            }
            let mut f = lock(&st);
            f.device_pub = Some(p.to_string());
            f.device_by_token.insert(token(&h), p.to_string());
            drop(f);
            jr(StatusCode::OK, json!({ "ok": true }))
        }
        "/mcp/evidence" => {
            if lock(&st).evidence_fail {
                return jr(
                    StatusCode::SERVICE_UNAVAILABLE,
                    json!({ "error": "근거 저장소 오류(시험)" }),
                );
            }
            let Some(rec) = signed(&st, &h, "pes-evidence", &b) else {
                return jr(
                    StatusCode::BAD_REQUEST,
                    json!({ "error": "서명이 맞지 않아요" }),
                );
            };
            if rec.get("slug").and_then(Value::as_str) != Some(SLUG) {
                return jr(
                    StatusCode::FORBIDDEN,
                    json!({ "error": "권한 없는 프로젝트" }),
                );
            }
            let mut f = lock(&st);
            let id = ev_id(f.evidence.len() + 1);
            f.evidence.push(json!({ "id": id, "rec": rec }));
            jr(StatusCode::OK, json!({ "evidence_id": id }))
        }
        "/mcp/bridge-log" => {
            let Some(mut r) = signed(&st, &h, "pes-bridge-log", &b) else {
                return jr(
                    StatusCode::BAD_REQUEST,
                    json!({ "error": "서명이 맞지 않아요" }),
                );
            };
            if let Some(Value::Array(evs)) = r.get_mut("events").map(Value::take) {
                lock(&st).logs.extend(evs);
            }
            jr(StatusCode::OK, json!({ "ok": true }))
        }
        _ => jr(StatusCode::NOT_FOUND, json!({ "error": "없는 주소" })),
    }
}

async fn live(State(st): State<St>, h: HeaderMap, ws: WebSocketUpgrade) -> Response {
    if !authed(&h) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    {
        let mut f = lock(&st);
        f.live_tries += 1;
        if f.min_at == "live" {
            // PES 서버(pes-web src/mcp.ts mcpLive): 403 + {error, reason, min, message}
            return jr(
                StatusCode::FORBIDDEN,
                json!({ "error": "update_required", "reason": "update_required", "min": MIN_VER, "message": MIN_MSG }),
            );
        }
    }
    let acc = h
        .get("x-pes-account")
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
        .to_string();
    let (chat, polish) = {
        let mut f = lock(&st);
        f.paths.push("/mcp/live".to_string());
        if f.live_down {
            return StatusCode::SERVICE_UNAVAILABLE.into_response();
        }
        f.live_open.push(acc.to_string());
        (f.chat_on, f.polish_on)
    };
    ws.on_upgrade(move |mut s: WebSocket| async move {
        let mut stages = vec![format!("{SLUG} research"), format!("{SLUG} rag")];
        if chat {
            stages.push(format!("{SLUG} chat"));
        }
        if polish {
            stages.push(format!("{SLUG} polish"));
        }
        for stage in stages {
            let _ = s
                .send(Message::Text(
                    json!({ "kind": "work", "stage": stage }).to_string().into(),
                ))
                .await;
        }
        while let Some(Ok(m)) = s.recv().await {
            if let Message::Text(t) = m
                && t.as_str() == "ping"
            {
                let _ = s.send(Message::Text("pong".into())).await;
            }
        }
        lock(&st).live_closed.push(acc);
    })
}

struct Env {
    st: St,
    base: String,
    home: tempfile::TempDir,
    log: PathBuf,
}

async fn fake_pes(engine: &str, evidence_fail: bool) -> R<Env> {
    fake_pes_with(engine, |f| f.evidence_fail = evidence_fail).await
}

async fn fake_pes_with(engine: &str, set: impl FnOnce(&mut Fake)) -> R<Env> {
    let mut fake = Fake {
        engine: engine.to_string(),
        ..Fake::default()
    };
    set(&mut fake);
    let st: St = Arc::new(Mutex::new(fake));
    let app = Router::new()
        .route("/mcp", post(mcp))
        .route("/mcp/live", get(live))
        .fallback(any(plain))
        .with_state(Arc::clone(&st));
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let base = format!("http://{}", l.local_addr()?);
    tokio::spawn(async move {
        let _ = axum::serve(l, app).await;
    });
    let home = tempfile::tempdir()?;
    let acc = home.path().join(".config/pes-bridge/accounts/a1");
    std::fs::create_dir_all(&acc)?;
    std::fs::write(acc.join("key"), KEY)?;
    std::fs::create_dir_all(home.path().join(".kosis"))?;
    std::fs::write(
        home.path().join(".kosis/config.yaml"),
        format!("api_keys:\n    - {FAKE_KOSIS_KEY}\ncache_ttl_hours: 24\n"),
    )?;
    let log = home.path().join("fake-ai.jsonl");
    Ok(Env {
        st,
        base,
        home,
        log,
    })
}

fn fake_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fake")
}

/// 가짜 조사 도구 · 브라우저 열기(tests/fake/bin, Node 로 씀)
const FAKE_TOOLS: [&str; 5] = ["kosis", "kordoc", "ego-browser", "open", "xdg-open"];

/// Windows: 가짜(Node 스크립트)는 바로 띄울 수 없어 .cmd 심을 시험 HOME 에 만든다 —
/// npm 으로 설치한 claude.cmd · codex.cmd 처럼 브리지가 .cmd 를 띄우는 길도 이렇게 시험된다
#[cfg(windows)]
fn win_shims(e: &Env, fake: &Path) -> R<(PathBuf, PathBuf)> {
    let node = std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())
        .map(|d| d.join("node.exe"))
        .find(|p| p.is_file())
        .ok_or("시험에 node 가 필요해요(PATH 에 없음)")?;
    let dir = e.home.path().join("fake-shims");
    std::fs::create_dir_all(&dir)?;
    let shim = |name: &str, script: &Path| -> R<PathBuf> {
        let p = dir.join(format!("{name}.cmd"));
        std::fs::write(
            &p,
            format!("@\"{}\" \"{}\" %*\r\n", node.display(), script.display()),
        )?;
        Ok(p)
    };
    for b in FAKE_TOOLS {
        shim(b, &fake.join("bin").join(b))?;
    }
    let ai = shim("fake-ai", &fake.join("fake-ai.mjs"))?;
    Ok((ai, dir))
}

#[cfg(unix)]
fn exec_bits(p: &Path) -> R<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o755))?;
    Ok(())
}

fn spawn_bridge(
    e: &Env,
    engine: &str,
    old: bool,
    no_pes_profile: bool,
) -> R<tokio::process::Child> {
    spawn_bridge_with(e, engine, old, no_pes_profile, &[], &[])
}

fn spawn_bridge_with(
    e: &Env,
    engine: &str,
    old: bool,
    no_pes_profile: bool,
    args: &[&str],
    extra: &[(&str, &str)],
) -> R<tokio::process::Child> {
    Ok(bridge_cmd(e, engine, old, no_pes_profile, args, extra)?.spawn()?)
}

/// 브리지를 띄울 명령(아직 띄우지 않음) — 출력을 파일로 받는 시험이 쓴다
fn bridge_cmd(
    e: &Env,
    engine: &str,
    old: bool,
    no_pes_profile: bool,
    args: &[&str],
    extra: &[(&str, &str)],
) -> R<tokio::process::Command> {
    let fake = fake_dir();
    #[cfg(unix)]
    let (ai, bin) = {
        let (ai, bin) = (fake.join("fake-ai.mjs"), fake.join("bin"));
        exec_bits(&ai)?;
        for b in FAKE_TOOLS {
            exec_bits(&bin.join(b))?;
        }
        (ai, bin)
    };
    #[cfg(windows)]
    let (ai, bin) = win_shims(e, &fake)?;
    let path = std::env::join_paths(std::iter::once(bin).chain(std::env::split_paths(
        &std::env::var_os("PATH").unwrap_or_default(),
    )))?;
    let mut cmd = tokio::process::Command::new(env!("CARGO_BIN_EXE_pes-bridge"));
    cmd.args(args);
    // 이 컴퓨터의 진짜 업데이터 · launchctl 을 부르지 않게(시험이 정한 것만)
    cmd.env_remove("PES_UPDATE_HOME")
        .env_remove("PES_LAUNCHCTL")
        .env_remove("PES_SCHTASKS");
    for (k, v) in extra {
        cmd.env(k, v);
    }
    cmd.env("HOME", e.home.path())
        .env_remove("PES_BRIDGE_CONF")
        .env_remove("XDG_CONFIG_HOME")
        .env("PES_BASE", &e.base)
        .env("PATH", path)
        // 세 AI 모두 가짜로 — 모델 목록 읽기(models.rs)가 이 컴퓨터의 진짜 AI 를 띄우지 않게. 라운드 꼴은 FAKE_ENGINE 이 정한다
        .env("CLAUDE_BIN", &ai)
        .env("CODEX_BIN", &ai)
        .env("OPENCODE_BIN", &ai)
        .env("FAKE_ENGINE", engine)
        .env("FAKE_AI_OLD", if old { "1" } else { "0" })
        .env("FAKE_AI_LOG", &e.log)
        .env("FAKE_PAGE_URL", format!("{}/page.html", e.base))
        .env("PES_BRIDGE_ALLOW_LOOPBACK_FETCH", "1")
        .env("KOSIS_API_KEY", "local-secret-should-not-reach-ai")
        .env("FAKE_KOSIS_KEY", FAKE_KOSIS_KEY)
        .env("FAKE_EGO_NO_PES", if no_pes_profile { "1" } else { "0" })
        .kill_on_drop(true);
    Ok(cmd)
}

/// 브리지를 띄우고 출력(로그)을 파일로 받는다
fn spawn_bridge_logged(e: &Env, out: &Path) -> R<tokio::process::Child> {
    spawn_bridge_logged_with(e, out, &[])
}

fn spawn_bridge_logged_with(
    e: &Env,
    out: &Path,
    extra: &[(&str, &str)],
) -> R<tokio::process::Child> {
    let f = std::fs::File::create(out)?;
    let mut cmd = bridge_cmd(e, "claude-code", false, false, &[], extra)?;
    cmd.stdout(std::process::Stdio::from(f.try_clone()?))
        .stderr(std::process::Stdio::from(f));
    Ok(cmd.spawn()?)
}

/// 로그에서 그 계정의 pes_local 포트(「[a2] pes_local 127.0.0.1:<포트>」)
fn local_port(out: &Path, acc: &str) -> Option<u16> {
    let log = std::fs::read_to_string(out).ok()?;
    let pre = format!("[{acc}] pes_local 127.0.0.1:");
    log.lines()
        .find_map(|l| l.split_once(pre.as_str()).map(|(_, p)| p.to_string()))
        .and_then(|p| p.split_whitespace().next()?.parse().ok())
}

async fn wait_for(st: &St, secs: u64, done: impl Fn(&Fake) -> bool) -> bool {
    let t = Instant::now();
    while t.elapsed() < Duration::from_secs(secs) {
        if done(&lock(st)) {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    false
}

fn ai_log(p: &Path) -> Vec<Value> {
    std::fs::read_to_string(p)
        .unwrap_or_default()
        .lines()
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect()
}

fn step<'a>(log: &'a [Value], name: &str) -> Option<&'a Value> {
    log.iter()
        .find(|x| x.get("step").and_then(Value::as_str) == Some(name))
}

fn has_log(f: &Fake, action: &str) -> bool {
    f.logs
        .iter()
        .any(|l| l.get("action").and_then(Value::as_str) == Some(action))
}

/// 일을 받아 라운드 한 바퀴 — 엔진마다
async fn full_round(engine: &str) -> R<()> {
    let e = fake_pes(engine, false).await?;
    let mut child = spawn_bridge(&e, engine, false, false)?;
    let ok = wait_for(&e.st, 60, |f| {
        !f.submits.is_empty() && has_log(f, "bridge_round_end")
    })
    .await;
    let _ = child.kill().await;
    let log = ai_log(&e.log);
    if let Some(err) = step(&log, "error") {
        return Err(format!("가짜 AI 오류: {err}").into());
    }
    assert!(ok, "라운드가 60초 안에 끝나지 않았어요");
    let f = lock(&e.st);
    let run = step(&log, "run").ok_or("가짜 AI 가 돌지 않았어요")?;
    let res = step(&log, "results").ok_or("가짜 AI 결과가 없어요")?;
    let argv: Vec<&str> = run
        .get("argv")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    let joined = argv.join(" ");

    // 막는 인자(티켓 21 확정)
    match engine {
        "claude-code" => {
            assert!(argv.contains(&"--restricted") && argv.contains(&"--strict-mcp-config"));
            assert!(!joined.contains("WebFetch"), "내장 웹 가져오기는 꺼야 해요");
            assert!(
                !joined.contains("Bash(kosis"),
                "조사 CLI 는 셸로 주지 않아요"
            );
            if cfg!(windows) {
                // Windows: Claude Code 샌드박스가 없어 넣지 않는다(engine.rs — 감지 표시로 보완). 읽기 금지는 Read 규칙으로
                assert!(
                    !joined.contains("\"sandbox\""),
                    "Windows 는 샌드박스 설정을 넣지 않아요"
                );
                assert!(
                    joined.contains(".kosis") && joined.contains(".config/pes-bridge"),
                    "키 · 토큰 폴더는 Read 로 못 읽게"
                );
            } else {
                assert!(
                    joined.contains("\"allowedDomains\":[]"),
                    "셸 네트워크를 막는 샌드박스"
                );
                assert!(joined.contains("\"autoAllowBashIfSandboxed\":false"));
                assert!(
                    joined.contains("\"denyRead\":[")
                        && joined.contains(".kosis")
                        && joined.contains(".config/pes-bridge"),
                    "키 · 토큰 폴더는 셸로 못 읽게"
                );
            }
            assert!(joined.contains("Read(//"), "Read 도구에도 읽기 금지 규칙");
        }
        "codex" => {
            if cfg!(windows) {
                // Windows: 권한 프로필이 없어 workspace-write + 네트워크 끄기(engine.rs)
                assert!(joined.contains("-s workspace-write"), "{joined}");
                assert!(joined.contains("sandbox_workspace_write.network_access=false"));
            } else {
                assert!(joined.contains("network={enabled=false}"));
            }
            assert!(joined.contains("web_search=\"cached\""));
            assert!(joined.contains("--disable browser_use"));
            assert!(joined.contains("mcp_servers.pes_local.tool_timeout_sec=900"));
        }
        _ => {
            assert_eq!(
                run.pointer("/env/OPENCODE_DISABLE_PROJECT_CONFIG"),
                Some(&json!("1"))
            );
            assert_eq!(
                run.pointer("/opencode_config/permission/webfetch"),
                Some(&json!("deny"))
            );
            assert_eq!(
                run.pointer("/opencode_config/permission/bash/*"),
                Some(&json!("deny"))
            );
            assert_eq!(
                run.pointer("/env/OPENCODE_DISABLE_CLAUDE_CODE"),
                Some(&json!("1"))
            );
        }
    }
    assert_eq!(
        run.pointer("/env/KOSIS_API_KEY"),
        Some(&Value::Null),
        "이 컴퓨터의 조사 도구 키는 AI 에 넘기지 않아요"
    );
    assert_eq!(run.get("prompt_has_pes_local"), Some(&json!(true)));
    assert_eq!(
        run.get("local_token_on_cmdline"),
        Some(&json!(false)),
        "실행 토큰은 명령줄에 넣지 않아요"
    );
    assert!(
        !run.get("local_url")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .is_empty()
    );
    assert_eq!(
        res.get("noauth"),
        Some(&json!(401)),
        "토큰 없는 요청은 받지 않아요"
    );
    assert_eq!(
        res.pointer("/badcli/isError"),
        Some(&json!(true)),
        "update 같은 하위 명령은 거부"
    );
    assert_eq!(
        res.pointer("/badflag/isError"),
        Some(&json!(true)),
        "-o 같은 파일 옵션은 거부"
    );
    assert!(
        res.pointer("/badflag/text")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .contains("파일을 읽거나 쓰는 옵션")
    );
    assert!(
        res.get("tools")
            .and_then(Value::as_array)
            .is_some_and(|t| t.contains(&json!("ego_browser"))),
        "「PES」 프로필이 있으면 ego_browser 를 준다"
    );

    // pes_local 도구 호출 → 원본이 근거 기록으로 올라감
    let tools = res.get("tools").and_then(Value::as_array).ok_or("tools")?;
    for t in ["kosis", "fetch_url", "read_more"] {
        assert!(tools.contains(&json!(t)), "pes_local 에 {t} 가 있어야 해요");
    }
    assert_eq!(res.pointer("/kosis/isError"), Some(&json!(false)));
    let kid = res
        .pointer("/kosis/data/evidence_id")
        .and_then(Value::as_str)
        .ok_or("kosis evidence_id")?;
    let krec = f
        .evidence
        .iter()
        .find(|x| x.get("id").and_then(Value::as_str) == Some(kid))
        .ok_or("kosis 근거 기록이 PES 에 없어요")?;
    assert_eq!(krec.pointer("/rec/tool"), Some(&json!("pc_kosis")));
    assert_eq!(krec.pointer("/rec/via"), Some(&json!("pc")));
    assert_eq!(krec.pointer("/rec/status"), Some(&json!("ok")));
    assert_eq!(krec.pointer("/rec/engine"), Some(&json!(engine)));
    assert_eq!(
        krec.pointer("/rec/args/args"),
        Some(&json!(["data", "--tbl", "DT_TEST"])),
        "요청(인자)이 남아요"
    );
    let kbody = krec
        .pointer("/rec/parts/0/body")
        .and_then(Value::as_str)
        .unwrap_or_default();
    assert!(
        !kbody.contains(FAKE_KOSIS_KEY) && kbody.contains("(지움)"),
        "출력에 섞인 이 컴퓨터의 키는 지워요: {kbody}"
    );
    assert!(
        !res.pointer("/kosis/data/text")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .contains(FAKE_KOSIS_KEY)
    );
    assert!(
        kbody.contains("51751065") && kbody.contains("data --tbl DT_TEST"),
        "응답 원본이 그대로 남아요"
    );

    // 원문 열기: 한 쪽보다 길어 read_more 로 끝까지 읽음, 원본은 HTML 그대로
    assert!(
        res.get("fetch_pages").and_then(Value::as_u64).unwrap_or(0) >= 2,
        "긴 원문은 이어 읽어요"
    );
    assert!(
        res.get("fetch_tail")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .contains("끝 문장 표시"),
        "끝까지 받아요"
    );
    let frec = f
        .evidence
        .iter()
        .find(|x| x.pointer("/rec/tool") == Some(&json!("pc_fetch")))
        .ok_or("원문 근거 기록이 없어요")?;
    assert!(
        frec.pointer("/rec/parts/0/body")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .contains("<h1>인구 현황</h1>")
    );
    assert_eq!(frec.pointer("/rec/title"), Some(&json!("시험 원문")));

    // 문서 파일: 바이트 그대로 올리고 받은 원문 폴더에 둔 뒤 kordoc 으로 읽음(변환 글도 근거 기록, 원본 근거를 가리킴)
    let pid = res
        .pointer("/pdf/data/evidence_id")
        .and_then(Value::as_str)
        .ok_or("pdf evidence_id")?;
    let prec = f
        .evidence
        .iter()
        .find(|x| x.get("id").and_then(Value::as_str) == Some(pid))
        .ok_or("pdf 근거 기록")?;
    assert_eq!(
        prec.pointer("/rec/binary/mime"),
        Some(&json!("application/pdf"))
    );
    assert_eq!(
        prec.pointer("/rec/binary/b64"),
        Some(&json!(STANDARD.encode(b"%PDF-1.4 test")))
    );
    assert_eq!(
        res.pointer("/doc/isError"),
        Some(&json!(false)),
        "{:?}",
        res.get("doc")
    );
    assert!(
        res.pointer("/doc/data/text")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .contains("13 바이트")
    );
    let did = res
        .pointer("/doc/data/evidence_id")
        .and_then(Value::as_str)
        .ok_or("kordoc evidence_id")?;
    let drec = f
        .evidence
        .iter()
        .find(|x| x.get("id").and_then(Value::as_str) == Some(did))
        .ok_or("kordoc 근거 기록")?;
    assert_eq!(drec.pointer("/rec/args/from_evidence"), Some(&json!(pid)));
    // ego-browser: 브리지가 만든 스크립트로 열고, 연 페이지 HTML 을 올림
    assert_eq!(
        res.pointer("/ego/isError"),
        Some(&json!(false)),
        "{:?}",
        res.get("ego")
    );
    let erec = f
        .evidence
        .iter()
        .find(|x| x.pointer("/rec/tool") == Some(&json!("pc_ego_read")))
        .ok_or("ego 근거 기록")?;
    assert!(
        erec.pointer("/rec/parts/0/body")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .contains("표 화면 값 42")
    );
    assert!(
        res.pointer("/ego/data/text")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .contains("[링크]")
    );

    // 맡지 않은 프로젝트는 거부
    assert_eq!(res.pointer("/foreign/isError"), Some(&json!(true)));

    // AI 가 근거 번호를 달아 넣음
    let details = f
        .merges
        .first()
        .and_then(|m| m.pointer("/items/0/details"))
        .and_then(Value::as_str)
        .unwrap_or_default();
    assert!(
        details.contains(&format!("[^{kid}]")),
        "문장이 근거 번호를 가리켜요: {details}"
    );

    // 감지: 허용 밖 셸(curl)은 흔적으로, 허용한 jq 는 아님
    let end = f
        .logs
        .iter()
        .find(|l| l.get("action").and_then(Value::as_str) == Some("bridge_round_end"))
        .ok_or("round_end 로그")?;
    assert_eq!(
        end.pointer("/detail/outside_research/found"),
        Some(&json!(true))
    );
    let items = end
        .pointer("/detail/outside_research/items")
        .and_then(Value::as_array)
        .ok_or("outside items")?;
    assert_eq!(items.len(), 1, "curl 하나만 흔적: {items:?}");
    assert_eq!(end.pointer("/detail/evidence_failed"), Some(&json!(0)));
    assert!(has_log(&f, "bridge_round_start"));
    assert!(
        f.beats
            .iter()
            .any(|b| b.get("phase") == Some(&json!("done")) && b.get("outside") == Some(&json!(1)))
    );
    assert_eq!(f.bad_sig, 0);

    // 크레딧: 브리지는 크레딧 · 결제 길을 부르지 않는다(PC AI 작업은 차감하지 않음 — 서버 externalStart 도 차감하지 않는다)
    let allowed = [
        "/mcp/me",
        "/mcp/computer",
        "/mcp/live",
        "/mcp/beat",
        "/mcp/device",
        "/mcp/evidence",
        "/mcp/bridge-log",
        "/mcp/tool-keys",
        // 모델 목록 올리기(U7) — 화면의 고르기 목록, 크레딧과 상관없다
        "/mcp/models",
        "/page.html",
        "/att.pdf",
    ];
    for p in &f.paths {
        assert!(
            p.starts_with("mcp:") || allowed.contains(&p.as_str()),
            "예상 밖 요청: {p}"
        );
    }
    assert!(
        !f.paths
            .iter()
            .any(|p| p.contains("credit") || p.contains("billing"))
    );
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn round_claude_code() -> R<()> {
    full_round("claude-code").await
}

#[tokio::test(flavor = "multi_thread")]
async fn round_codex() -> R<()> {
    full_round("codex").await
}

#[tokio::test(flavor = "multi_thread")]
async fn round_opencode() -> R<()> {
    full_round("opencode").await
}

/// 근거 기록을 못 올리면 그 도구 호출은 실패 — AI 는 결과를 받지 못한다
#[tokio::test(flavor = "multi_thread")]
async fn evidence_upload_failure_fails_the_tool() -> R<()> {
    let e = fake_pes("claude-code", true).await?;
    let mut child = spawn_bridge(&e, "claude-code", false, true)?;
    let ok = wait_for(&e.st, 60, |f| {
        !f.submits.is_empty() && has_log(f, "bridge_round_end")
    })
    .await;
    let _ = child.kill().await;
    assert!(ok, "라운드가 끝나지 않았어요");
    let log = ai_log(&e.log);
    let res = step(&log, "results").ok_or("가짜 AI 결과가 없어요")?;
    assert_eq!(res.pointer("/kosis/isError"), Some(&json!(true)));
    assert!(
        res.get("tools")
            .and_then(Value::as_array)
            .is_some_and(|t| !t.contains(&json!("ego_browser"))),
        "「PES」 프로필이 없으면 ego_browser 를 끈다"
    );
    let text = res
        .pointer("/kosis/text")
        .and_then(Value::as_str)
        .unwrap_or_default();
    assert!(text.contains("근거 기록을 PES 에 올리지 못해"), "{text}");
    assert!(
        !text.contains("51751065"),
        "실패한 조회의 결과는 AI 에 주지 않아요"
    );
    assert!(
        res.get("fetch_error")
            .and_then(Value::as_str)
            .is_some_and(|t| t.contains("근거 기록을 PES 에 올리지 못해"))
    );
    let f = lock(&e.st);
    assert!(f.evidence.is_empty());
    assert!(
        f.logs
            .iter()
            .filter(|l| l.get("action") == Some(&json!("bridge_evidence_fail")))
            .count()
            >= 2
    );
    let end = f
        .logs
        .iter()
        .find(|l| l.get("action") == Some(&json!("bridge_round_end")))
        .ok_or("round_end")?;
    assert!(
        end.pointer("/detail/evidence_failed")
            .and_then(Value::as_u64)
            .unwrap_or(0)
            >= 2
    );
    let details = f
        .merges
        .first()
        .and_then(|m| m.pointer("/items/0/details"))
        .and_then(Value::as_str)
        .unwrap_or_default();
    assert!(details.contains("[^unverified]") && !details.contains("[^ev_"));
    Ok(())
}

async fn control_health(home: &Path) -> Option<pes_update_core::control::Health> {
    let l = pes_update_core::layout::Layout::new(home.join(".pes").join("bridge"));
    let c = pes_update_core::control::Client::new(pes_update_core::control::read_info(&l)?).ok()?;
    c.health().await.ok()
}

/// 업데이터 건강 확인이 보는 「준비됨」은 PES 컴퓨터 확인을 통과한 뒤에만, 「알림 붙음」은 /mcp/live 에 붙어 있을 때
#[tokio::test(flavor = "multi_thread")]
async fn control_ready_only_after_pes() -> R<()> {
    // 막힌 컴퓨터 — 제어 창구는 열리지만 준비됨이 아니다
    let e = fake_pes("claude-code", false).await?;
    lock(&e.st).deny_computer = true;
    let mut child = spawn_bridge(&e, "claude-code", false, false)?;
    let t = Instant::now();
    let mut seen = None;
    while t.elapsed() < Duration::from_secs(15) {
        if let Some(h) = control_health(e.home.path()).await
            && lock(&e.st).paths.iter().any(|p| p == "/mcp/computer")
        {
            tokio::time::sleep(Duration::from_millis(500)).await;
            seen = control_health(e.home.path()).await;
            if seen.is_none() {
                seen = Some(h);
            }
            break;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    let _ = child.kill().await;
    let h = seen.ok_or("제어 창구가 열리지 않았거나 컴퓨터 확인을 하지 않았어요")?;
    assert_ne!(
        h.state, "ready",
        "PES 가 이 컴퓨터를 막았는데 준비됨으로 알림"
    );
    assert!(!h.live_connected);

    // 허용된 컴퓨터 — 준비됨 + 알림 붙음
    let e2 = fake_pes("claude-code", false).await?;
    let mut child2 = spawn_bridge(&e2, "claude-code", false, false)?;
    let t2 = Instant::now();
    let mut ok = None;
    while t2.elapsed() < Duration::from_secs(20) {
        if let Some(h) = control_health(e2.home.path()).await
            && h.state == "ready"
            && h.live_connected
        {
            ok = Some(h);
            break;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    let _ = child2.kill().await;
    assert!(
        ok.is_some(),
        "허용된 컴퓨터인데 준비됨 · 알림 붙음이 아님: {:?}",
        control_health(e2.home.path()).await
    );
    Ok(())
}

/// 컴퓨터 확인을 마친 뒤 제어 창구 상태를 잠깐 지켜본다(마지막으로 본 것)
async fn state_after_check(
    e: &Env,
    want: &str,
    secs: u64,
) -> Option<pes_update_core::control::Health> {
    let t = Instant::now();
    let mut last = None;
    while t.elapsed() < Duration::from_secs(secs) {
        if lock(&e.st).paths.iter().any(|p| p == "/mcp/computer")
            && let Some(h) = control_health(e.home.path()).await
        {
            let hit = h.state == want;
            last = Some(h);
            if hit {
                break;
            }
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    last
}

/// (재검수 2) 「준비됨」은 컴퓨터 확인과 알림 연결을 모두 마친 뒤. 그 전에는 왜 준비되지 못했는지 알린다 —
/// PES 가 막음 = blocked, PES 에 닿지 않음(컴퓨터 확인 오류 · 알림 붙기 실패) = offline. 업데이터가 판 탓인지 가린다
#[tokio::test(flavor = "multi_thread")]
async fn control_state_tells_why_not_ready() -> R<()> {
    // 컴퓨터는 허용인데 알림에 붙지 못함 → 준비됨 아님(offline), 붙으면 준비됨
    let e = fake_pes("claude-code", false).await?;
    lock(&e.st).live_down = true;
    let mut child = spawn_bridge(&e, "claude-code", false, false)?;
    let h = state_after_check(&e, "offline", 10).await;
    assert_eq!(
        h.as_ref().map(|h| h.state.as_str()),
        Some("offline"),
        "알림에 못 붙었는데: {h:?}"
    );
    lock(&e.st).live_down = false;
    let h2 = state_after_check(&e, "ready", 20).await;
    let _ = child.kill().await;
    assert!(
        h2.as_ref()
            .is_some_and(|h| h.state == "ready" && h.live_connected),
        "알림에 붙은 뒤 준비됨 아님: {h2:?}"
    );

    // PES 가 막음 → blocked
    let e2 = fake_pes("claude-code", false).await?;
    lock(&e2.st).deny_computer = true;
    let mut c2 = spawn_bridge(&e2, "claude-code", false, false)?;
    let h3 = state_after_check(&e2, "blocked", 10).await;
    let _ = c2.kill().await;
    assert_eq!(
        h3.as_ref().map(|h| h.state.as_str()),
        Some("blocked"),
        "막힌 컴퓨터: {h3:?}"
    );

    // 컴퓨터 확인이 오류(PES 고장 · 끊김) → offline
    let e3 = fake_pes("claude-code", false).await?;
    lock(&e3.st).computer_down = true;
    let mut c3 = spawn_bridge(&e3, "claude-code", false, false)?;
    let h4 = state_after_check(&e3, "offline", 10).await;
    let _ = c3.kill().await;
    assert_eq!(
        h4.as_ref().map(|h| h.state.as_str()),
        Some("offline"),
        "PES 고장: {h4:?}"
    );
    Ok(())
}

/// 제어 창구 상태가 want 가 되기를 기다린다(마지막으로 본 것)
async fn wait_state(e: &Env, want: &str, secs: u64) -> Option<pes_update_core::control::Health> {
    let t = Instant::now();
    let mut last = None;
    while t.elapsed() < Duration::from_secs(secs) {
        if let Some(h) = control_health(e.home.path()).await {
            let hit = h.state == want;
            last = Some(h);
            if hit {
                break;
            }
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    last
}

/// (브리지 재검수 3 · 2) PES 가 판이 낮다고 하면(update_required) 「막힘」이 아니라 「판이 낮음(outdated)」 —
/// 업데이터가 막힌 컴퓨터처럼 끝없이 기다리지 않고 더 새 판을 찾는다. 컴퓨터 확인 · 알림 어디서 받든 같다
#[tokio::test(flavor = "multi_thread")]
async fn control_state_outdated_when_pes_wants_newer() -> R<()> {
    for at in ["computer", "live"] {
        let e = fake_pes_with("claude-code", |f| {
            f.no_round = true;
            f.min_at = at;
        })
        .await?;
        let mut child = spawn_bridge(&e, "claude-code", false, false)?;
        let h = wait_state(&e, "outdated", 20).await;
        let _ = child.kill().await;
        assert_eq!(
            h.as_ref().map(|h| h.state.as_str()),
            Some("outdated"),
            "{at} 에서 판이 낮다고 했는데: {h:?}"
        );
    }
    Ok(())
}

/// (브리지 재검수 3 · 3) 일할 계정이 없으면(로그인 기다림 · PES 가 키를 받지 않음) 「계정 없음(unlinked)」 — 판 탓이 아니다
#[tokio::test(flavor = "multi_thread")]
async fn control_state_unlinked_without_working_account() -> R<()> {
    // 죽은 키(PES /mcp/me 401)
    let e = fake_pes_with("claude-code", |f| f.no_round = true).await?;
    std::fs::write(accounts(&e).join("a1/key"), "pes_deadkey0123456789abcdefgh")?;
    let mut child = spawn_bridge(&e, "claude-code", false, false)?;
    let h = wait_state(&e, "unlinked", 20).await;
    let _ = child.kill().await;
    assert_eq!(
        h.as_ref().map(|h| h.state.as_str()),
        Some("unlinked"),
        "죽은 키: {h:?}"
    );
    // 계정이 하나도 없음 — 브라우저 「허용」을 기다리는 동안(시험은 가짜 open)
    let e2 = fake_pes_with("claude-code", |f| f.no_round = true).await?;
    std::fs::remove_dir_all(accounts(&e2))?;
    let port = free_port()?.to_string();
    let mut c2 = spawn_bridge_with(
        &e2,
        "claude-code",
        false,
        false,
        &[],
        &[("PES_BRIDGE_PORT", &port)],
    )?;
    let h2 = wait_state(&e2, "unlinked", 20).await;
    let _ = c2.kill().await;
    assert_eq!(
        h2.as_ref().map(|h| h.state.as_str()),
        Some("unlinked"),
        "계정 없음: {h2:?}"
    );
    Ok(())
}

/// (브리지 재검수 3 · 4) 한 계정은 막혔고 다른 계정은 일꾼을 만들지 못했다(bridge_for 실패) — 막힘(blocked)으로 숨기지 않는다.
/// 막힘이면 업데이터가 끝없이 기다리는데, 일꾼을 못 만든 것은 판 탓일 수 있다(degraded)
#[tokio::test(flavor = "multi_thread")]
async fn control_state_not_blocked_when_another_account_failed() -> R<()> {
    let e = fake_pes_with("claude-code", |f| {
        f.no_round = true;
        f.deny_computer = true;
    })
    .await?;
    let acc = accounts(&e);
    // a2: 기기 키 자리(device.json)가 폴더라 일꾼을 만들지 못한다
    std::fs::create_dir_all(acc.join("a2/device.json"))?;
    std::fs::write(acc.join("a2/key"), KEY2)?;
    let mut child = spawn_bridge(&e, "claude-code", false, false)?;
    let h = wait_state(&e, "degraded", 20).await;
    let _ = child.kill().await;
    assert_eq!(
        h.as_ref().map(|h| h.state.as_str()),
        Some("degraded"),
        "a1 막힘 + a2 일꾼 실패: {h:?}"
    );
    Ok(())
}

/// (합치기) 컴퓨터 확인에서 막혀 10분을 기다리는 동안에도 업데이터가 drain · exit 하면 곧 끝나고 제어 창구 기록을 지운다
#[tokio::test(flavor = "multi_thread")]
async fn exit_while_waiting_for_computer() -> R<()> {
    let e = fake_pes("claude-code", false).await?;
    lock(&e.st).deny_computer = true;
    let mut child = spawn_bridge(&e, "claude-code", false, false)?;
    let h = state_after_check(&e, "blocked", 15).await;
    assert_eq!(
        h.as_ref().map(|h| h.state.as_str()),
        Some("blocked"),
        "막힌 컴퓨터: {h:?}"
    );
    let l = pes_update_core::layout::Layout::new(e.home.path().join(".pes").join("bridge"));
    let info = pes_update_core::control::read_info(&l).ok_or("control.json 없음")?;
    let c = pes_update_core::control::Client::new(info)?;
    c.drain(60).await?;
    c.exit().await?;
    let st = tokio::time::timeout(Duration::from_secs(10), child.wait()).await;
    let st = match st {
        Ok(s) => s?,
        Err(_) => {
            let _ = child.kill().await;
            return Err("exit 를 받고도 10초 안에 끝나지 않았어요".into());
        }
    };
    assert!(st.success(), "끝난 꼴: {st}");
    assert!(
        pes_update_core::control::read_info(&l).is_none(),
        "끝날 때 control.json 을 지워야 해요"
    );
    Ok(())
}

/// (합치기) 업데이터가 drain(교체 준비)을 걸면 상시 실행은 새 일을 시작하지 않고 미룬다 — 풀리면 그 일을 한다
#[tokio::test(flavor = "multi_thread")]
async fn drain_defers_work_until_undrain() -> R<()> {
    let e = fake_pes("claude-code", false).await?;
    // 컴퓨터 확인 오류(5초 뒤 다시) 동안 drain 을 건다 — 붙기 전이라 도는 일이 없다
    lock(&e.st).computer_down = true;
    let mut child = spawn_bridge(&e, "claude-code", false, false)?;
    let h = state_after_check(&e, "offline", 15).await;
    assert_eq!(
        h.as_ref().map(|h| h.state.as_str()),
        Some("offline"),
        "{h:?}"
    );
    let l = pes_update_core::layout::Layout::new(e.home.path().join(".pes").join("bridge"));
    let c = pes_update_core::control::Client::new(
        pes_update_core::control::read_info(&l).ok_or("control.json 없음")?,
    )?;
    c.drain(600).await?;
    lock(&e.st).computer_down = false;
    // 알림에 붙어 준비됨이 되지만 drain 중이라 라운드를 돌리지 않는다
    let ready = state_after_check(&e, "ready", 30).await;
    assert_eq!(
        ready.as_ref().map(|h| h.state.as_str()),
        Some("ready"),
        "{ready:?}"
    );
    // 라운드를 시작하면 곧 beat 를 보낸다 — 12초 동안 beat · 제출 · AI 실행이 없어야 한다
    let early = wait_for(&e.st, 12, |f| !f.beats.is_empty() || !f.submits.is_empty()).await
        || step(&ai_log(&e.log), "run").is_some();
    if early {
        let _ = child.kill().await;
        return Err("drain 중인데 라운드를 돌렸어요".into());
    }
    c.undrain().await?;
    let done = wait_for(&e.st, 60, |f| !f.submits.is_empty()).await;
    let _ = child.kill().await;
    assert!(done, "drain 을 푼 뒤 미룬 라운드를 하지 않았어요");
    Ok(())
}

/// 배포 검사(scripts/release-check.sh)가 읽는 빌드 정보 — 시험 빌드인지 · 운영 키 수
#[test]
fn build_info_names_trust() -> R<()> {
    // 빈 HOME · 닿지 않는 PES — 이 인자를 모르는 판이 진짜 계정으로 켜지지 않게
    let home = tempfile::tempdir()?;
    let o = std::process::Command::new(env!("CARGO_BIN_EXE_pes-bridge"))
        .arg("--build-info")
        .env("HOME", home.path())
        .env_remove("PES_BRIDGE_CONF")
        .env_remove("XDG_CONFIG_HOME")
        .env("PES_BASE", "http://127.0.0.1:1")
        .output()?;
    let s = String::from_utf8_lossy(&o.stdout);
    assert!(o.status.success(), "--build-info 실패: {s}");
    assert!(
        s.starts_with("pes-bridge rust-")
            && s.contains(" trust=")
            && s.contains(" production_keys="),
        "빌드 정보 꼴: {s}"
    );
    Ok(())
}

/// 막는 인자가 듣지 않는 옛 판 AI 는 라운드를 받지 않고 까닭을 알린다
#[tokio::test(flavor = "multi_thread")]
async fn old_ai_is_refused() -> R<()> {
    for engine in ["claude-code", "codex", "opencode"] {
        let e = fake_pes(engine, false).await?;
        let mut child = spawn_bridge(&e, engine, true, false)?;
        let ok = wait_for(&e.st, 30, |f| has_log(f, "bridge_round_refused")).await;
        let _ = child.kill().await;
        assert!(ok, "{engine}: 거부 로그가 없어요");
        let f = lock(&e.st);
        assert!(
            f.submits.is_empty() && f.evidence.is_empty(),
            "{engine}: 라운드를 돌리면 안 돼요"
        );
        assert!(
            step(&ai_log(&e.log), "run").is_none(),
            "{engine}: AI 를 띄우면 안 돼요"
        );
        let beat = f
            .beats
            .iter()
            .find(|b| b.get("phase") == Some(&json!("error")))
            .ok_or("error beat")?;
        assert!(
            beat.get("error")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .contains("업데이트"),
            "{engine}: {beat}"
        );
        let r = f
            .logs
            .iter()
            .find(|l| l.get("action") == Some(&json!("bridge_round_refused")))
            .ok_or("refused")?;
        assert_eq!(r.get("result"), Some(&json!("denied")));
    }
    Ok(())
}

// ───────── 티켓 23 ─────────

fn accounts(e: &Env) -> PathBuf {
    e.home.path().join(".config/pes-bridge/accounts")
}

/// 명령 하나(--list · --remove …)를 돌려 (성공, 표준 출력)
async fn cmd(e: &Env, args: &[&str]) -> R<(bool, String)> {
    let out = tokio::process::Command::new(env!("CARGO_BIN_EXE_pes-bridge"))
        .args(args)
        .env("HOME", e.home.path())
        .env_remove("PES_BRIDGE_CONF")
        .env("PES_BASE", &e.base)
        .output()
        .await?;
    Ok((
        out.status.success(),
        String::from_utf8_lossy(&out.stdout).into_owned(),
    ))
}

fn free_port() -> R<u16> {
    let l = std::net::TcpListener::bind("127.0.0.1:0")?;
    Ok(l.local_addr()?.port())
}

/// pes-bridge --add --no-open 을 돌리고, 사람이 브라우저에서 「허용」한 것처럼 callback 에 code 를 보낸다
async fn add_account(e: &Env, code: &str, port: u16) -> R<(bool, String)> {
    add_account_with(e, code, port, false).await
}

/// wrong_first: 허용 전에 state 가 틀린 요청(다른 탭 · 낡은 주소 · 남이 두드림)이 먼저 온다
async fn add_account_with(e: &Env, code: &str, port: u16, wrong_first: bool) -> R<(bool, String)> {
    use tokio::io::AsyncBufReadExt;
    let mut child = tokio::process::Command::new(env!("CARGO_BIN_EXE_pes-bridge"))
        .args(["--add", "--no-open"])
        .env("HOME", e.home.path())
        .env_remove("PES_BRIDGE_CONF")
        .env("PES_BASE", &e.base)
        .env("PES_BRIDGE_PORT", port.to_string())
        .stdout(std::process::Stdio::piped())
        .kill_on_drop(true)
        .spawn()?;
    let so = child.stdout.take().ok_or("stdout")?;
    let mut lines = tokio::io::BufReader::new(so).lines();
    let mut all = String::new();
    let mut url = None;
    while let Ok(Ok(Some(l))) =
        tokio::time::timeout(Duration::from_secs(20), lines.next_line()).await
    {
        all.push_str(&l);
        all.push('\n');
        if let Some(u) = l.strip_prefix("AUTHORIZE_URL ") {
            url = Some(u.to_string());
            break;
        }
    }
    let url = url.ok_or(format!("허용 주소가 나오지 않았어요: {all}"))?;
    assert!(
        !url.contains(OAUTH_7) && !url.contains(KEY),
        "허용 주소에 토큰이 없어요"
    );
    let q = url.split_once('?').map(|x| x.1).unwrap_or_default();
    let get = |k: &str| {
        url::form_urlencoded::parse(q.as_bytes())
            .find(|(n, _)| n == k)
            .map(|(_, v)| v.into_owned())
            .unwrap_or_default()
    };
    assert_eq!(get("code_challenge_method"), "S256");
    assert_eq!(get("client_id"), "cid-test");
    let redirect = get("redirect_uri");
    assert_eq!(redirect, format!("http://127.0.0.1:{port}/callback"));
    if wrong_first {
        let bad = reqwest::get(format!("{redirect}?code=evil&state=wrong")).await?;
        assert!(
            !bad.status().is_success(),
            "state 가 틀린 요청은 받지 않아요"
        );
    }
    let cb = format!("{redirect}?code={code}&state={}", get("state"));
    let r = reqwest::get(&cb).await?;
    assert!(r.text().await?.contains("연결했어요"));
    let st = tokio::time::timeout(Duration::from_secs(20), child.wait()).await??;
    while let Ok(Ok(Some(l))) =
        tokio::time::timeout(Duration::from_secs(5), lines.next_line()).await
    {
        all.push_str(&l);
        all.push('\n');
    }
    Ok((st.success(), all))
}

/// --list · --remove 는 토큰을 갱신하지 않는다 — 갱신하면 PES 가 예전 토큰을 끊어 켜져 있는 브리지의 AI 실행이 401 로 끊긴다(FIX-t23-t24-2 ticket-23 2)
#[tokio::test(flavor = "multi_thread")]
async fn cli_commands_do_not_refresh_tokens() -> R<()> {
    let e = fake_pes_with("claude-code", |f| f.no_round = true).await?;
    let a1 = accounts(&e).join("a1");
    std::fs::remove_file(a1.join("key"))?;
    // 만료 한 시간 전 — 상시 실행이라면 갱신할 때
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_millis() as i64;
    let tok = json!({ "client_id": "cid-test", "access": OAUTH_7, "refresh": "r-test", "exp": now + 3_600_000 }).to_string();
    std::fs::write(a1.join("token.json"), &tok)?;
    let (ok, out) = cmd(&e, &["--list"]).await?;
    assert!(ok && out.contains("a1  t22@example.com"), "{out}");
    let (ok, out) = cmd(&e, &["--remove", "nobody@example.com"]).await?;
    assert!(!ok, "{out}");
    let hits = lock(&e.st)
        .paths
        .iter()
        .filter(|p| p.as_str() == "/oauth/token")
        .count();
    assert_eq!(hits, 0, "CLI 는 토큰을 갱신하지 않아요");
    assert_eq!(std::fs::read_to_string(a1.join("token.json"))?, tok);
    // 이미 만료된 토큰 — 갱신하지 않고 「만료」로 보인다(켜져 있는 브리지가 갱신한다)
    let tok = json!({ "client_id": "cid-test", "access": OAUTH_7, "refresh": "r-test", "exp": now - 1000 }).to_string();
    std::fs::write(a1.join("token.json"), &tok)?;
    let (ok, out) = cmd(&e, &["--list"]).await?;
    assert!(ok && out.contains("a1  (토큰 만료"), "{out}");
    assert!(!lock(&e.st).paths.iter().any(|p| p == "/oauth/token"));
    Ok(())
}

/// 여러 계정: 예전 한 계정 설치를 옮겨 오고 · 붙이고(OAuth) · 같은 사람은 하나로 · 목록 · 떼기
#[tokio::test(flavor = "multi_thread")]
async fn accounts_add_list_remove() -> R<()> {
    let e = fake_pes_with("claude-code", |f| f.no_round = true).await?;
    // 예전 Node 브리지의 한 계정 설치(~/.config/pes-bridge/key)
    std::fs::remove_dir_all(accounts(&e))?;
    let conf = e.home.path().join(".config/pes-bridge");
    std::fs::write(conf.join("key"), KEY2)?;
    let (ok, out) = cmd(&e, &["--list"]).await?;
    assert!(
        ok && out.contains("a1  two@example.com"),
        "예전 연결을 a1 로 옮겨 와요: {out}"
    );
    assert!(!conf.join("key").exists() && accounts(&e).join("a1/key").is_file());

    let port = free_port()?;
    let (ok, out) = add_account(&e, "c7", port).await?;
    assert!(ok, "{out}");
    assert!(out.contains("계정 a2 (t22@example.com)"), "{out}");
    let tok: Value = serde_json::from_str(&std::fs::read_to_string(
        accounts(&e).join("a2/token.json"),
    )?)?;
    assert_eq!(tok.get("access"), Some(&json!(OAUTH_7)));
    assert_eq!(tok.get("client_id"), Some(&json!("cid-test")));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(accounts(&e).join("a2/token.json"))?
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o600, "토큰 파일은 나만 읽어요");
    }
    let me: Value =
        serde_json::from_str(&std::fs::read_to_string(accounts(&e).join("a2/me.json"))?)?;
    assert_eq!(me.get("id"), Some(&json!(7)));

    // 같은 사람(7)을 다시 「허용」 → PES 는 한 사람에 연결 하나: 예전 폴더(a2)를 지우고 새 연결(a3)로
    let (ok, out) = add_account(&e, "c7", port).await?;
    assert!(ok && out.contains("이미 a2 로 붙어 있었어요"), "{out}");
    assert!(!accounts(&e).join("a2").exists() && accounts(&e).join("a3/token.json").is_file());

    // 다른 사람(9)은 따로 붙는다
    let (ok, out) = add_account(&e, "c9", port).await?;
    assert!(ok && out.contains("계정 a4 (nine@example.com)"), "{out}");

    let (_, out) = cmd(&e, &["--list"]).await?;
    for want in [
        "a1  two@example.com",
        "a3  t22@example.com",
        "a4  nine@example.com",
    ] {
        assert!(out.contains(want), "{want}: {out}");
    }
    // 허용하지 않음(code 틀림) → 실패, 만들던 폴더는 남기지 않는다
    let (ok, _) = add_account(&e, "bad", port).await?;
    assert!(!ok);
    assert!(!accounts(&e).join("a5").exists());

    let (ok, out) = cmd(&e, &["--remove", "t22@example.com"]).await?;
    assert!(ok && out.contains("계정 a3 을(를) 뗐어요"), "{out}");
    let (ok, out) = cmd(&e, &["--remove", "a4"]).await?;
    assert!(ok && out.contains("a4"), "{out}");
    let (ok, out) = cmd(&e, &["--remove", "a9"]).await?;
    assert!(!ok && out.contains("없는 계정"), "{out}");
    let (_, out) = cmd(&e, &["--list"]).await?;
    assert!(
        out.contains("a1  two@example.com") && !out.contains("a3") && !out.contains("a4"),
        "{out}"
    );
    Ok(())
}

/// 로그인 연결: state 가 틀린 요청 하나로 실패하지 않고, 맞는 「허용」을 계속 기다린다
#[tokio::test(flavor = "multi_thread")]
async fn add_waits_past_wrong_state() -> R<()> {
    let e = fake_pes_with("claude-code", |f| f.no_round = true).await?;
    std::fs::remove_dir_all(accounts(&e))?;
    let (ok, out) = add_account_with(&e, "c7", free_port()?, true).await?;
    assert!(ok, "{out}");
    assert!(out.contains("t22@example.com"), "{out}");
    let tok: Value = serde_json::from_str(&std::fs::read_to_string(
        accounts(&e).join("a1/token.json"),
    )?)?;
    assert_eq!(tok.get("access"), Some(&json!(OAUTH_7)));
    Ok(())
}

/// 상시 실행: 계정 여럿을 함께 붙이고, 끊긴 같은 사람 폴더는 지우고, 떼면 끊고, 더하면 30초 안에 붙는다
#[tokio::test(flavor = "multi_thread")]
async fn daemon_runs_every_account() -> R<()> {
    let e = fake_pes_with("claude-code", |f| f.no_round = true).await?;
    let acc = accounts(&e);
    std::fs::create_dir_all(acc.join("a2"))?;
    std::fs::write(acc.join("a2/key"), KEY2)?;
    // a3: 끊긴 연결(401) — 예전에 사람 7 이었다(a1 과 같은 사람) → 지운다
    std::fs::create_dir_all(acc.join("a3"))?;
    std::fs::write(acc.join("a3/key"), KEY_DEAD)?;
    std::fs::write(
        acc.join("a3/me.json"),
        r#"{"id":7,"email":"t22@example.com"}"#,
    )?;
    let out = e.home.path().join("bridge-out.log");
    let mut child = spawn_bridge_logged(&e, &out)?;
    let both = wait_for(&e.st, 30, |f| {
        f.live_open.contains(&"a1".to_string()) && f.live_open.contains(&"a2".to_string())
    })
    .await;
    assert!(both, "두 계정이 알림에 붙어요: {:?}", lock(&e.st).live_open);
    let p2 = local_port(&out, "a2").ok_or("a2 의 pes_local 포트가 로그에 없어요")?;
    let p1 = local_port(&out, "a1").ok_or("a1 의 pes_local 포트가 로그에 없어요")?;
    assert!(
        tokio::net::TcpStream::connect(("127.0.0.1", p2))
            .await
            .is_ok()
    );
    assert!(
        !acc.join("a3").exists(),
        "같은 사람의 끊긴 연결 폴더는 지워요"
    );
    assert!(!lock(&e.st).live_open.contains(&"a3".to_string()));
    // 떼기(a2 폴더 지움)와 더하기(a4) — 30초마다 본다
    std::fs::remove_dir_all(acc.join("a2"))?;
    std::fs::create_dir_all(acc.join("a4"))?;
    std::fs::write(acc.join("a4/key"), KEY3)?;
    let ok = wait_for(&e.st, 45, |f| {
        f.live_open.contains(&"a4".to_string()) && f.live_closed.contains(&"a2".to_string())
    })
    .await;
    // 브리지를 끄기 전에 본다 — 끄면 a1 알림도 끊겨 끊김 목록에 들어간다(예전 시험이 가끔 실패한 까닭)
    let (open, closed, bad_sig) = {
        let f = lock(&e.st);
        (f.live_open.to_vec(), f.live_closed.to_vec(), f.bad_sig)
    };
    tokio::time::sleep(Duration::from_millis(300)).await;
    let local2 = tokio::net::TcpStream::connect(("127.0.0.1", p2))
        .await
        .is_ok();
    let local1 = tokio::net::TcpStream::connect(("127.0.0.1", p1))
        .await
        .is_ok();
    let _ = child.kill().await;
    assert!(
        ok,
        "뗀 계정은 끊고 더한 계정은 붙어요: 붙음 {open:?} 끊김 {closed:?}"
    );
    assert!(
        !closed.contains(&"a1".to_string()),
        "다른 계정은 그대로예요"
    );
    assert!(!local2, "뗀 계정의 pes_local 서버도 멈춰요(포트 {p2})");
    assert!(local1, "다른 계정의 pes_local 은 그대로예요");
    assert_eq!(bad_sig, 0, "계정마다 자기 기기 키로 서명해요");
    Ok(())
}

/// 상시 실행: PES 가 잠깐 답하지 못하면(503) 같은 사람의 폴더를 지우지 않고, 멈춘 계정 작업은 다시 띄운다
#[tokio::test(flavor = "multi_thread")]
async fn daemon_keeps_unsure_accounts_and_restarts_finished_ones() -> R<()> {
    let e = fake_pes_with("claude-code", |f| {
        f.no_round = true;
        f.me_503 = vec![KEY_FLAKY.to_string()];
    })
    .await?;
    let acc = accounts(&e);
    // a2: 기기 키 자리(device.json)가 폴더라 계정 작업이 켜자마자 멈춘다
    std::fs::create_dir_all(acc.join("a2/device.json"))?;
    std::fs::write(acc.join("a2/key"), KEY2)?;
    // a3: 예전에 사람 7(a1 과 같은 사람) — PES 가 지금 503 이라 끊긴 것인지 모른다 → 지우지 않는다
    std::fs::create_dir_all(acc.join("a3"))?;
    std::fs::write(acc.join("a3/key"), KEY_FLAKY)?;
    std::fs::write(
        acc.join("a3/me.json"),
        r#"{"id":7,"email":"t22@example.com"}"#,
    )?;
    let mut child = spawn_bridge(&e, "claude-code", false, false)?;
    let a1 = wait_for(&e.st, 30, |f| f.live_open.contains(&"a1".to_string())).await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    let a3_kept = acc.join("a3").exists();
    // 같은 사람(7)의 새 연결(a5)이 생겼는데 a1 확인이 503 — 살아 있는지 모르니 a1 을 지우지 않는다
    lock(&e.st).me_503.push(KEY.to_string());
    std::fs::create_dir_all(acc.join("a5"))?;
    std::fs::write(
        acc.join("a5/token.json"),
        json!({ "client_id": "cid-test", "access": OAUTH_7, "refresh": "r", "exp": 4_102_444_800_000i64 }).to_string(),
    )?;
    // a2 를 고치면 다음 확인(30초) 때 다시 붙는다
    std::fs::remove_dir_all(acc.join("a2/device.json"))?;
    let a2 = wait_for(&e.st, 45, |f| f.live_open.contains(&"a2".to_string())).await;
    let (open, closed) = {
        let f = lock(&e.st);
        (f.live_open.to_vec(), f.live_closed.to_vec())
    };
    let a1_kept = acc.join("a1").exists();
    let _ = child.kill().await;
    assert!(a1, "a1 이 붙어요: {open:?}");
    assert!(
        a3_kept,
        "PES 가 503 이면 같은 사람의 폴더(a3)를 지우지 않아요"
    );
    assert!(a2, "멈춘 계정 작업(a2)은 다시 띄워요: {open:?}");
    assert!(
        a1_kept && !closed.contains(&"a1".to_string()),
        "살아 있는지 모르는 a1 을 지우거나 끊지 않아요: 끊김 {closed:?}"
    );
    Ok(())
}

/// 채팅 답 · 다듬기: 라운드와 따로, PES 도구만(pes_local · 웹 없음)
async fn chat_and_polish(engine: &str) -> R<()> {
    let e = fake_pes_with(engine, |f| {
        f.no_round = true;
        f.chat_on = true;
        f.polish_on = true;
    })
    .await?;
    let mut child = spawn_bridge(&e, engine, false, false)?;
    let ok = wait_for(&e.st, 60, |f| {
        !f.answers.is_empty()
            && !f.polished.is_empty()
            && has_log(f, "bridge_chat_end")
            && has_log(f, "bridge_polish_end")
    })
    .await;
    let _ = child.kill().await;
    let log = ai_log(&e.log);
    if let Some(err) = step(&log, "error") {
        return Err(format!("가짜 AI 오류: {err}").into());
    }
    assert!(ok, "{engine}: 채팅 · 다듬기가 끝나지 않았어요");
    let f = lock(&e.st);
    assert_eq!(f.answers.first().and_then(|a| a.get("id")), Some(&json!(1)));
    assert_eq!(
        f.polished.first().and_then(|a| a.get("text")),
        Some(&json!("다듬을 글입니다[^ev_abcdefgh234567qr].")),
        "각주 표시는 그대로"
    );
    for k in ["chat", "polish"] {
        let s = step(&log, k).ok_or(format!("{k} 단계"))?;
        assert_eq!(
            s.get("has_local"),
            Some(&json!(false)),
            "{engine} {k}: pes_local 을 주지 않아요"
        );
        assert_eq!(s.get("only"), Some(&json!(true)));
        assert!(
            f.beats.iter().any(|b| b.get("kind") == Some(&json!(k)) && b.get("phase") == Some(&json!("done"))),
            "{engine} {k}: 끝 신호 {:?}",
            f.beats
        );
        let run = log
            .iter()
            .find(|x| x.get("step") == Some(&json!("run")) && x.get("kind") == Some(&json!(k)))
            .ok_or("run")?;
        let argv = run.get("argv").map(Value::to_string).unwrap_or_default();
        match engine {
            "claude-code" => {
                assert!(argv.contains("--restricted") && argv.contains("--strict-mcp-config"));
                assert!(
                    !argv.contains("WebSearch")
                        && !argv.contains("WebFetch")
                        && !argv.contains("pes_local")
                        && !argv.contains("Bash"),
                    "{argv}"
                );
            }
            "codex" => {
                // Windows 는 권한 프로필이 없어 workspace-write + 네트워크 끄기(engine.rs)
                let net = if cfg!(windows) {
                    "sandbox_workspace_write.network_access=false"
                } else {
                    "network={enabled=false}"
                };
                assert!(
                    argv.contains("web_search=\\\"disabled\\\"") && argv.contains(net),
                    "{argv}"
                );
                assert!(!argv.contains("pes_local"));
            }
            _ => {
                assert_eq!(
                    run.pointer("/opencode_config/permission/websearch"),
                    Some(&json!("deny"))
                );
                assert_eq!(
                    run.pointer("/opencode_config/permission/webfetch"),
                    Some(&json!("deny"))
                );
                assert!(run.pointer("/opencode_config/mcp/pes_local").is_none());
            }
        }
        assert_eq!(
            run.pointer("/env/KOSIS_API_KEY"),
            Some(&Value::Null),
            "이 컴퓨터의 조사 도구 키는 넘기지 않아요"
        );
    }
    assert!(
        f.submits.is_empty() && f.evidence.is_empty(),
        "라운드는 돌지 않아요"
    );
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn chat_polish_claude_code() -> R<()> {
    chat_and_polish("claude-code").await
}

#[tokio::test(flavor = "multi_thread")]
async fn chat_polish_codex() -> R<()> {
    chat_and_polish("codex").await
}

#[tokio::test(flavor = "multi_thread")]
async fn chat_polish_opencode() -> R<()> {
    chat_and_polish("opencode").await
}

/// 가짜 기관 서버 — 받은 apiKey 를 적고, 일부러 응답에 키를 섞는다(중계가 지워야 한다)
/// binary: 글이 아닌 응답(application/octet-stream)으로 답한다 — 중계는 이런 응답을 그대로 흘려보낸다
async fn fake_agency(binary: bool) -> R<(String, Arc<Mutex<Vec<String>>>)> {
    let seen: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let s2 = Arc::clone(&seen);
    let app = Router::new().fallback(any(move |uri: axum::http::Uri, h: HeaderMap| {
        let s = Arc::clone(&s2);
        async move {
            let q = uri.query().unwrap_or_default().to_string();
            let key = url::form_urlencoded::parse(q.as_bytes())
                .find(|(k, _)| k == "apiKey")
                .map(|(_, v)| v.into_owned())
                .unwrap_or_default();
            s.lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(format!(
                    "{} {key} relay-token:{}",
                    uri.path(),
                    h.contains_key("x-pes-relay-token")
                ));
            let body = json!({ "echo": key, "rows": [{ "value": 51751065 }] }).to_string();
            let ct = if binary {
                "application/octet-stream"
            } else {
                "application/json"
            };
            (StatusCode::OK, [("content-type", ct)], body).into_response()
        }
    }));
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let base = format!("http://{}", l.local_addr()?);
    tokio::spawn(async move {
        let _ = axum::serve(l, app).await;
    });
    Ok((base, seen))
}

/// 키 중계: PES 에 등록한 키를 금고로 받아(암호문), 조사 CLI 요청의 자리표시에 끼워 기관에 보낸다 — CLI · AI · 근거 기록에는 키가 없다
#[tokio::test(flavor = "multi_thread")]
async fn relay_puts_pes_keys_into_cli_requests() -> R<()> {
    relay_round(false).await
}

/// 키 중계: 기관이 글이 아닌 응답에 키를 섞어 보내도(중계가 지우지 못함) CLI 출력에서 지운다 — 근거 기록 · AI 에는 키가 없다
#[tokio::test(flavor = "multi_thread")]
async fn relay_scrubs_pes_keys_from_binary_answers() -> R<()> {
    relay_round(true).await
}

async fn relay_round(binary: bool) -> R<()> {
    let e = fake_pes_with("claude-code", |f| f.tool_keys = true).await?;
    let (agency, seen) = fake_agency(binary).await?;
    let mut child = spawn_bridge_with(
        &e,
        "claude-code",
        false,
        false,
        &[],
        &[("PES_RELAY_TEST_UPSTREAM", agency.as_str())],
    )?;
    let ok = wait_for(&e.st, 60, |f| {
        !f.submits.is_empty() && has_log(f, "bridge_round_end") && !f.usage.is_empty()
    })
    .await;
    let _ = child.kill().await;
    let log = ai_log(&e.log);
    if let Some(err) = step(&log, "error") {
        return Err(format!("가짜 AI 오류: {err}").into());
    }
    let seen = seen.lock().unwrap_or_else(PoisonError::into_inner).to_vec();
    let f = lock(&e.st);
    assert!(
        ok,
        "라운드 · 사용량 보고가 끝나지 않았어요: usage {:?}",
        f.usage
    );
    assert_eq!(
        seen,
        vec![format!(
            "/openapi/Param/statisticsParameterData.do {RELAY_KOSIS_KEY} relay-token:false"
        )],
        "기관은 실제 키를 받고, 중계 토큰은 기관에 보내지 않아요"
    );
    let krec = f
        .evidence
        .iter()
        .find(|x| {
            x.pointer("/rec/tool") == Some(&json!("pc_kosis"))
                && x.pointer("/rec/status") == Some(&json!("ok"))
        })
        .ok_or("kosis 근거 기록")?;
    let body = krec
        .pointer("/rec/parts/0/body")
        .and_then(Value::as_str)
        .unwrap_or_default();
    assert!(
        body.contains("\"relay\":true") && body.contains("51751065"),
        "{body}"
    );
    assert!(
        body.contains("__PES_KEY_0__"),
        "응답에 섞인 실제 키는 자리표시로 바뀌어요: {body}"
    );
    assert!(!body.contains(RELAY_KOSIS_KEY), "{body}");
    assert!(
        body.contains("\"local_env\":\"\""),
        "중계 모드 CLI 에는 이 컴퓨터의 키 환경 변수를 주지 않아요: {body}"
    );
    let res = step(&log, "results").ok_or("results")?;
    assert!(
        !res.to_string().contains(RELAY_KOSIS_KEY),
        "AI 는 키를 보지 못해요"
    );
    let run = step(&log, "run").ok_or("run")?;
    assert_eq!(
        run.pointer("/env/PES_RELAY_URL"),
        Some(&Value::Null),
        "중계 주소 · 토큰은 AI 가 아니라 조사 CLI 에만 가요"
    );
    assert_eq!(run.pointer("/env/PES_RELAY_TOKEN"), Some(&Value::Null));
    assert_eq!(
        f.usage.first(),
        Some(&json!({ "kosis": [{ "id": 11, "calls": 1, "errors": 0, "limited": 0 }] })),
        "키별 호출 수를 PES 에 올려요"
    );
    assert_eq!(f.bad_sig, 0);
    Ok(())
}

// ───────── 티켓 23 고침: 브리지 판이 낮다(update_required) ─────────

/// 가짜 업데이터(설치 배치 bin/pes-bridge-update)와 브리지가 업데이터를 깨우는 길을 적는 파일.
/// 유닉스: 업데이터 실행 파일(셸 스크립트)이 부른 인자를 한 줄씩 적는다 — 「check --now」.
/// Windows: 브리지는 작업 스케줄러로 깨운다 — 진짜 schtasks 대신 가짜(PES_SCHTASKS, .cmd)가 인자를 적는다. 업데이터 실행 파일은 있기만 하면 된다
struct FakeUpd {
    /// PES_UPDATE_HOME
    root: PathBuf,
    /// 깨운 기록(한 줄에 한 번)
    calls: PathBuf,
    /// 브리지에 줄 환경 변수
    env: Vec<(String, String)>,
    /// 깨운 기록 한 줄의 꼴
    want: String,
}

impl FakeUpd {
    fn env(&self) -> Vec<(&str, &str)> {
        self.env
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect()
    }
}

fn fake_updater(e: &Env) -> R<FakeUpd> {
    let root = e.home.path().join("upd");
    let bin = root.join("bin");
    std::fs::create_dir_all(&bin)?;
    let calls = e.home.path().join("updater-calls.txt");
    let home = (
        "PES_UPDATE_HOME".to_string(),
        root.to_string_lossy().into_owned(),
    );
    #[cfg(unix)]
    let (want, env) = {
        let exe = bin.join("pes-bridge-update");
        std::fs::write(
            &exe,
            format!("#!/bin/sh\necho \"$@\" >> '{}'\n", calls.display()),
        )?;
        exec_bits(&exe)?;
        ("check --now".to_string(), vec![home])
    };
    #[cfg(windows)]
    let (want, env) = {
        std::fs::write(bin.join("pes-bridge-update.exe"), "")?;
        let st = e.home.path().join("fake-schtasks.cmd");
        std::fs::write(&st, format!("@echo %*>> \"{}\"\r\n", calls.display()))?;
        let fake = (
            "PES_SCHTASKS".to_string(),
            st.to_string_lossy().into_owned(),
        );
        (
            "/Run /TN \"PES Bridge Update\"".to_string(),
            vec![home, fake],
        )
    };
    Ok(FakeUpd {
        root,
        calls,
        env,
        want,
    })
}

fn lines_of(p: &Path) -> Vec<String> {
    std::fs::read_to_string(p)
        .unwrap_or_default()
        .lines()
        .map(str::to_string)
        .collect()
}

async fn wait_lines(p: &Path, n: usize, secs: u64) -> bool {
    let t = Instant::now();
    while t.elapsed() < Duration::from_secs(secs) {
        if lines_of(p).len() >= n {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    false
}

/// 업데이터 run 폴더의 「지금 확인」 표시: 빈 파일 · 0600(브리지가 쓰고 업데이터가 읽고 지운다. Windows 는 권한 비트가 없어 빈 파일만 본다)
fn assert_check_now(p: &Path) -> R<()> {
    let m = std::fs::metadata(p).map_err(|e| format!("{} 이 없어요: {e}", p.display()))?;
    assert_eq!(m.len(), 0, "빈 파일이에요");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(m.permissions().mode() & 0o777, 0o600);
    }
    Ok(())
}

/// 컴퓨터 확인(/mcp/computer)에서 판이 낮다 → 안내를 로그 · 작업 로그에 남기고 업데이터에 check --now 를 한 번 부탁, 알림에는 붙지 않는다
#[tokio::test(flavor = "multi_thread")]
async fn update_required_at_computer_asks_updater() -> R<()> {
    let e = fake_pes_with("claude-code", |f| {
        f.no_round = true;
        f.min_at = "computer";
    })
    .await?;
    let fu = fake_updater(&e)?;
    // 지난번 표시가 남아 있다(남이 읽을 수 있는 권한) — 덮어써야 한다
    let check_now = fu.root.join("run").join("check-now");
    std::fs::create_dir_all(fu.root.join("run"))?;
    std::fs::write(&check_now, "old")?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&check_now, std::fs::Permissions::from_mode(0o644))?;
    }
    let out = e.home.path().join("bridge-out.log");
    let mut child = spawn_bridge_logged_with(&e, &out, &fu.env())?;
    let asked = wait_lines(&fu.calls, 1, 30).await;
    let logged = wait_for(&e.st, 10, |f| has_log(f, "bridge_update_required")).await;
    // 「지금 확인」 표시(업데이터가 흩기 없이 바로 확인하고 지운다 — ticket-24) — 빈 파일, 0600
    assert_check_now(&check_now)?;
    tokio::time::sleep(Duration::from_secs(2)).await;
    let log = std::fs::read_to_string(&out).unwrap_or_default();
    let tries = lock(&e.st).live_tries;
    let _ = child.kill().await;
    assert!(asked, "업데이터에 지금 확인을 부탁해요: {log}");
    assert_eq!(lines_of(&fu.calls), vec![fu.want.as_str()]);
    assert!(log.contains(MIN_MSG), "PES 의 안내를 로그에 남겨요: {log}");
    assert!(logged, "PES 작업 로그(bridge_update_required)에도 남겨요");
    assert_eq!(tries, 0, "판이 낮으면 알림에 붙지 않아요");
    Ok(())
}

/// pending_work 가 판이 낮다(빈 목록 + 안내) → 라운드 · 채팅 · 다듬기 갈래가 모두 봐도 업데이터에는 한 번만 부탁하고, AI 는 띄우지 않는다
#[tokio::test(flavor = "multi_thread")]
async fn update_required_in_pending_work_asks_once() -> R<()> {
    let e = fake_pes_with("claude-code", |f| f.min_at = "pending").await?;
    let fu = fake_updater(&e)?;
    let out = e.home.path().join("bridge-out.log");
    let mut child = spawn_bridge_logged_with(&e, &out, &fu.env())?;
    let asked = wait_lines(&fu.calls, 1, 30).await;
    // 알림(붙음 · 일 생김)마다 갈래 셋이 pending_work 를 본다 — 그동안 더 부르지 않는지 본다
    let seen = wait_for(&e.st, 15, |f| {
        f.paths
            .iter()
            .filter(|p| p.as_str() == "mcp:pending_work")
            .count()
            >= 3
    })
    .await;
    tokio::time::sleep(Duration::from_secs(3)).await;
    let log = std::fs::read_to_string(&out).unwrap_or_default();
    let (reported, submits) = {
        let f = lock(&e.st);
        (
            f.logs
                .iter()
                .filter(|l| {
                    l.get("action").and_then(Value::as_str) == Some("bridge_update_required")
                })
                .count(),
            f.submits.len(),
        )
    };
    let _ = child.kill().await;
    assert!(asked, "업데이터에 지금 확인을 부탁해요: {log}");
    assert!(seen, "갈래 셋이 pending_work 를 봐요");
    assert_eq!(
        lines_of(&fu.calls),
        vec![fu.want.as_str()],
        "같은 까닭으로는 한 번만 부탁해요"
    );
    assert_eq!(
        log.matches(MIN_MSG).count(),
        1,
        "안내는 한 번만 남겨요: {log}"
    );
    assert_eq!(reported, 1, "PES 작업 로그에도 한 번");
    assert!(ai_log(&e.log).is_empty(), "AI 는 띄우지 않아요");
    assert_eq!(submits, 0);
    Ok(())
}

/// 알림(/mcp/live)이 403 + update_required → 업데이터에 부탁하고, 곧바로 다시 붙으려 두드리지 않는다(10분 뒤)
#[tokio::test(flavor = "multi_thread")]
async fn update_required_at_live_asks_updater_and_backs_off() -> R<()> {
    let e = fake_pes_with("claude-code", |f| {
        f.no_round = true;
        f.min_at = "live";
    })
    .await?;
    let fu = fake_updater(&e)?;
    let out = e.home.path().join("bridge-out.log");
    let mut child = spawn_bridge_logged_with(&e, &out, &fu.env())?;
    let asked = wait_lines(&fu.calls, 1, 30).await;
    // 예전에는 1 · 2 · 4초 뒤 다시 붙으려 했다
    tokio::time::sleep(Duration::from_secs(8)).await;
    let log = std::fs::read_to_string(&out).unwrap_or_default();
    let tries = lock(&e.st).live_tries;
    let _ = child.kill().await;
    assert!(asked, "업데이터에 지금 확인을 부탁해요: {log}");
    assert_eq!(lines_of(&fu.calls), vec![fu.want.as_str()]);
    assert!(log.contains(MIN_MSG), "PES 의 안내를 로그에 남겨요: {log}");
    // 1번이 맞다. 다만 Windows 에서는 가짜 PES(axum)가 403 뒤 먼저 닫아 첫 손잡기가 드물게 RST(os error 10054)로
    // 끊길 수 있다 — 그때 브리지는 닿지 않음으로 보고 1초 뒤 한 번 더 붙어 403 을 받는다(2번). 예전 고장(1 · 2 · 4초마다 다시)은 8초에 4번 이상
    assert!(
        (1..=2).contains(&tries),
        "판이 낮으면 10분 뒤에 다시 붙어요({tries}번): {log}"
    );
    Ok(())
}

/// (macOS 만: launchd 깨우기 길 — Windows 는 위 시험들이 가짜 schtasks 로 본다)
/// macOS: 업데이터 서비스(launchd plist)가 있으면 launchctl kickstart 로 깨운다 — 업데이터를 브리지 자식으로 띄우지 않는다(가짜 launchctl)
#[cfg(target_os = "macos")]
#[tokio::test(flavor = "multi_thread")]
async fn update_required_kicks_launchd_updater() -> R<()> {
    let e = fake_pes_with("claude-code", |f| {
        f.no_round = true;
        f.min_at = "computer";
    })
    .await?;
    let fu = fake_updater(&e)?;
    let agents = e.home.path().join("Library/LaunchAgents");
    std::fs::create_dir_all(&agents)?;
    std::fs::write(agents.join("kr.seliq.pes-bridge-update.plist"), "<plist/>")?;
    let kicks = e.home.path().join("launchctl-calls.txt");
    let launchctl = e.home.path().join("fake-launchctl");
    std::fs::write(
        &launchctl,
        format!("#!/bin/sh\necho \"$@\" >> '{}'\n", kicks.display()),
    )?;
    exec_bits(&launchctl)?;
    let out = e.home.path().join("bridge-out.log");
    let lc = launchctl.to_string_lossy().into_owned();
    let mut env = fu.env();
    env.push(("PES_LAUNCHCTL", &lc));
    let mut child = spawn_bridge_logged_with(&e, &out, &env)?;
    let kicked = wait_lines(&kicks, 1, 30).await;
    assert_check_now(&fu.root.join("run").join("check-now"))?;
    tokio::time::sleep(Duration::from_secs(2)).await;
    let log = std::fs::read_to_string(&out).unwrap_or_default();
    let _ = child.kill().await;
    let uid = tokio::process::Command::new("id")
        .arg("-u")
        .output()
        .await?;
    let uid = String::from_utf8_lossy(&uid.stdout).trim().to_string();
    assert!(kicked, "launchctl 을 불러요: {log}");
    assert_eq!(
        lines_of(&kicks),
        vec![format!("kickstart gui/{uid}/kr.seliq.pes-bridge-update")]
    );
    assert!(
        lines_of(&fu.calls).is_empty(),
        "서비스가 있으면 실행 파일을 직접 띄우지 않아요"
    );
    Ok(())
}

/// 업데이터가 없으면(ticket-23 설치) 안내만 남기고 아무것도 띄우지 않는다
#[tokio::test(flavor = "multi_thread")]
async fn update_required_without_updater_only_logs() -> R<()> {
    let e = fake_pes_with("claude-code", |f| {
        f.no_round = true;
        f.min_at = "computer";
    })
    .await?;
    let out = e.home.path().join("bridge-out.log");
    let none = e.home.path().join("no-updater");
    let none = none.to_string_lossy().into_owned();
    let mut child = spawn_bridge_logged_with(&e, &out, &[("PES_UPDATE_HOME", &none)])?;
    let logged = wait_for(&e.st, 30, |f| has_log(f, "bridge_update_required")).await;
    let log = std::fs::read_to_string(&out).unwrap_or_default();
    let ev = lock(&e.st)
        .logs
        .iter()
        .find(|l| l.get("action").and_then(Value::as_str) == Some("bridge_update_required"))
        .cloned()
        .unwrap_or(Value::Null);
    let _ = child.kill().await;
    assert!(logged, "PES 작업 로그에 남겨요: {log}");
    assert!(log.contains(MIN_MSG), "{log}");
    assert!(
        log.contains("업데이터(pes-bridge-update)가 없어요"),
        "{log}"
    );
    assert_eq!(ev.pointer("/detail/asked"), Some(&Value::Bool(false)));
    // run 폴더는 제어 창구 기록(control.json, ticket-24)으로 생길 수 있다 — 「지금 확인」 표시만 없어야 한다
    assert!(
        !Path::new(&none).join("run").join("check-now").exists(),
        "업데이터가 없으면 표시 파일도 쓰지 않아요"
    );
    assert_eq!(ev.pointer("/detail/min"), Some(&json!(MIN_VER)));
    Ok(())
}

/// 모델 목록 올리기(U7) — Node 브리지 sendModels 와 같은 꼴: 붙을 때 POST /mcp/models {list, def, ready}, Bearer 키 · JSON.
/// 기대 값은 가짜 AI(tests/fake/fake-ai.mjs)가 내는 목록에서 Node modelCatalog 의 거르기를 손으로 적용한 것이다
#[tokio::test(flavor = "multi_thread")]
async fn models_upload_like_node() -> R<()> {
    let e = fake_pes_with("claude-code", |f| f.no_round = true).await?;
    let h = e.home.path();
    std::fs::create_dir_all(h.join(".claude"))?;
    std::fs::write(
        h.join(".claude/settings.json"),
        r#"{"model":"opus","env":{}}"#,
    )?;
    std::fs::create_dir_all(h.join(".codex"))?;
    std::fs::write(h.join(".codex/config.toml"), "# 시험\nmodel = \"gpt-b\"\n")?;
    std::fs::create_dir_all(h.join(".config/opencode"))?;
    std::fs::write(
        h.join(".config/opencode/opencode.json"),
        r#"{"model":"anthropic/opus"}"#,
    )?;
    let mut child = spawn_bridge(&e, "claude-code", false, false)?;
    let ok = wait_for(&e.st, 60, |f| !f.models.is_empty()).await;
    let _ = child.kill().await;
    assert!(ok, "모델 목록을 올리지 않았어요");
    let f = lock(&e.st);
    let got = f.models.first().ok_or("모델 목록")?;
    assert_eq!(
        got.pointer("/headers/authorization"),
        Some(&json!(format!("Bearer {KEY}")))
    );
    assert_eq!(
        got.pointer("/headers/content-type"),
        Some(&json!("application/json"))
    );
    assert!(
        got.pointer("/headers/user-agent")
            .and_then(Value::as_str)
            .is_some_and(|u| u.starts_with("pes-bridge/")),
        "{got}"
    );
    assert_eq!(
        got.get("body"),
        Some(&json!({
            "list": {
                "claude-code": [{ "id": "opus", "name": "Opus", "note": "가장 깊게", "efforts": ["low", "high"] }],
                "codex": [
                    { "id": "gpt-a", "name": "A", "note": "a 모델", "efforts": [], "effort": "" },
                    { "id": "gpt-b", "name": "B", "note": "b 모델", "efforts": ["low", "high"], "effort": "high" }
                ],
                "opencode": [
                    { "id": "opencode/kimi-k3", "name": "", "note": "" },
                    { "id": "anthropic/opus", "name": "", "note": "" }
                ]
            },
            "def": { "claude-code": "opus", "codex": "gpt-b", "opencode": "anthropic/opus" },
            "ready": { "claude-code": true, "codex": true, "opencode": true }
        }))
    );
    Ok(())
}

/// 모델 목록 올리기가 실패해도(4xx · 5xx) 일을 멈추지 않는다 — 로그에 남기고 채팅에 답한다
async fn models_fail_keeps_working(status: u16) -> R<()> {
    let e = fake_pes_with("claude-code", |f| {
        f.no_round = true;
        f.chat_on = true;
        f.models_status = status;
    })
    .await?;
    let out = e.home.path().join("bridge-out.log");
    let mut child = spawn_bridge_logged(&e, &out)?;
    let ok = wait_for(&e.st, 60, |f| !f.models.is_empty() && !f.answers.is_empty()).await;
    // 로그 줄이 파일에 닿을 틈
    tokio::time::sleep(Duration::from_millis(300)).await;
    let alive = child.try_wait()?.is_none();
    let _ = child.kill().await;
    let log = std::fs::read_to_string(&out).unwrap_or_default();
    assert!(ok, "{status}: 모델 목록 시도 · 채팅 답이 없어요\n{log}");
    assert!(alive, "{status}: 브리지가 멈췄어요\n{log}");
    assert!(
        log.contains(&format!("모델 목록을 올리지 못했어요(HTTP {status})")),
        "{status}: 실패 로그가 없어요\n{log}"
    );
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn models_upload_4xx_only_logs() -> R<()> {
    models_fail_keeps_working(400).await
}

#[tokio::test(flavor = "multi_thread")]
async fn models_upload_5xx_only_logs() -> R<()> {
    models_fail_keeps_working(503).await
}
