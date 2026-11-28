//! 로컬 중계(Relay) — 규약은 저장소의 RELAY.md. Node 브리지 relay.mjs 의 Relay 를 옮겼다.
//! 조사 CLI(kosis · sgis · vworld · korean-law)는 키 대신 자리표시(__PES_KEY_0__ …)를 넣어 127.0.0.1 의 중계로 보내고,
//! 중계가 PES 에 등록된 실제 키로 바꿔 기관 서버(HTTPS)로 보낸다. 응답에 실제 키가 섞이면 자리표시로 바꿔 돌려준다.
//! - Rust 브리지는 조사 CLI 를 브리지가 직접 띄운다(pes_local). 그래서 중계 주소 · 토큰은 AI 가 아니라 CLI 프로세스에만 간다.
//! - 실행(라운드)마다 새 토큰(open → close). 도구마다 정해진 기관 호스트로만 보낸다. 넘김(3xx)은 따라가지 않고 그대로 돌려준다.
//! - 키마다 호출 수를 센다(close 가 돌려준다 → PES 「도구」 창 사용량).
use crate::log::line;
use crate::vault::{Pool, Tools};
use axum::Router;
use axum::body::{Body, Bytes};
use axum::extract::State;
use axum::http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use axum::routing::any;
use futures_util::StreamExt;
use serde_json::{Map, Value, json};
use std::collections::{BTreeSet, HashMap};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

/// 중계 경로의 도구 이름 · 환경 변수 이름 · 안내 이름 · 보낼 수 있는 기관 호스트(그 이름이거나 그 아래 도메인)
const TOOLS: [(&str, &str, &str, &[&str]); 4] = [
    ("kosis", "KOSIS", "KOSIS", &["kosis.kr"]),
    (
        "sgis",
        "SGIS",
        "SGIS",
        &[
            "sgisapi.kostat.go.kr",
            "sgis.kostat.go.kr",
            "sgisapi.mods.go.kr",
            "sgis.mods.go.kr",
        ],
    ),
    ("vworld", "VWORLD", "VWorld", &["vworld.kr"]),
    // nts: 국세법령정보시스템(taxlaw.nts.go.kr) — 키 없이 부르는 곳
    ("law", "LAW", "법령", &["law.go.kr", "nts.go.kr"]),
];
const HOP: [&str; 12] = [
    "connection",
    "keep-alive",
    "proxy-authenticate",
    "proxy-authorization",
    "te",
    "trailer",
    "transfer-encoding",
    "upgrade",
    "host",
    "content-length",
    "accept-encoding",
    "x-pes-relay-token",
];
/// 자리표시를 바꾸려고 통째로 읽는 요청 본문 한도
const MAX_BODY: usize = 8 << 20;
/// 키를 지우려고 통째로 읽는 글 응답 한도(조사 원본 한도 25MB 보다 넉넉히)
const MAX_TEXT: usize = 64 << 20;

/// pes_local 의 조사 도구 이름 → 중계 도구 이름
pub fn relay_tool(cli_tool: &str) -> Option<&'static str> {
    match cli_tool {
        "kosis" => Some("kosis"),
        "sgis" => Some("sgis"),
        "vworld" => Some("vworld"),
        "korean_law" => Some("law"),
        _ => None,
    }
}

/// 보낼 수 있는 기관 호스트인지. 글자는 [a-z0-9.-]+(:숫자)? 만 받는다 — 역슬래시 · @ · % 같은 글자는
/// 주소 해석기가 다른 호스트로 읽을 수 있다(evil.com\.kosis.kr → evil.com)
pub fn host_ok(tool: &str, host: &str) -> bool {
    let h = host.to_ascii_lowercase();
    let (name, port) = h.split_once(':').unwrap_or((h.as_str(), ""));
    let name_ok = !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '.' || c == '-');
    let port_ok = h
        .contains(':')
        .then_some(port)
        .is_none_or(|p| !p.is_empty() && p.len() <= 5 && p.chars().all(|c| c.is_ascii_digit()));
    if !name_ok || !port_ok {
        return false;
    }
    let h = name;
    TOOLS
        .iter()
        .find(|t| t.0 == tool)
        .is_some_and(|t| t.3.iter().any(|d| h == *d || h.ends_with(&format!(".{d}"))))
}

fn texty(ct: &str) -> bool {
    let c = ct.trim().to_ascii_lowercase();
    c.starts_with("text/")
        || [
            "application/json",
            "application/xml",
            "application/javascript",
            "application/x-www-form-urlencoded",
        ]
        .iter()
        .any(|p| c.starts_with(p))
        || c.split(';').next().is_some_and(|m| {
            m.starts_with("application/") && (m.ends_with("+json") || m.ends_with("+xml"))
        })
}

/// 주소에 넣을 때(encodeURIComponent 와 같다)
pub fn enc_uri(v: &str) -> String {
    v.bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&b) {
                char::from(b).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect()
}

fn enc_raw(v: &str) -> String {
    v.to_string()
}

fn enc_json(v: &str) -> String {
    let s = serde_json::to_string(v).unwrap_or_default();
    s.get(1..s.len().saturating_sub(1))
        .unwrap_or_default()
        .to_string()
}

/// 자리표시 → 실제 값. used: 쓴 키 번호, bad: 없는 키 번호를 가리킨 까닭
pub fn fill(
    s: &str,
    pool: &Pool,
    enc: fn(&str) -> String,
    used: &mut BTreeSet<usize>,
    bad: &mut Option<String>,
    tool: &str,
) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find("__PES_") {
        out.push_str(rest.get(..i).unwrap_or_default());
        let tail = rest.get(i..).unwrap_or_default();
        if let Some(r) = tail.strip_prefix("__PES_DOMAIN__") {
            out.push_str(&enc(&pool.extra));
            rest = r;
            continue;
        }
        let parsed = ["KEY", "SECRET"].iter().find_map(|kind| {
            let r = tail
                .strip_prefix("__PES_")?
                .strip_prefix(kind)?
                .strip_prefix('_')?;
            let digits: String = r.chars().take_while(char::is_ascii_digit).collect();
            let after = r.get(digits.len()..)?.strip_prefix("__")?;
            Some((
                *kind,
                digits.parse::<usize>().ok()?,
                after,
                8 + kind.len() + digits.len(),
            ))
        });
        match parsed {
            Some((kind, n, after, _)) => {
                match pool.keys.get(n) {
                    Some(k) => {
                        used.insert(n);
                        let v = if kind == "KEY" {
                            k.key.as_str()
                        } else {
                            k.secret.as_deref().unwrap_or_default()
                        };
                        out.push_str(&enc(v));
                    }
                    None => {
                        *bad = Some(format!(
                            "{tool} 키 {n}번이 없어요(등록된 키 {}개).",
                            pool.keys.len()
                        ));
                        out.push_str(tail.get(..tail.len() - after.len()).unwrap_or_default());
                    }
                }
                rest = after;
            }
            None => {
                out.push_str("__PES_");
                rest = tail.get(6..).unwrap_or_default();
            }
        }
    }
    out.push_str(rest);
    out
}

/// 등록 도메인이 없는 키(서버용 키)면 __PES_DOMAIN__ 뿐인 질의 인자는 뺀다
pub fn drop_domain_args(q: &str) -> String {
    let body = q.strip_prefix('?').unwrap_or(q);
    let kept: Vec<&str> = body
        .split('&')
        .filter(|p| {
            !p.is_empty()
                && !p
                    .split_once('=')
                    .is_some_and(|(_, v)| v == "__PES_DOMAIN__")
        })
        .collect();
    if kept.is_empty() {
        String::new()
    } else {
        format!("?{}", kept.join("&"))
    }
}

/// 응답에서 지울 것 — (실제 값, 자리표시). 그대로 · 주소 꼴
pub fn secrets_of(pool: &Pool) -> Vec<(String, String)> {
    let mut v = Vec::new();
    for (i, k) in pool.keys.iter().enumerate() {
        for (val, ph) in [
            (Some(k.key.as_str()), format!("__PES_KEY_{i}__")),
            (k.secret.as_deref(), format!("__PES_SECRET_{i}__")),
        ] {
            // 흔한 낱말 값(main 등)은 지우지 않는다 — 비밀이 될 수 없고, 지우면 보통 글이 망가진다(재검수 3 · 5)
            if let Some(val) =
                val.filter(|x| x.len() >= crate::cli::MIN_SECRET && !crate::cli::common_word(x))
            {
                // 그대로 · 주소 꼴(대 · 소문자 %xx) · JSON 이스케이프 — 이 컴퓨터 키 지우기(cli::scrub_list)와 같은 꼴
                for f in crate::cli::forms(val) {
                    v.push((f, ph.to_string()));
                }
            }
        }
    }
    v.sort_by_key(|(a, _)| std::cmp::Reverse(a.len()));
    v
}

pub fn scrub_bytes(body: &[u8], secrets: &[(String, String)]) -> Vec<u8> {
    let mut b = body.to_vec();
    for (v, ph) in secrets {
        b = crate::cli::replace_secret(&b, v.as_bytes(), ph.as_bytes());
    }
    b
}

#[derive(Default, Clone, Copy)]
pub struct Count {
    pub calls: u64,
    pub errors: u64,
    pub limited: u64,
}

struct RunPools {
    /// 도구 → (풀 자리: 키 · 비밀 · 도메인 복사본, 키 번호)
    pools: HashMap<&'static str, Pool>,
    usage: Mutex<HashMap<&'static str, Vec<Option<Count>>>>,
}

pub struct Relay {
    pub port: u16,
    runs: Mutex<HashMap<String, Arc<RunPools>>>,
    http: reqwest::Client,
    /// 시험 빌드(디버그)에서만: 기관 대신 보낼 곳(PES_RELAY_TEST_UPSTREAM). 배포 빌드는 늘 기관 HTTPS
    upstream: Option<String>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

fn same(a: &str, b: &str) -> bool {
    a.len() == b.len()
        && a.bytes()
            .zip(b.bytes())
            .fold(0u8, |acc, (x, y)| acc | (x ^ y))
            == 0
}

fn fail(status: StatusCode, error: &str) -> Response {
    let b = json!({ "error": error }).to_string();
    (
        status,
        [
            ("content-type", "application/json; charset=utf-8"),
            ("x-pes-relay-error", "1"),
            ("cache-control", "no-store"),
        ],
        b,
    )
        .into_response()
}

/// 실행 하나를 열었을 때 받는 것 — env 는 조사 CLI 에 준다(키는 없다)
pub struct Opened {
    pub token: String,
    pub env: Vec<(String, String)>,
    /// 중계 도구 이름 → 키 수
    pub counts: HashMap<&'static str, usize>,
    /// 이 실행의 실제 키 → 자리표시(CLI 출력에서도 지운다 — 중계가 지우지 못하는 글 아닌 · 압축 응답이 CLI 를 거쳐 나올 때)
    pub secrets: Vec<(String, String)>,
}

impl Relay {
    pub async fn start() -> anyhow::Result<Arc<Self>> {
        let upstream = if cfg!(debug_assertions) {
            std::env::var("PES_RELAY_TEST_UPSTREAM")
                .ok()
                .filter(|s| !s.is_empty())
        } else {
            None
        };
        Self::start_with(upstream).await
    }

    /// upstream: 기관 대신 보낼 곳(시험만 — 배포 빌드의 start 는 늘 None)
    pub async fn start_with(upstream: Option<String>) -> anyhow::Result<Arc<Self>> {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let port = listener.local_addr()?.port();
        if let Some(u) = &upstream {
            line(&format!(
                "시험 설정: 로컬 중계가 기관 대신 {u} 로 보내요(PES_RELAY_TEST_UPSTREAM, 디버그 빌드만)"
            ));
        }
        let http = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .no_proxy()
            .timeout(Duration::from_secs(600))
            .build()?;
        let relay = Arc::new(Self {
            port,
            runs: Mutex::new(HashMap::new()),
            http,
            upstream,
        });
        // clone: 서버 작업(axum)과 브리지(실행 열기 · 닫기)가 같은 중계를 함께 쓴다
        let app = Router::new()
            .fallback(any(handle))
            .with_state(Arc::clone(&relay));
        tokio::spawn(async move {
            if let Err(e) = axum::serve(listener, app).await {
                line(&format!("로컬 중계가 멈췄어요: {e}"));
            }
        });
        Ok(relay)
    }

    /// 실행 하나를 연다 — tools: 금고가 받은 키
    pub fn open(&self, tools: &Tools) -> Opened {
        let token = base64::Engine::encode(
            &base64::engine::general_purpose::URL_SAFE_NO_PAD,
            rand::random::<[u8; 32]>(),
        );
        let mut pools = HashMap::new();
        let mut counts = HashMap::new();
        let mut env = vec![(
            "PES_RELAY_URL".to_string(),
            format!("http://127.0.0.1:{}", self.port),
        )];
        let mut secrets = Vec::new();
        for (t, e, _, _) in TOOLS {
            let src = tools.get(t);
            let p = Pool {
                keys: src
                    .map(|p| {
                        p.keys
                            .iter()
                            .map(|k| crate::vault::ToolKey {
                                id: k.id.to_owned(),
                                key: k.key.to_string(),
                                secret: k.secret.as_deref().map(str::to_string),
                            })
                            .collect()
                    })
                    .unwrap_or_default(),
                extra: src.map(|p| p.extra.to_string()).unwrap_or_default(),
            };
            env.push((format!("PES_RELAY_{e}_KEYS"), p.keys.len().to_string()));
            secrets.extend(secrets_of(&p));
            counts.insert(t, p.keys.len());
            pools.insert(t, p);
        }
        // clone: 토큰은 표(실행 찾기)와 CLI 환경 변수 두 곳이 쓴다
        env.push(("PES_RELAY_TOKEN".to_string(), token.clone()));
        lock(&self.runs).insert(
            token.clone(),
            Arc::new(RunPools {
                pools,
                usage: Mutex::new(HashMap::new()),
            }),
        );
        secrets.sort_by_key(|(a, _)| std::cmp::Reverse(a.len()));
        Opened {
            token,
            env,
            counts,
            secrets,
        }
    }

    /// 실행을 닫는다 → 그 실행의 키별 호출 수 {도구: [{id, calls, errors, limited}]}(쓴 키만). 그 뒤 토큰은 401
    pub fn close(&self, token: &str) -> Map<String, Value> {
        let mut out = Map::new();
        let Some(run) = lock(&self.runs).remove(token) else {
            return out;
        };
        for (t, list) in lock(&run.usage).iter() {
            let keys = run
                .pools
                .get(t)
                .map(|p| p.keys.as_slice())
                .unwrap_or_default();
            let v: Vec<Value> = list
                .iter()
                .enumerate()
                .filter_map(|(i, c)| {
                    let c = c.as_ref()?;
                    Some(json!({ "id": keys.get(i).map_or(json!(0), |k| k.id.to_owned()), "calls": c.calls, "errors": c.errors, "limited": c.limited }))
                })
                .collect();
            if !v.is_empty() {
                out.insert((*t).to_string(), Value::Array(v));
            }
        }
        out
    }

    fn find(&self, token: &str) -> Option<Arc<RunPools>> {
        // clone: Arc — 표의 잠금을 풀고 요청이 도는 동안 그 실행을 쓴다
        lock(&self.runs)
            .iter()
            .find(|(t, _)| same(t, token))
            .map(|(_, r)| Arc::clone(r))
    }
}

async fn handle(
    State(relay): State<Arc<Relay>>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    body: Body,
) -> Response {
    // 이 컴퓨터의 CLI 만 — 다른 이름으로 들어온 요청(이름 바꿔치기) · 브라우저 사전 요청은 받지 않는다
    let host = headers
        .get("host")
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default();
    if host != format!("127.0.0.1:{}", relay.port)
        || method == Method::OPTIONS
        || headers.contains_key("sec-fetch-site")
    {
        return fail(StatusCode::FORBIDDEN, "이 주소로는 중계하지 않아요.");
    }
    let tok = headers
        .get("x-pes-relay-token")
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default();
    let Some(run) = relay.find(tok) else {
        return fail(
            StatusCode::UNAUTHORIZED,
            "중계 토큰이 맞지 않아요(실행이 끝났을 수 있어요).",
        );
    };
    // /<tool>/<scheme>/<host[:port]>/<path>?<query>
    let raw = uri.path();
    let mut seg = raw.splitn(5, '/').skip(1);
    let (Some(tool), Some(scheme), Some(up_host)) = (seg.next(), seg.next(), seg.next()) else {
        return fail(StatusCode::BAD_REQUEST, "중계 주소가 맞지 않아요.");
    };
    let path = format!("/{}", seg.next().unwrap_or_default());
    let query = uri.query().map(|q| format!("?{q}")).unwrap_or_default();
    if !(scheme == "http" || scheme == "https") || up_host.is_empty() || tool.is_empty() {
        return fail(StatusCode::BAD_REQUEST, "중계 주소가 맞지 않아요.");
    }
    let Some((tname, _, ko, _)) = TOOLS.iter().find(|t| t.0 == tool) else {
        return fail(
            StatusCode::FORBIDDEN,
            &format!("{tool} 중계로는 {up_host} 에 보낼 수 없어요."),
        );
    };
    if !host_ok(tool, up_host) {
        return fail(
            StatusCode::FORBIDDEN,
            &format!("{tool} 중계로는 {up_host} 에 보낼 수 없어요."),
        );
    }
    let Some(pool) = run.pools.get(tname) else {
        return fail(
            StatusCode::CONFLICT,
            &format!("PES 에 {ko} 키가 없어요. PES 「도구」에서 키를 넣으세요."),
        );
    };
    if pool.keys.is_empty() {
        return fail(
            StatusCode::CONFLICT,
            &format!("PES 에 {ko} 키가 없어요. PES 「도구」에서 키를 넣으세요."),
        );
    }
    let mut used = BTreeSet::new();
    let mut bad: Option<String> = None;
    let mut out_headers = reqwest::header::HeaderMap::new();
    for (k, v) in &headers {
        let name = k.as_str();
        if HOP.contains(&name) {
            continue;
        }
        let Ok(vs) = v.to_str() else { continue };
        // Referer 에 키 자리표시가 있으면 보내지 않는다(키가 머리글로 나가지 않게)
        if name == "referer" && (vs.contains("__PES_KEY_") || vs.contains("__PES_SECRET_")) {
            continue;
        }
        if pool.extra.is_empty() && vs.contains("__PES_DOMAIN__") {
            continue;
        }
        let filled = fill(vs, pool, enc_raw, &mut used, &mut bad, tool);
        if let (Ok(n), Ok(val)) = (
            HeaderName::from_bytes(name.as_bytes()),
            HeaderValue::from_str(&filled),
        ) {
            out_headers.append(n, val);
        }
    }
    out_headers.insert("accept-encoding", HeaderValue::from_static("identity"));
    let q = if pool.extra.is_empty() {
        drop_domain_args(&query)
    } else {
        query
    };
    let target = format!(
        "{}{}",
        fill(&path, pool, enc_uri, &mut used, &mut bad, tool),
        fill(&q, pool, enc_uri, &mut used, &mut bad, tool)
    );
    let ctype = headers
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
        .to_string();
    let bytes: Bytes =
        match axum::body::to_bytes(body, if texty(&ctype) { MAX_BODY } else { 32 << 20 }).await {
            Ok(b) => b,
            Err(_) => return fail(StatusCode::PAYLOAD_TOO_LARGE, "요청 본문이 너무 커요."),
        };
    let send_body: Vec<u8> = if method != Method::GET && method != Method::HEAD && texty(&ctype) {
        let c = ctype.to_ascii_lowercase();
        let enc: fn(&str) -> String = if c.contains("x-www-form-urlencoded") {
            enc_uri
        } else if c.contains("json") {
            enc_json
        } else {
            enc_raw
        };
        fill(
            &String::from_utf8_lossy(&bytes),
            pool,
            enc,
            &mut used,
            &mut bad,
            tool,
        )
        .into_bytes()
    } else {
        bytes.to_vec()
    };
    if let Some(b) = bad {
        return fail(StatusCode::CONFLICT, &b);
    }
    // 원래 주소가 http 여도 HTTPS 로 보낸다
    let url = match &relay.upstream {
        Some(u) => format!("{u}{target}"),
        None => format!("https://{up_host}{target}"),
    };
    let rmethod =
        reqwest::Method::from_bytes(method.as_str().as_bytes()).unwrap_or(reqwest::Method::GET);
    let url = match reqwest::Url::parse(&url) {
        Ok(u) => u,
        Err(_) => return fail(StatusCode::BAD_REQUEST, "중계 주소가 맞지 않아요."),
    };
    // 해석한 뒤에도 같은 기관 호스트인지 다시 본다(사용자 정보 · 다른 호스트로 읽히는 주소는 보내지 않는다)
    if relay.upstream.is_none()
        && (!url.host_str().is_some_and(|h| host_ok(tool, h))
            || !url.username().is_empty()
            || url.password().is_some())
    {
        return fail(
            StatusCode::FORBIDDEN,
            &format!("{tool} 중계로는 {up_host} 에 보낼 수 없어요."),
        );
    }
    let mut req = relay.http.request(rmethod, url).headers(out_headers);
    if !send_body.is_empty() {
        req = req.body(send_body);
    }
    let secrets = secrets_of(pool);
    // 키 자리표시를 쓴 요청만 그 키의 사용량에 센다(키 없이 부르는 곳 — 법령 nts 등 — 은 세지 않는다)
    let count = |status: u16| {
        if used.is_empty() {
            return;
        }
        let mut u = lock(&run.usage);
        let list = u.entry(tname).or_default();
        for i in used.iter().copied() {
            if list.len() <= i {
                list.resize(i + 1, None);
            }
            if let Some(slot) = list.get_mut(i) {
                let c = slot.get_or_insert_with(Count::default);
                c.calls += 1;
                if status >= 400 {
                    c.errors += 1;
                }
                if status == 429 {
                    c.limited += 1;
                }
            }
        }
    };
    let resp = match req.send().await {
        Ok(r) => r,
        Err(e) => {
            count(502);
            // 오류 글에는 키를 채운 주소가 실린다 — 주소를 빼고, 남은 글에서도 키를 지운다
            let why = crate::local::error_chain(&e.without_url());
            let why = String::from_utf8_lossy(&scrub_bytes(why.as_bytes(), &secrets)).into_owned();
            return fail(
                StatusCode::BAD_GATEWAY,
                &format!(
                    "기관 서버에 닿지 않아요: {}",
                    why.chars().take(120).collect::<String>()
                ),
            );
        }
    };
    let status = resp.status().as_u16();
    count(status);
    let rct = resp
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
        .to_string();
    let text = texty(&rct) && !resp.headers().contains_key("content-encoding");
    let mut builder =
        Response::builder().status(StatusCode::from_u16(status).unwrap_or(StatusCode::BAD_GATEWAY));
    for (k, v) in resp.headers() {
        let n = k.as_str();
        if HOP.contains(&n) {
            continue;
        }
        let vb = scrub_bytes(v.as_bytes(), &secrets);
        if let Ok(val) = HeaderValue::from_bytes(&vb) {
            builder = builder.header(n, val);
        }
    }
    if !text || secrets.is_empty() {
        if let Some(len) = resp.headers().get("content-length").filter(|_| !text) {
            builder = builder.header("content-length", len);
        }
        let stream = resp
            .bytes_stream()
            .map(|r| r.map_err(std::io::Error::other));
        return builder
            .body(Body::from_stream(stream))
            .unwrap_or_else(|_| fail(StatusCode::BAD_GATEWAY, "응답을 만들지 못했어요."));
    }
    // 글 응답: 통째로 받아 키를 자리표시로 바꾼다(바이트 그대로 — 키는 ASCII)
    let mut buf: Vec<u8> = Vec::new();
    let mut stream = resp.bytes_stream();
    while let Some(c) = stream.next().await {
        match c {
            Ok(b) => {
                if buf.len() + b.len() > MAX_TEXT {
                    return fail(StatusCode::BAD_GATEWAY, "기관 응답이 너무 커요.");
                }
                buf.extend_from_slice(&b);
            }
            Err(_) => return fail(StatusCode::BAD_GATEWAY, "기관 응답이 끊겼어요."),
        }
    }
    let out = scrub_bytes(&buf, &secrets);
    builder
        .body(Body::from(out))
        .unwrap_or_else(|_| fail(StatusCode::BAD_GATEWAY, "응답을 만들지 못했어요."))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vault::ToolKey;

    fn pool(domain: &str) -> Pool {
        Pool {
            keys: vec![
                ToolKey {
                    id: json!(11),
                    key: "KEY+zero/123".to_string(),
                    secret: Some("SEC0secret".to_string()),
                },
                ToolKey {
                    id: json!(12),
                    key: "KEYone4567".to_string(),
                    secret: None,
                },
            ],
            extra: domain.to_string(),
        }
    }

    #[test]
    fn hosts_are_limited_per_tool() {
        assert!(host_ok("kosis", "kosis.kr") && host_ok("kosis", "www.KOSIS.kr:443"));
        assert!(!host_ok("kosis", "evil-kosis.kr") && !host_ok("kosis", "kosis.kr.evil.com"));
        assert!(host_ok("law", "taxlaw.nts.go.kr") && !host_ok("vworld", "law.go.kr"));
        assert!(!host_ok("nope", "kosis.kr"));
    }

    #[test]
    fn placeholders_filled_and_counted() {
        let p = pool("");
        let (mut used, mut bad) = (BTreeSet::new(), None);
        let s = fill(
            "/x?a=__PES_KEY_0__&b=__PES_SECRET_0__&c=__PES_KEY_1__&__PES_other",
            &p,
            enc_uri,
            &mut used,
            &mut bad,
            "kosis",
        );
        assert_eq!(
            s,
            "/x?a=KEY%2Bzero%2F123&b=SEC0secret&c=KEYone4567&__PES_other"
        );
        assert_eq!(used.into_iter().collect::<Vec<_>>(), vec![0, 1]);
        assert!(bad.is_none());
        let (mut used, mut bad) = (BTreeSet::new(), None);
        let s = fill("k=__PES_KEY_5__", &p, enc_raw, &mut used, &mut bad, "kosis");
        assert_eq!(s, "k=__PES_KEY_5__");
        assert!(bad.is_some_and(|b| b.contains("5번")));
        assert_eq!(enc_json("a\"b"), "a\\\"b");
    }

    #[test]
    fn domain_args_dropped_without_domain() {
        assert_eq!(
            drop_domain_args("?key=1&domain=__PES_DOMAIN__&x=2"),
            "?key=1&x=2"
        );
        assert_eq!(drop_domain_args("?domain=__PES_DOMAIN__"), "");
        let p = pool("pes.example");
        let (mut used, mut bad) = (BTreeSet::new(), None);
        assert_eq!(
            fill(
                "d=__PES_DOMAIN__",
                &p,
                enc_uri,
                &mut used,
                &mut bad,
                "vworld"
            ),
            "d=pes.example"
        );
    }

    #[test]
    fn real_keys_scrubbed_from_responses() {
        let s = secrets_of(&pool(""));
        let out = scrub_bytes(
            b"{\"k\":\"KEY+zero/123\",\"u\":\"KEY%2Bzero%2F123\",\"s\":\"SEC0secret\"}",
            &s,
        );
        let t = String::from_utf8_lossy(&out);
        assert!(
            !t.contains("KEY+zero") && !t.contains("SEC0secret") && !t.contains("KEY%2Bzero"),
            "{t}"
        );
        assert!(t.contains("__PES_KEY_0__") && t.contains("__PES_SECRET_0__"));
        // 소문자 주소 꼴 · JSON 의 \/ 이스케이프도(FIX-t23-t24-2 ticket-23 4)
        let out = scrub_bytes(b"a=KEY%2bzero%2f123 b=KEY+zero\\/123", &s);
        let t = String::from_utf8_lossy(&out);
        assert_eq!(t, "a=__PES_KEY_0__ b=__PES_KEY_0__");
    }

    /// (브리지 재검수 3 · 5) PES 키 값이 흔한 낱말이면 지우지 않고, 짧은 값은 낱말 전체로만 지운다
    #[test]
    fn common_and_short_pes_keys() {
        let p = Pool {
            keys: vec![ToolKey {
                id: json!(1),
                key: "main".to_string(),
                secret: Some("Ab12".to_string()),
            }],
            extra: String::new(),
        };
        let s = secrets_of(&p);
        let out = scrub_bytes(b"branch main, s=Ab12 xAb12y", &s);
        assert_eq!(
            String::from_utf8_lossy(&out),
            "branch main, s=__PES_SECRET_0__ xAb12y"
        );
    }

    #[test]
    fn texty_types() {
        assert!(
            texty("application/json; charset=utf-8")
                && texty("text/xml")
                && texty("application/vnd.x+json")
        );
        assert!(!texty("image/png") && !texty("application/octet-stream"));
    }

    #[tokio::test]
    async fn run_tokens_and_usage() -> anyhow::Result<()> {
        let r = Relay::start().await?;
        let mut tools = Tools::new();
        tools.insert("kosis".to_string(), pool(""));
        let o = r.open(&tools);
        assert!(
            o.env
                .iter()
                .any(|(k, v)| k == "PES_RELAY_KOSIS_KEYS" && v == "2")
        );
        assert!(
            o.env
                .iter()
                .any(|(k, v)| k == "PES_RELAY_SGIS_KEYS" && v == "0")
        );
        assert!(
            !o.env.iter().any(|(_, v)| v.contains("KEY+zero")),
            "키는 환경 변수로 가지 않는다"
        );
        let http = reqwest::Client::new();
        let base = format!("http://127.0.0.1:{}", r.port);
        let st = |u: &str, t: &str| {
            let req = http
                .get(format!("{base}{u}"))
                .header("x-pes-relay-token", t.to_string());
            async move {
                req.send().await.map(|x| {
                    (
                        x.status().as_u16(),
                        x.headers().contains_key("x-pes-relay-error"),
                    )
                })
            }
        };
        assert_eq!(st("/kosis/https/kosis.kr/x", "wrong").await?, (401, true));
        assert_eq!(st("/kosis/https/evil.com/x", &o.token).await?, (403, true));
        assert_eq!(
            st("/sgis/https/sgis.mods.go.kr/x", &o.token).await?,
            (409, true),
            "키가 없는 도구"
        );
        assert!(
            r.close(&o.token).is_empty(),
            "기관에 보낸 요청이 없으면 사용량도 없다"
        );
        assert_eq!(
            st("/kosis/https/kosis.kr/x", &o.token).await?,
            (401, true),
            "닫은 실행의 토큰은 죽는다"
        );
        Ok(())
    }

    /// 시험용 기관 서버 — 늘 200 「ok」
    async fn agency_ok() -> anyhow::Result<String> {
        let app = Router::new().fallback(any(|| async { "ok" }));
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let base = format!("http://{}", l.local_addr()?);
        tokio::spawn(async move {
            let _ = axum::serve(l, app).await;
        });
        Ok(base)
    }

    /// 중계에 날 요청 한 줄(주소를 고치지 않고 그대로) → 응답 전체 글.
    /// 응답 끝(content-length · chunked 끝 줄)까지만 읽고 이쪽이 먼저 닫는다 — 「Connection: close」로 서버가 먼저 닫게 하면
    /// Windows 에서 가끔(수백 번에 한 번) 서버 쪽 닫기가 RST(os error 10054)로 와 읽던 답을 잃는다(win-d-0001 진단, 중계 아닌 axum 서버도 같음)
    async fn raw_get(port: u16, token: &str, target: &str) -> anyhow::Result<String> {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let mut s = tokio::net::TcpStream::connect(("127.0.0.1", port)).await?;
        let req = format!(
            "GET {target} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nX-PES-Relay-Token: {token}\r\n\r\n"
        );
        s.write_all(req.as_bytes()).await?;
        let mut buf = Vec::new();
        let mut chunk = [0u8; 8192];
        loop {
            if response_done(&buf) {
                break;
            }
            let n = s.read(&mut chunk).await?;
            if n == 0 {
                break;
            }
            buf.extend_from_slice(chunk.get(..n).unwrap_or_default());
        }
        Ok(String::from_utf8_lossy(&buf).into_owned())
    }

    /// 받은 바이트가 HTTP 응답 하나를 다 담았는지(머리글 + content-length 만큼, 또는 chunked 의 끝 줄)
    fn response_done(buf: &[u8]) -> bool {
        let Some(end) = buf.windows(4).position(|w| w == b"\r\n\r\n") else {
            return false;
        };
        let head = String::from_utf8_lossy(buf.get(..end).unwrap_or_default()).to_ascii_lowercase();
        let body = buf.get(end + 4..).unwrap_or_default();
        if head.contains("transfer-encoding: chunked") {
            return body.ends_with(b"0\r\n\r\n");
        }
        let len = head
            .lines()
            .find_map(|l| l.strip_prefix("content-length:"))
            .and_then(|v| v.trim().parse::<usize>().ok())
            .unwrap_or(0);
        body.len() >= len
    }

    #[tokio::test]
    async fn unreachable_agency_error_has_no_key() -> anyhow::Result<()> {
        // 닿지 않는 기관(포트 1) — 오류 글에 키를 채운 주소가 실리면 안 된다
        let r = Relay::start_with(Some("http://127.0.0.1:1".to_string())).await?;
        let mut tools = Tools::new();
        tools.insert("kosis".to_string(), pool(""));
        let o = r.open(&tools);
        let ans = raw_get(
            r.port,
            &o.token,
            "/kosis/https/kosis.kr/x?k=__PES_KEY_0__&s=__PES_SECRET_0__&t=__PES_KEY_1__",
        )
        .await?;
        assert!(ans.starts_with("HTTP/1.1 502"), "{ans}");
        assert!(ans.contains("기관 서버에 닿지 않아요"), "{ans}");
        for k in ["KEY+zero", "KEY%2Bzero", "SEC0secret", "KEYone4567"] {
            assert!(!ans.contains(k), "응답에 키({k})가 없어야 해요: {ans}");
        }
        Ok(())
    }

    #[test]
    fn odd_hosts_are_refused() {
        // 역슬래시 · 사용자 정보 · 퍼센트 꼴 · 빈 칸 — 주소 해석기가 다른 호스트로 읽을 수 있는 글자는 받지 않는다
        for h in [
            "127.0.0.1:1\\.kosis.kr",
            "evil.example\\.kosis.kr",
            "evil.com@kosis.kr",
            "evil.com%5c.kosis.kr",
            "evil.com%2f.kosis.kr",
            "evil.com/.kosis.kr",
            "evil.com?.kosis.kr",
            "evil.com#.kosis.kr",
            "kosis.kr:443:1",
            "kosis.kr:",
            " kosis.kr",
        ] {
            assert!(!host_ok("kosis", h), "{h}");
        }
        assert!(host_ok("kosis", "kosis.kr:8443") && host_ok("sgis", "sgisapi.kostat.go.kr"));
    }

    #[tokio::test]
    async fn backslash_host_is_not_relayed() -> anyhow::Result<()> {
        // 리뷰가 재현한 우회(evil\.kosis.kr → 주소 해석기는 evil 로 보낸다) — 403 이어야 하고 키가 실리지 않는다
        let r = Relay::start().await?;
        let mut tools = Tools::new();
        tools.insert("kosis".to_string(), pool(""));
        let o = r.open(&tools);
        let ans = raw_get(
            r.port,
            &o.token,
            "/kosis/https/127.0.0.1:1\\.kosis.kr/x?k=__PES_KEY_0__",
        )
        .await?;
        assert!(ans.starts_with("HTTP/1.1 403"), "{ans}");
        assert!(
            !ans.contains("KEY%2Bzero") && !ans.contains("KEY+zero"),
            "{ans}"
        );
        assert!(
            r.close(&o.token).is_empty(),
            "보내지 않은 요청은 세지 않아요"
        );
        Ok(())
    }

    #[tokio::test]
    async fn requests_without_placeholder_are_not_counted() -> anyhow::Result<()> {
        let up = agency_ok().await?;
        let r = Relay::start_with(Some(up)).await?;
        let mut tools = Tools::new();
        tools.insert("kosis".to_string(), pool(""));
        let o = r.open(&tools);
        let ans = raw_get(r.port, &o.token, "/kosis/https/kosis.kr/x?a=1").await?;
        assert!(ans.starts_with("HTTP/1.1 200"), "{ans}");
        assert!(
            r.close(&o.token).is_empty(),
            "키 자리표시가 없는 요청은 키 사용량에 세지 않아요"
        );
        let o = r.open(&tools);
        let ans = raw_get(r.port, &o.token, "/kosis/https/kosis.kr/x?k=__PES_KEY_1__").await?;
        assert!(ans.starts_with("HTTP/1.1 200"), "{ans}");
        let u = r.close(&o.token);
        assert_eq!(
            u.get("kosis"),
            Some(&json!([{ "id": 12, "calls": 1, "errors": 0, "limited": 0 }])),
            "쓴 키만 센다"
        );
        Ok(())
    }
}
