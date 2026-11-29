//! 이 컴퓨터에서 쓸 수 있는 모델 목록 · 붙어 있는 AI 를 PES 에 올린다(POST /mcp/models) — Node 브리지(worker.mjs
//! modelCatalog · sendModels)를 옮겼다. PES 「외부 AI」 창의 「단계별 모델」이 이 목록에서 고른다(pes-web src/mcp.ts mcpModels).
//! - 언제: 알림에 붙을 때마다, 그리고 한 시간마다(조용히 — 실패만 로그). 목록은 50분 동안 다시 읽지 않는다(컴퓨터에 하나, 계정들이 함께 쓴다).
//! - 무엇을: {list: {AI: [{id, name, note, efforts, effort?}]}, def: {AI: 이 컴퓨터의 기본 모델}, ready: {AI: 설치 + 로그인}}.
//!   Claude Code: 시작 응답(control initialize)의 models(물음은 보내지 않는다 — 모델을 부르지 않는다) · Codex: codex debug models ·
//!   OpenCode: opencode models. 읽은 모델이 하나도 없으면 올리지 않는다.
//! - 실패(닿지 않음 · 4xx · 5xx · 끊김)는 로그만 남기고 일은 그대로 한다 — 화면의 고르기 목록일 뿐, 라운드는 이 목록 없이도 돈다.
use crate::engine::Engine;
use crate::log::line;
use crate::pes::Pes;
use anyhow::{Context, Result};
use serde_json::{Map, Value, json};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

/// 한 번 읽은 목록을 다시 쓰는 시간(Node 와 같이 50분 — 한 시간마다 올릴 때는 새로 읽는다)
const FRESH: Duration = Duration::from_secs(50 * 60);
/// 한 시간마다 올린다(Node modelTick)
pub const EVERY: Duration = Duration::from_secs(3600);
/// 서버가 AI 마다 받는 줄 수(pes-web src/extpolicy.ts cleanCatalog slice(0, 300)) — 더 보내지 않는다
const MAX_ROWS: usize = 300;

/// 모델 이름 꼴(pes-web src/extpolicy.ts MODEL_ID: /^[A-Za-z0-9][\w.:/@[\]-]{0,79}$/) — 명령 인자로 넘기는 값이라 이 글자만
pub fn ok_model(v: &str) -> bool {
    let mut cs = v.chars();
    cs.next().is_some_and(|c| c.is_ascii_alphanumeric())
        && v.len() <= 80
        && cs.all(|c| c.is_ascii_alphanumeric() || "_.:/@[]-".contains(c))
}

/// 생각 깊이(effort) 꼴(EFFORT: /^[a-z]{2,12}$/) — low · medium · high …
pub fn ok_effort(v: &str) -> bool {
    (2..=12).contains(&v.len()) && v.chars().all(|c| c.is_ascii_lowercase())
}

fn text(v: Option<&Value>) -> String {
    v.and_then(Value::as_str).unwrap_or_default().to_string()
}

/// JS 의 참 같은 값(!!x) — Claude Code 시작 응답의 account 가 있는지
fn truthy(v: Option<&Value>) -> bool {
    match v {
        None | Some(Value::Null) | Some(Value::Bool(false)) => false,
        Some(Value::String(s)) => !s.is_empty(),
        Some(Value::Number(n)) => n.as_f64().is_some_and(|x| x != 0.0),
        Some(_) => true,
    }
}

fn efforts(v: Option<&Value>) -> Vec<Value> {
    v.and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|x| {
                    x.as_str()
                        .or_else(|| x.get("effort").and_then(Value::as_str))
                })
                .filter(|x| ok_effort(x))
                .map(|x| json!(x))
                .collect()
        })
        .unwrap_or_default()
}

/// Claude Code 시작 응답 한 줄 → (모델들, 로그인됨). control_response 가 아니면 None.
/// default(Claude Code 가 고르는 기본)는 뺀다 — PES 에서 비워 두면 이 컴퓨터의 기본 모델로 돈다
pub fn claude_init(l: &str) -> Option<(Vec<Value>, bool)> {
    if !l.contains("control_response") {
        return None;
    }
    let v: Value = serde_json::from_str(l).ok()?;
    let r = v.pointer("/response/response")?;
    let ms = r.get("models")?.as_array()?;
    let list = ms
        .iter()
        .filter_map(|m| {
            let id = m.get("value").and_then(Value::as_str)?;
            (ok_model(id) && id != "default").then(|| {
                json!({ "id": id, "name": text(m.get("displayName")), "note": text(m.get("description")),
                    "efforts": efforts(m.get("supportedEffortLevels")) })
            })
        })
        .collect();
    Some((list, truthy(r.get("account"))))
}

/// codex debug models 의 JSON(배열 또는 {models}) → 목록에 보이는 것(visibility list)만, priority 차례
pub fn codex_list(out: &str) -> Vec<Value> {
    let Ok(j) = serde_json::from_str::<Value>(out) else {
        return Vec::new();
    };
    let arr = j
        .as_array()
        .or_else(|| j.get("models").and_then(Value::as_array));
    let mut ms: Vec<&Value> = arr
        .map(|a| {
            a.iter()
                .filter(|m| {
                    m.get("visibility").and_then(Value::as_str) == Some("list")
                        && m.get("slug").and_then(Value::as_str).is_some_and(ok_model)
                })
                .collect()
        })
        .unwrap_or_default();
    let pri = |m: &Value| m.get("priority").and_then(Value::as_f64).unwrap_or(99.0);
    ms.sort_by(|a, b| pri(a).total_cmp(&pri(b)));
    ms.into_iter()
        .map(|m| {
            let effort = m
                .get("default_reasoning_level")
                .and_then(Value::as_str)
                .filter(|x| ok_effort(x))
                .unwrap_or_default();
            json!({ "id": text(m.get("slug")), "name": text(m.get("display_name")), "note": text(m.get("description")),
                "efforts": efforts(m.get("supported_reasoning_levels")), "effort": effort })
        })
        .collect()
}

/// codex login status 의 글 → 로그인됨. Node 는 /logged in/i 만 봐 「Not logged in」도 로그인으로 셌다 — 그것은 뺀다
pub fn codex_ready(t: &str) -> bool {
    let t = t.to_lowercase();
    t.contains("logged in") && !t.contains("not logged in")
}

/// ~/.codex/config.toml 의 맨 앞 model = "…"(브리지는 Codex 를 --ignore-user-config 로 띄워 이 값을 읽지 않으니 기본으로 알린다)
pub fn codex_default(toml: &str) -> String {
    toml.lines()
        .find_map(|l| {
            let r = l.strip_prefix("model")?.trim_start().strip_prefix('=')?;
            let r = r.trim_start().strip_prefix('"')?;
            let (v, _) = r.split_once('"')?;
            (!v.is_empty()).then(|| v.to_string())
        })
        .filter(|v| ok_model(v))
        .unwrap_or_default()
}

/// opencode models — 한 줄에 하나
pub fn opencode_list(out: &str) -> Vec<Value> {
    out.lines()
        .map(str::trim)
        .filter(|x| ok_model(x))
        .map(|id| json!({ "id": id, "name": "", "note": "" }))
        .collect()
}

/// opencode auth list 의 글 → 로그인 정보가 있다(/stored|oauth|api/i)
pub fn opencode_ready(t: &str) -> bool {
    let t = t.to_lowercase();
    ["stored", "oauth", "api"].iter().any(|w| t.contains(w))
}

/// JSON 설정 파일의 model 칸(꼴에 맞을 때만)
fn json_model(p: &Path) -> String {
    std::fs::read_to_string(p)
        .ok()
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .and_then(|v| v.get("model").and_then(Value::as_str).map(str::to_string))
        .filter(|m| ok_model(m))
        .unwrap_or_default()
}

/// 명령 하나의 출력(표준 출력, 표준 오류). 띄우지 못하거나 시간이 지나면 빈 글 — 끝나지 않은 프로세스는 끈다(kill_on_drop)
async fn out_of(bin: &Path, args: &[&str], secs: u64) -> (String, String) {
    let fut = tokio::process::Command::new(bin)
        .args(args)
        .env("PATH", crate::paths::child_path())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .output();
    match tokio::time::timeout(Duration::from_secs(secs), fut).await {
        Ok(Ok(o)) => (
            String::from_utf8_lossy(&o.stdout).into_owned(),
            String::from_utf8_lossy(&o.stderr).into_owned(),
        ),
        _ => (String::new(), String::new()),
    }
}

/// Claude Code 를 띄워 시작 응답만 받고 끈다(40초까지). 물음은 보내지 않는다
async fn claude_models(bin: &Path, cwd: &Path) -> (Vec<Value>, bool) {
    let mut cmd = tokio::process::Command::new(bin);
    cmd.args([
        "-p",
        "--setting-sources",
        "",
        "--output-format",
        "stream-json",
        "--input-format",
        "stream-json",
        "--verbose",
    ])
    .current_dir(cwd)
    .env("PATH", crate::paths::child_path())
    .stdin(Stdio::piped())
    .stdout(Stdio::piped())
    .stderr(Stdio::null())
    .kill_on_drop(true);
    let Ok(mut child) = cmd.spawn() else {
        return (Vec::new(), false);
    };
    let mut stdin = child.stdin.take();
    let ask = json!({ "type": "control_request", "request_id": "models", "request": { "subtype": "initialize" } });
    if let Some(w) = stdin.as_mut() {
        let _ = w.write_all(format!("{ask}\n").as_bytes()).await;
        let _ = w.flush().await;
    }
    let read = async {
        let out = child.stdout.take()?;
        let mut lines = BufReader::new(out).lines();
        while let Ok(Some(l)) = lines.next_line().await {
            if let Some(got) = claude_init(&l) {
                return Some(got);
            }
        }
        None
    };
    let got = tokio::time::timeout(Duration::from_secs(40), read)
        .await
        .ok()
        .flatten();
    drop(stdin);
    let _ = child.start_kill();
    let _ = child.wait().await;
    got.unwrap_or_default()
}

/// 이 컴퓨터의 목록을 새로 읽는다 — 세 AI 를 함께. home: 사용자 홈(설정 파일), cwd: Claude Code 를 띄울 곳
pub async fn read(home: &Path, cwd: &Path) -> Value {
    let claude = async {
        let bin = Engine::Claude.bin()?;
        let (ms, login) = claude_models(&bin, cwd).await;
        let ready = !ms.is_empty() && login;
        Some((
            ms,
            ready,
            json_model(&home.join(".claude").join("settings.json")),
        ))
    };
    let codex = async {
        let bin = Engine::Codex.bin()?;
        let ((out, _), (lo, le)) = tokio::join!(
            out_of(&bin, &["debug", "models"], 40),
            out_of(&bin, &["login", "status"], 30)
        );
        let toml =
            std::fs::read_to_string(home.join(".codex").join("config.toml")).unwrap_or_default();
        Some((
            codex_list(&out),
            codex_ready(&format!("{lo}{le}")),
            codex_default(&toml),
        ))
    };
    let opencode = async {
        let bin = Engine::OpenCode.bin()?;
        let ((out, _), (ao, ae)) = tokio::join!(
            out_of(&bin, &["models"], 40),
            out_of(&bin, &["auth", "list"], 30)
        );
        let xdg = std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| home.join(".config"));
        Some((
            opencode_list(&out),
            opencode_ready(&format!("{ao}{ae}")),
            json_model(&xdg.join("opencode").join("opencode.json")),
        ))
    };
    let (c, x, o) = tokio::join!(claude, codex, opencode);
    let (mut list, mut def, mut ready) = (Map::new(), Map::new(), Map::new());
    for (e, got) in [
        (Engine::Claude, c),
        (Engine::Codex, x),
        (Engine::OpenCode, o),
    ] {
        let mut ok = false;
        if let Some((mut ms, r, d)) = got {
            ms.truncate(MAX_ROWS);
            if !ms.is_empty() {
                list.insert(e.id().to_string(), Value::Array(ms));
            }
            if !d.is_empty() {
                def.insert(e.id().to_string(), Value::String(d));
            }
            ok = r;
        }
        ready.insert(e.id().to_string(), Value::Bool(ok));
    }
    json!({ "list": list, "def": def, "ready": ready })
}

/// 읽은 목록(컴퓨터에 하나 — 계정들이 함께 쓴다). 모델이 하나라도 있을 때만 50분 둔다.
/// 잠금(tokio Mutex)을 읽는 동안 쥔다 — 계정 여럿이 동시에 처음 붙어도 AI 를 한 번만 띄우고, 뒤 계정은 그 결과를 받는다(FIX-bridge-rel-low 6)
#[derive(Default)]
pub struct Cache(tokio::sync::Mutex<Option<(Instant, Value)>>);

impl Cache {
    pub async fn get(&self, home: &Path, cwd: &Path) -> Value {
        self.get_with(|| read(home, cwd)).await
    }
    /// 읽는 법을 받아(시험은 가짜 읽기) 목록을 준다
    async fn get_with<F, Fut>(&self, read: F) -> Value
    where
        F: FnOnce() -> Fut,
        Fut: std::future::Future<Output = Value>,
    {
        let mut g = self.0.lock().await;
        if let Some((at, v)) = g.as_ref()
            && at.elapsed() < FRESH
        {
            // clone: 목록 — 잠금을 놓은 뒤 계정마다 올린다
            return v.clone();
        }
        // 모델이 없으면(AI 없음 · 읽기 실패) 두지 않는다 — 다음 부탁이 다시 읽는다(Node 와 같다)
        let v = read().await;
        if has_models(&v) {
            // clone: 목록 — 다음 계정 · 다음 붙음이 다시 쓸 몫
            *g = Some((Instant::now(), v.clone()));
        }
        v
    }
}

fn has_models(c: &Value) -> bool {
    c.get("list")
        .and_then(Value::as_object)
        .is_some_and(|m| !m.is_empty())
}

/// 올린 뒤 로그에 쓸 말 — 「Claude Code 1개 · Codex 2개 · 붙은 AI: Claude Code」
pub fn summary(c: &Value) -> String {
    let all = [Engine::Claude, Engine::Codex, Engine::OpenCode];
    let n: Vec<String> = all
        .iter()
        .filter_map(|e| {
            let k = c.pointer(&format!("/list/{}", e.id()))?.as_array()?.len();
            Some(format!("{} {k}개", e.ko()))
        })
        .collect();
    let on: Vec<&str> = all
        .iter()
        .filter(|e| {
            c.pointer(&format!("/ready/{}", e.id()))
                .and_then(Value::as_bool)
                == Some(true)
        })
        .map(|e| e.ko())
        .collect();
    format!(
        "{} · 붙은 AI: {}",
        n.join(" · "),
        if on.is_empty() {
            "없음".to_string()
        } else {
            on.join(" · ")
        }
    )
}

/// POST /mcp/models — HTTP 상태를 돌려준다. 닿지 않거나 답 전에 끊기면 오류
pub async fn post(http: &reqwest::Client, base: &str, key: &str, body: &Value) -> Result<u16> {
    let r = http
        .post(format!("{base}/mcp/models"))
        .bearer_auth(key)
        .json(body)
        .timeout(Duration::from_secs(60))
        .send()
        .await
        .context("PES 에 닿지 않아요(/mcp/models)")?;
    Ok(r.status().as_u16())
}

/// 올린 결과를 로그 한 줄로(조용히면 실패만). 돌려주는 값: 올렸는지
pub fn report(account: &str, r: &Result<u16>, c: &Value, quiet: bool) -> bool {
    match r {
        Ok(s) if (200..300).contains(s) => {
            if !quiet {
                line(&format!(
                    "[{account}] 모델 목록을 올렸어요 — {}",
                    summary(c)
                ));
            }
            true
        }
        Ok(s) => {
            line(&format!(
                "[{account}] 모델 목록을 올리지 못했어요(HTTP {s}) — 일은 그대로 해요"
            ));
            false
        }
        Err(e) => {
            line(&format!(
                "[{account}] 모델 목록을 올리지 못했어요 — {e:#} (일은 그대로 해요)"
            ));
            false
        }
    }
}

/// 이 계정으로 한 번 올린다. 실패해도 오류를 돌려주지 않는다(로그만)
pub async fn upload(pes: &Pes, cache: &Cache, home: &Path, cwd: &Path, quiet: bool) {
    let c = cache.get(home, cwd).await;
    if !has_models(&c) {
        if !quiet {
            line(&format!(
                "[{}] 이 컴퓨터에서 모델 목록을 읽지 못해 올리지 않아요",
                pes.account.id
            ));
        }
        return;
    }
    let r = match pes.key().await {
        Ok(key) => post(pes.http(), &pes.base, &key, &c).await,
        Err(e) => Err(e),
    };
    report(&pes.account.id, &r, &c, quiet);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn model_and_effort_shape() {
        for ok in [
            "opus",
            "claude-opus-5-5",
            "gpt-6.2-sol",
            "opencode-go/kimi-k3",
            "opus[1m]",
        ] {
            assert!(ok_model(ok), "{ok}");
        }
        for bad in ["", "-opus", "bad id!", "a;rm", &"a".repeat(81)] {
            assert!(!ok_model(bad), "{bad}");
        }
        assert!(ok_model(&"a".repeat(80)));
        assert!(ok_effort("low") && ok_effort("xhigh"));
        assert!(!ok_effort("x") && !ok_effort("High") && !ok_effort("BAD!"));
    }

    #[test]
    fn claude_init_reads_models_and_login() {
        let l = r#"{"type":"control_response","response":{"response":{"models":[{"value":"default"},{"value":"sonnet","displayName":"Sonnet","supportedEffortLevels":["low","Max"]},{"value":1}]}}}"#;
        let (ms, login) = claude_init(l).unwrap_or_default();
        assert_eq!(
            ms,
            vec![json!({ "id": "sonnet", "name": "Sonnet", "note": "", "efforts": ["low"] })]
        );
        assert!(!login, "account 가 없으면 로그인 안 됨");
        assert!(claude_init(r#"{"type":"system"}"#).is_none());
    }

    #[test]
    fn codex_parts() {
        let out = r#"[{"slug":"z","visibility":"list"},{"slug":"y","visibility":"list","priority":1,"supported_reasoning_levels":["medium"],"default_reasoning_level":"Bad"}]"#;
        assert_eq!(
            codex_list(out),
            vec![
                json!({ "id": "y", "name": "", "note": "", "efforts": ["medium"], "effort": "" }),
                json!({ "id": "z", "name": "", "note": "", "efforts": [], "effort": "" }),
            ]
        );
        assert!(codex_list("not json").is_empty());
        assert!(codex_ready("Logged in using ChatGPT"));
        assert!(!codex_ready("Not logged in"));
        assert_eq!(
            codex_default("x = 1\nmodel = \"gpt-6\"\n[profiles]\nmodel = \"other\""),
            "gpt-6"
        );
        assert_eq!(codex_default("models = \"no\"\n  model = \"indented\""), "");
        assert_eq!(codex_default("model = \"bad id!\""), "");
    }

    #[test]
    fn opencode_parts() {
        assert_eq!(opencode_list(" a/b \n\nbad line!\n").len(), 1);
        assert!(opencode_ready("anthropic OAuth"));
        assert!(!opencode_ready("0 credentials"));
    }

    #[test]
    fn summary_names_counts_and_ready() {
        let c = json!({ "list": { "codex": [{}, {}] }, "def": {}, "ready": { "claude-code": false, "codex": true, "opencode": false } });
        assert_eq!(summary(&c), "Codex 2개 · 붙은 AI: Codex");
    }

    /// 계정 여럿이 동시에 처음 붙어도 AI 목록은 한 번만 읽는다(FIX-bridge-rel-low 6) — 모두 같은 목록을 받는다
    #[tokio::test(flavor = "multi_thread")]
    async fn first_read_happens_once_for_many_accounts() {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicUsize, Ordering};
        let cache = Arc::new(Cache::default());
        let reads = Arc::new(AtomicUsize::new(0));
        let mut set = tokio::task::JoinSet::new();
        for _ in 0..4 {
            // clone: Arc — 계정 넷이 같은 캐시 · 셈을 함께 쓴다
            let (cache, reads) = (Arc::clone(&cache), Arc::clone(&reads));
            set.spawn(async move {
                cache
                    .get_with(|| async move {
                        reads.fetch_add(1, Ordering::SeqCst);
                        tokio::time::sleep(Duration::from_millis(200)).await;
                        json!({ "list": { "codex": [{ "id": "gpt-a" }] }, "def": {}, "ready": {} })
                    })
                    .await
            });
        }
        let got = set.join_all().await;
        assert_eq!(reads.load(Ordering::SeqCst), 1, "AI 목록을 한 번만 읽어요");
        assert!(got.iter().all(has_models), "모두 같은 목록을 받아요");
    }

    /// 실패(닿지 않음 · 답 전에 끊김 · 4xx · 5xx)는 오류 값 · 상태로 돌아올 뿐 멈추지 않는다
    #[tokio::test]
    async fn post_failures_come_back_as_values() -> anyhow::Result<()> {
        let http = reqwest::Client::new();
        let body = json!({ "list": { "codex": [] } });
        // 닫힌 포트
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let closed = format!("http://{}", l.local_addr()?);
        drop(l);
        let r = post(&http, &closed, "pes_x", &body).await;
        assert!(r.is_err());
        assert!(!report("a1", &r, &body, true));
        // 받자마자 끊는 서버
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let cut = format!("http://{}", l.local_addr()?);
        tokio::spawn(async move {
            while let Ok((s, _)) = l.accept().await {
                drop(s);
            }
        });
        let r = post(&http, &cut, "pes_x", &body).await;
        assert!(r.is_err(), "{r:?}");
        // 4xx · 5xx
        for s in [401u16, 413, 500] {
            let app = axum::Router::new().fallback(move || async move {
                axum::http::StatusCode::from_u16(s).unwrap_or(axum::http::StatusCode::IM_A_TEAPOT)
            });
            let l = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
            let base = format!("http://{}", l.local_addr()?);
            tokio::spawn(async move {
                let _ = axum::serve(l, app).await;
            });
            let r = post(&http, &base, "pes_x", &body).await;
            assert_eq!(r.as_ref().ok(), Some(&s));
            assert!(!report("a1", &r, &body, true));
        }
        Ok(())
    }
}
