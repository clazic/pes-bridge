//! PES 로그인 연결(OAuth · PKCE) — 이 컴퓨터의 브리지를 앱으로 등록하고, 사람이 브라우저에서 「허용」하면 토큰을 계정 폴더에 받는다.
//! Node 브리지 oauthLogin 과 같은 길: POST /oauth/register → 브라우저 /oauth/authorize → 127.0.0.1:<port>/callback → POST /oauth/token.
//! 받은 토큰(token.json)은 0600 으로 둔다. 로그 · 화면에는 토큰을 찍지 않는다(허용 주소에는 토큰이 없다).
use crate::log::line;
use crate::paths::write_private;
use crate::time::now_ms;
use anyhow::{Context, Result, anyhow, bail};
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::path::Path;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

/// 연결 받을 곳의 기본 포트(Node 브리지와 같다 — PES 에 등록한 주소와 맞아야 한다). PES_BRIDGE_PORT 로 바꿀 수 있다
pub const PORT: u16 = 53682;

pub fn port() -> u16 {
    std::env::var("PES_BRIDGE_PORT")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(PORT)
}

fn b64u(b: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(b)
}

/// 브라우저로 주소 열기 — 못 열면 까닭을 돌려준다(주소는 이미 로그에 있다)
fn open_url(u: &str) -> Result<()> {
    let st = if cfg!(windows) {
        std::process::Command::new("rundll32")
            .args(["url.dll,FileProtocolHandler", u])
            .spawn()
    } else if cfg!(target_os = "macos") {
        std::process::Command::new("open").arg(u).spawn()
    } else {
        std::process::Command::new("xdg-open").arg(u).spawn()
    };
    st.map(|_| ()).context("브라우저를 열지 못했어요")
}

/// 질의 글(a=b&c=d)에서 이름 하나의 값(%XX · + 를 푼다)
pub fn query_get(q: &str, name: &str) -> Option<String> {
    url::form_urlencoded::parse(q.as_bytes())
        .find(|(k, _)| k == name)
        .map(|(_, v)| v.into_owned())
}

const WRONG_HTML: &str = "<meta charset=\"utf-8\"><p style=\"font:16px sans-serif;margin:40px\">이 주소는 지금 연결 중인 PES 브리지 로그인의 것이 아니에요. 브리지가 연 「허용」 화면에서 다시 해 주세요.</p>";

const DONE_HTML: &str = "<meta charset=\"utf-8\"><p style=\"font:16px sans-serif;margin:40px\">PES 브리지를 연결했어요. 이 창은 닫아도 돼요.</p>";

/// 답을 다 쓴 뒤 닫기 — 이쪽이 먼저 닫지 않고(FIN 을 먼저 보내지 않고) 받는 쪽이 닫을 때까지(최대 2초) 기다린 뒤 놓는다.
/// 답에 「connection: close」를 붙였으니 브라우저 · HTTP 클라이언트는 답을 다 읽고 닫는다.
/// 이쪽이 먼저 닫으면 Windows 에서 가끔 받는 쪽이 RST(os error 10054)를 받아 답을 잃는다 — d 에서 1000번씩 4갈래 동시에:
/// 답 쓰고 바로 놓기 6/1500(혼자), 보내기 쪽 닫기(shutdown) 뒤 기다리기 22/4000, 먼저 닫지 않고 기다리기 0/4000(win-d-0001 · FIX-bridge-win-2 1)
async fn close_gently(s: &mut tokio::net::TcpStream) {
    let _ = s.flush().await;
    let mut sink = [0u8; 1024];
    let _ = tokio::time::timeout(Duration::from_secs(2), async {
        while let Ok(n) = s.read(&mut sink).await {
            if n == 0 {
                break;
            }
        }
    })
    .await;
}

/// 127.0.0.1:<port> 에서 이 로그인의 /callback(state 가 맞는 것)을 받는다 → (code, error)
/// state 가 틀린 요청(다른 탭 · 낡은 주소 · 이 컴퓨터의 다른 프로그램)은 400 으로 돌려보내고 계속 기다린다
async fn wait_callback(listener: tokio::net::TcpListener, state: &str) -> Result<(String, String)> {
    loop {
        let (mut s, _) = listener
            .accept()
            .await
            .context("연결 받을 곳에서 요청을 받지 못했어요")?;
        let mut buf = vec![0u8; 8192];
        let mut n = 0;
        // 요청 줄 · 머리글 끝(빈 줄)까지만 읽는다
        while n < buf.len() {
            let Ok(Ok(k)) =
                tokio::time::timeout(Duration::from_secs(10), s.read(&mut buf[n..])).await
            else {
                break;
            };
            if k == 0 {
                break;
            }
            n += k;
            if buf[..n].windows(4).any(|w| w == b"\r\n\r\n") {
                break;
            }
        }
        let head = String::from_utf8_lossy(&buf[..n]);
        let target = head
            .lines()
            .next()
            .and_then(|l| l.split_whitespace().nth(1))
            .unwrap_or_default()
            .to_string();
        let (path, q) = target.split_once('?').unwrap_or((target.as_str(), ""));
        if path != "/callback" {
            let _ = s
                .write_all(
                    b"HTTP/1.1 404 Not Found\r\ncontent-length: 0\r\nconnection: close\r\n\r\n",
                )
                .await;
            close_gently(&mut s).await;
            continue;
        }
        if query_get(q, "state").as_deref() != Some(state) {
            let body = WRONG_HTML.as_bytes();
            let resp = format!(
                "HTTP/1.1 400 Bad Request\r\ncontent-type: text/html; charset=utf-8\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
                body.len()
            );
            let _ = s.write_all(resp.as_bytes()).await;
            let _ = s.write_all(body).await;
            close_gently(&mut s).await;
            line(
                "이 로그인 창의 것이 아닌 요청(state 다름)을 받아 무시했어요 — 「허용」을 계속 기다려요",
            );
            continue;
        }
        let body = DONE_HTML.as_bytes();
        let resp = format!(
            "HTTP/1.1 200 OK\r\ncontent-type: text/html; charset=utf-8\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
            body.len()
        );
        let _ = s.write_all(resp.as_bytes()).await;
        let _ = s.write_all(body).await;
        close_gently(&mut s).await;
        return Ok((
            query_get(q, "code").unwrap_or_default(),
            query_get(q, "error_description")
                .or_else(|| query_get(q, "error"))
                .unwrap_or_default(),
        ));
    }
}

/// 로그인 연결 — 토큰을 dir/token.json 에 받는다. open=false 면 브라우저를 열지 않고 「AUTHORIZE_URL <주소>」만 보인다
pub async fn login(http: &reqwest::Client, base: &str, dir: &Path, open: bool) -> Result<()> {
    let port = port();
    let redirect = format!("http://127.0.0.1:{port}/callback");
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", port))
        .await
        .with_context(|| format!("연결 받을 곳(127.0.0.1:{port})을 열지 못했어요 — 켜져 있는 다른 브리지 · 로그인 창이 있으면 닫고 다시 해 주세요"))?;
    let reg: Value = http
        .post(format!("{base}/oauth/register"))
        .json(&json!({ "client_name": "PES 외부 AI", "redirect_uris": [redirect] }))
        .send()
        .await
        .context("PES 에 닿지 않아요(/oauth/register)")?
        .json()
        .await
        .context("앱 등록 답이 JSON 이 아니에요")?;
    let client = reg
        .get("client_id")
        .and_then(Value::as_str)
        .ok_or_else(|| {
            anyhow!(
                "앱 등록 실패: {}",
                reg.to_string().chars().take(200).collect::<String>()
            )
        })?
        .to_string();
    let verifier = b64u(&rand::random::<[u8; 32]>());
    let challenge = b64u(&Sha256::digest(verifier.as_bytes()));
    let state = b64u(&rand::random::<[u8; 12]>());
    let mut u =
        url::Url::parse(&format!("{base}/oauth/authorize")).context("PES 주소가 맞지 않아요")?;
    u.query_pairs_mut()
        .append_pair("response_type", "code")
        .append_pair("client_id", &client)
        .append_pair("redirect_uri", &redirect)
        .append_pair("code_challenge", &challenge)
        .append_pair("code_challenge_method", "S256")
        .append_pair("state", &state)
        .append_pair("scope", "pes.read pes.write");
    line(&format!(
        "브라우저에서 붙일 계정으로 PES 에 로그인한 뒤 「허용」을 눌러 주세요: {u}"
    ));
    if open {
        if let Err(e) = open_url(u.as_str()) {
            line(&format!("{e:#} — 위 주소를 브라우저에 붙여 넣어 주세요"));
        }
    } else {
        println!("AUTHORIZE_URL {u}");
    }
    let (code, err) =
        tokio::time::timeout(Duration::from_secs(600), wait_callback(listener, &state))
            .await
            .map_err(|_| anyhow!("10분 안에 허용하지 않았어요"))??;
    if code.is_empty() {
        bail!(
            "{}",
            if err.is_empty() {
                "허용하지 않았거나 응답이 달라요".to_string()
            } else {
                err
            }
        );
    }
    let t: Value = http
        .post(format!("{base}/oauth/token"))
        .form(&[
            ("grant_type", "authorization_code"),
            ("code", code.as_str()),
            ("redirect_uri", redirect.as_str()),
            ("client_id", client.as_str()),
            ("code_verifier", verifier.as_str()),
        ])
        .send()
        .await
        .context("PES 에 닿지 않아요(/oauth/token)")?
        .json()
        .await
        .context("토큰 답이 JSON 이 아니에요")?;
    let access = t
        .get("access_token")
        .and_then(Value::as_str)
        .ok_or_else(|| {
            anyhow!(
                "토큰 받기 실패: {}",
                t.get("error")
                    .and_then(Value::as_str)
                    .unwrap_or("알 수 없음")
            )
        })?;
    let exp = now_ms() + t.get("expires_in").and_then(Value::as_i64).unwrap_or(0) * 1000;
    let tok = json!({ "client_id": client, "access": access, "refresh": t.get("refresh_token"), "exp": exp });
    write_private(
        &dir.join("token.json"),
        serde_json::to_string_pretty(&tok)?.as_bytes(),
    )
    .context("토큰을 저장하지 못했어요")?;
    line("PES 로그인 연결을 마쳤어요(토큰 저장)");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::query_get;

    #[test]
    fn query_values_are_decoded() {
        assert_eq!(
            query_get("code=a%2Bb&state=x+y", "code").as_deref(),
            Some("a+b")
        );
        assert_eq!(
            query_get("code=a%2Bb&state=x+y", "state").as_deref(),
            Some("x y")
        );
        assert_eq!(query_get("code=1", "state"), None);
    }
}
