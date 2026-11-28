//! 계정 — ~/.config/pes-bridge/accounts/<aN>/ 의 key(개인 키) 또는 token.json(OAuth 토큰), me.json(누구인지).
//! Node 브리지와 같은 파일 · 같은 꼴이라 예전 연결을 그대로 옮겨 온다(다시 「허용」하지 않아도 된다).
//! 예전 한 계정 설치(~/.config/pes-bridge/token.json · key)는 첫 계정(a1)으로 옮긴다(migrate).
use crate::paths::{Paths, write_private};
use crate::time::now_ms;
use anyhow::{Context, Result, anyhow, bail};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock, PoisonError};

/// 토큰을 갱신할 때 — 만료까지 이만큼 남으면
const REFRESH_BEFORE_MS: f64 = 86_400_000.0;

/// 한 계정 폴더의 토큰 갱신 상태. 같은 폴더를 연 Account 가 여럿이어도(갈래 셋 · 알림 · 금고 · 상시 실행의 확인) 하나를 함께 쓴다.
/// PES 는 갱신하면 예전 접속 토큰을 바로 끊는다 — 그래서 한 번에 한 곳만 갱신하고, 나머지는 그 결과(파일)를 읽는다.
struct TokenState {
    lock: tokio::sync::Mutex<()>,
    /// 지금 이 접속 토큰을 들고 도는 AI 실행 수(라운드 · 채팅 · 다듬기 — AI 설정 파일 · 환경 변수에 토큰이 들어 있다)
    leases: AtomicUsize,
}

type States = std::sync::Mutex<HashMap<PathBuf, Arc<TokenState>>>;

/// 계정 폴더마다의 토큰 갱신 상태(프로세스에 하나)
fn states() -> std::sync::MutexGuard<'static, HashMap<PathBuf, Arc<TokenState>>> {
    static ALL: OnceLock<States> = OnceLock::new();
    ALL.get_or_init(Default::default)
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
}

/// 계정을 뗐다(폴더를 지움) — 그 폴더의 갱신 상태도 버린다(오래 켜 둔 상시 실행에 지운 계정 항목이 쌓이지 않게).
/// 아직 그 상태를 쥔 작업(멈추는 중인 알림 · 갈래)은 자기 Arc 로 끝까지 쓴다
pub fn forget(dir: &Path) {
    states().remove(dir);
}

fn state(dir: &Path) -> Arc<TokenState> {
    let mut all = states();
    let st = all.entry(dir.to_path_buf()).or_insert_with(|| {
        Arc::new(TokenState {
            lock: tokio::sync::Mutex::new(()),
            leases: AtomicUsize::new(0),
        })
    });
    // clone: Arc — 같은 폴더의 계정들이 같은 잠금 · 셈을 함께 쓴다
    Arc::clone(st)
}

/// AI 실행이 토큰을 들고 있는 동안 — 이 표가 살아 있으면 만료 전까지 갱신하지 않는다(갱신하면 도는 실행이 401 로 끊긴다)
pub struct Lease(Option<Arc<TokenState>>);

impl Drop for Lease {
    fn drop(&mut self) {
        if let Some(st) = &self.0 {
            st.leases.fetch_sub(1, Ordering::SeqCst);
        }
    }
}

pub struct Account {
    pub id: String,
    pub dir: PathBuf,
}

fn has_cred(d: &Path) -> bool {
    d.join("token.json").is_file() || d.join("key").is_file()
}

/// 계정 번호(aN)의 N
fn num(id: &str) -> Option<u64> {
    id.strip_prefix('a').and_then(|x| x.parse::<u64>().ok())
}

/// 붙은 계정 번호들(연결 정보가 있는 것만, 번호 차례)
pub fn ids(paths: &Paths) -> Vec<String> {
    let mut v: Vec<(u64, String)> = std::fs::read_dir(&paths.accounts)
        .into_iter()
        .flatten()
        .filter_map(|e| e.ok())
        .filter_map(|e| e.file_name().into_string().ok())
        .filter_map(|n| num(&n).map(|k| (k, n)))
        .filter(|(_, n)| has_cred(&paths.accounts.join(n)))
        .collect();
    v.sort();
    v.into_iter().map(|(_, n)| n).collect()
}

/// 새 계정 번호 — 있는 폴더(연결 정보가 없어도)의 가장 큰 번호 + 1
pub fn next_id(paths: &Paths) -> String {
    let n = std::fs::read_dir(&paths.accounts)
        .into_iter()
        .flatten()
        .filter_map(|e| e.ok())
        .filter_map(|e| e.file_name().into_string().ok())
        .filter_map(|n| num(&n))
        .max()
        .map_or(1, |m| m + 1);
    format!("a{n}")
}

pub fn open(paths: &Paths, id: &str) -> Account {
    Account {
        id: id.to_string(),
        dir: paths.accounts.join(id),
    }
}

/// 예전 한 계정 설치(conf/token.json · key)를 첫 계정(a1)으로 옮긴다 — 붙은 계정이 하나도 없을 때만. 옮겼으면 true
pub fn migrate(paths: &Paths) -> Result<bool> {
    let old: Vec<&str> = ["token.json", "key"]
        .into_iter()
        .filter(|f| paths.conf.join(f).is_file())
        .collect();
    if old.is_empty() || !ids(paths).is_empty() {
        return Ok(false);
    }
    let d = paths.accounts.join("a1");
    std::fs::create_dir_all(&d)
        .with_context(|| format!("계정 폴더를 만들지 못했어요: {}", d.display()))?;
    for f in old {
        let to = d.join(f);
        std::fs::rename(paths.conf.join(f), &to)
            .with_context(|| format!("예전 연결 {f} 를 옮기지 못했어요"))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&to, std::fs::Permissions::from_mode(0o600))?;
        }
    }
    // 예전 MCP 설정에는 옛 키가 들어 있다 — 지운다(없으면 그만)
    let _ = std::fs::remove_file(paths.conf.join("mcp.json"));
    crate::log::line("예전 연결 토큰을 첫 계정(a1)으로 옮겼어요");
    Ok(true)
}

/// 저장해 둔 누구인지(me.json) — (PES 사용자 번호, 이메일)
pub fn saved_me(dir: &Path) -> Option<(Value, String)> {
    let v: Value =
        serde_json::from_str(&std::fs::read_to_string(dir.join("me.json")).ok()?).ok()?;
    let id = v.get("id").filter(|x| !x.is_null())?;
    let email = v.get("email").and_then(Value::as_str).unwrap_or_default();
    // clone: 읽은 JSON 은 곧 버리므로 번호 값만 꺼내 돌려준다
    Some((id.clone(), email.to_string()))
}

pub fn save_me(dir: &Path, me: &Value) -> Result<()> {
    let j = json!({ "id": me.get("id"), "email": me.get("email") });
    write_private(
        &dir.join("me.json"),
        serde_json::to_string_pretty(&j)?.as_bytes(),
    )
}

/// PES 가 토큰 갱신을 거절했다(갱신 토큰이 끊김 — 다른 곳에서 새로 「허용」했거나 연결 취소). 닿지 않은 것과 가른다
#[derive(Debug)]
pub struct Rejected(pub String);

impl std::fmt::Display for Rejected {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "토큰 갱신이 거절됐어요({})", self.0)
    }
}

impl std::error::Error for Rejected {}

/// GET /mcp/me 의 답 — PES 가 이 키를 받는지
#[derive(Debug)]
pub enum Me {
    /// 받는다 — 누구인지(id 가 있는 JSON)
    Ok(Value),
    /// 받지 않는다(401) — 확실히 끊겼다
    Rejected,
    /// 답을 받지 못했다(닿지 않음 · 5xx · 401 아닌 거절 · 읽지 못함) — 끊겼는지 모른다. 까닭
    Unreachable(String),
}

/// 이 키가 누구인지(GET /mcp/me) — 받지 않거나 답을 받지 못하면 None
pub async fn who(http: &reqwest::Client, base: &str, key: &str) -> Option<Value> {
    match ask_me(http, base, key).await {
        Me::Ok(v) => Some(v),
        Me::Rejected | Me::Unreachable(_) => None,
    }
}

/// 이 키가 누구인지(GET /mcp/me)
pub async fn ask_me(http: &reqwest::Client, base: &str, key: &str) -> Me {
    let r = match http
        .get(format!("{base}/mcp/me"))
        .bearer_auth(key)
        .send()
        .await
    {
        Ok(r) => r,
        Err(e) => return Me::Unreachable(format!("닿지 않음: {e}")),
    };
    let status = r.status();
    if status.as_u16() == 401 {
        return Me::Rejected;
    }
    if !status.is_success() {
        return Me::Unreachable(format!("HTTP {}", status.as_u16()));
    }
    match r.json::<Value>().await {
        Ok(v) if v.get("id").is_some_and(|x| !x.is_null()) => Me::Ok(v),
        Ok(_) => Me::Unreachable("답에 사용자 번호가 없어요".to_string()),
        Err(e) => Me::Unreachable(format!("답을 읽지 못함: {e}")),
    }
}

/// 쓸 계정 — want(번호, 예: a2)를 주면 그것, 없으면 번호가 가장 작은 계정
pub fn pick(paths: &Paths, want: Option<&str>) -> Result<Account> {
    if let Some(id) = want {
        let a = open(paths, id);
        if !has_cred(&a.dir) {
            bail!(
                "계정 {id} 에 연결 정보가 없어요({}) — 먼저 붙여 주세요: pes-bridge --add",
                a.dir.display()
            );
        }
        return Ok(a);
    }
    let id = ids(paths)
        .into_iter()
        .next()
        .ok_or_else(|| anyhow!("붙은 계정이 없어요 — 먼저 붙여 주세요: pes-bridge --add"))?;
    Ok(open(paths, &id))
}

fn valid_key(k: &str) -> bool {
    k.len() >= 24
        && k.get(..4).is_some_and(|p| p.eq_ignore_ascii_case("pes_"))
        && k.chars().skip(4).all(|c| c.is_ascii_alphanumeric())
}

impl Account {
    fn file_key(&self) -> Option<String> {
        let k = std::fs::read_to_string(self.dir.join("key")).ok()?;
        let k = k.trim();
        valid_key(k).then(|| k.to_string())
    }

    /// 직접 넣은 개인 키를 쓰는 계정인지(갱신할 토큰이 없다)
    pub fn uses_file_key(&self) -> bool {
        self.file_key().is_some()
    }

    /// 쓸 키: 직접 넣은 개인 키 → 저장된 토큰(만료 하루 전이면 갱신). 못 받으면 오류(다시 붙여야 한다).
    /// 갱신은 계정마다 한 번에 하나 — 기다린 쪽은 먼저 갱신한 쪽의 새 토큰을 받는다
    pub async fn key(&self, http: &reqwest::Client, base: &str) -> Result<String> {
        if let Some(k) = self.file_key() {
            return Ok(k);
        }
        let st = state(&self.dir);
        let _g = st.lock.lock().await;
        self.key_locked(http, base, &st).await
    }

    /// 갱신하지 않고 읽기만 하는 키 — CLI(--list · --remove · --add)용. 다른 프로세스(켜져 있는 브리지)가 이 토큰으로
    /// AI 를 돌리는 중일 수 있어, 여기서 갱신하면 PES 가 그 토큰을 끊는다. 만료됐거나 토큰이 없으면 None(갱신은 상시 실행이 한다)
    pub fn stored_key(&self) -> Option<String> {
        if let Some(k) = self.file_key() {
            return Some(k);
        }
        let raw = std::fs::read_to_string(self.dir.join("token.json")).ok()?;
        let tok: Value = serde_json::from_str(&raw).ok()?;
        let access = tok.get("access").and_then(Value::as_str)?;
        let exp = tok.get("exp").and_then(Value::as_f64).unwrap_or(0.0);
        (!access.is_empty() && exp > now_ms() as f64).then(|| access.to_string())
    }

    /// AI 실행에 넘길 키와 표 — 표가 살아 있는 동안 다른 곳은 만료 전까지 갱신하지 않는다
    pub async fn key_leased(&self, http: &reqwest::Client, base: &str) -> Result<(String, Lease)> {
        if let Some(k) = self.file_key() {
            return Ok((k, Lease(None)));
        }
        let st = state(&self.dir);
        let k = {
            let _g = st.lock.lock().await;
            let k = self.key_locked(http, base, &st).await?;
            st.leases.fetch_add(1, Ordering::SeqCst);
            k
        };
        Ok((k, Lease(Some(st))))
    }

    async fn key_locked(
        &self,
        http: &reqwest::Client,
        base: &str,
        st: &TokenState,
    ) -> Result<String> {
        let file = self.dir.join("token.json");
        // 잠금(tokio Mutex)을 쥔 채 일꾼 스레드를 막지 않게 비동기로 읽는다
        let raw = tokio::fs::read_to_string(&file)
            .await
            .with_context(|| format!("연결 토큰을 읽지 못했어요: {}", file.display()))?;
        let tok: Value = serde_json::from_str(&raw).context("연결 토큰 파일이 JSON 이 아니에요")?;
        let access = tok
            .get("access")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let exp = tok.get("exp").and_then(Value::as_f64).unwrap_or(0.0);
        let now = now_ms() as f64;
        if exp - now > REFRESH_BEFORE_MS && !access.is_empty() {
            return Ok(access.to_string());
        }
        // 도는 AI 실행이 이 토큰을 쓰고 있으면 만료 전까지 갱신을 미룬다(끝나면 다음 키 찾기 때 갱신한다)
        if st.leases.load(Ordering::SeqCst) > 0 && exp > now && !access.is_empty() {
            return Ok(access.to_string());
        }
        match self.refresh(http, base, &tok).await {
            Ok(k) => Ok(k),
            Err(e) if exp > now && !access.is_empty() => {
                crate::log::line(&format!(
                    "[{}] 토큰을 갱신하지 못했어요(아직 쓸 수 있어 그대로 써요): {e}",
                    self.id
                ));
                Ok(access.to_string())
            }
            Err(e) => Err(e.context(format!(
                "계정 {} 은 다시 붙여야 해요: pes-bridge --remove {} 뒤 --add",
                self.id, self.id
            ))),
        }
    }

    /// 토큰을 지금 갱신한다(알림에 붙지 못하고 PES 가 401 일 때). stale: 401 을 받은 토큰 —
    /// 그사이 다른 곳이 이미 갱신했으면(파일의 토큰이 다르면) 다시 갱신하지 않고 새 토큰을 돌려준다. 개인 키 계정이면 오류
    pub async fn refresh_now(
        &self,
        http: &reqwest::Client,
        base: &str,
        stale: &str,
    ) -> Result<String> {
        let st = state(&self.dir);
        let _g = st.lock.lock().await;
        let raw = tokio::fs::read_to_string(self.dir.join("token.json"))
            .await
            .context("연결 토큰이 없어요")?;
        let tok: Value = serde_json::from_str(&raw).context("연결 토큰 파일이 JSON 이 아니에요")?;
        let access = tok
            .get("access")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if !access.is_empty() && access != stale {
            return Ok(access.to_string());
        }
        self.refresh(http, base, &tok).await
    }

    async fn refresh(&self, http: &reqwest::Client, base: &str, tok: &Value) -> Result<String> {
        let refresh = tok
            .get("refresh")
            .and_then(Value::as_str)
            .ok_or_else(|| anyhow::Error::new(Rejected("갱신 토큰이 없어요".to_string())))?;
        let client = tok
            .get("client_id")
            .and_then(Value::as_str)
            .ok_or_else(|| anyhow::Error::new(Rejected("client_id 가 없어요".to_string())))?;
        let r = http
            .post(format!("{base}/oauth/token"))
            .form(&[
                ("grant_type", "refresh_token"),
                ("refresh_token", refresh),
                ("client_id", client),
            ])
            .send()
            .await
            .context("토큰 갱신 요청이 가지 않았어요")?;
        let status = r.status();
        let t: Value = r.json().await.unwrap_or(Value::Null);
        let Some(access) = t.get("access_token").and_then(Value::as_str) else {
            let why = t
                .get("error")
                .and_then(Value::as_str)
                .map_or_else(|| format!("HTTP {status}"), str::to_string);
            // 400 · 401(invalid_grant 등)은 PES 가 거절한 것 — 그 밖(5xx · 읽지 못함)은 닿지 않은 것과 같이 본다
            if status.as_u16() == 400 || status.as_u16() == 401 {
                return Err(anyhow::Error::new(Rejected(why)));
            }
            bail!("토큰 갱신 답을 받지 못했어요({why})");
        };
        let next_refresh = t
            .get("refresh_token")
            .and_then(Value::as_str)
            .unwrap_or(refresh);
        let exp = now_ms() + t.get("expires_in").and_then(Value::as_i64).unwrap_or(0) * 1000;
        let next =
            json!({ "client_id": client, "access": access, "refresh": next_refresh, "exp": exp });
        let bytes = serde_json::to_string_pretty(&next)?.into_bytes();
        let file = self.dir.join("token.json");
        // 잠금을 쥔 채 막는 파일 쓰기(fsync · 이름 바꾸기 다시 시도)를 하므로 막아도 되는 스레드에서
        tokio::task::spawn_blocking(move || write_private(&file, &bytes))
            .await
            .context("토큰 저장 작업이 멈췄어요")?
            .context("새 토큰을 저장하지 못했어요 — PES 는 예전 토큰을 이미 끊었어요. 다시 붙여야 할 수 있어요")?;
        crate::log::line(&format!("[{}] 토큰을 갱신했어요", self.id));
        Ok(access.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 가짜 PES 토큰 길 — 갱신할 때마다 새 접속 토큰(acc-1, acc-2 …). 부른 횟수를 센다.
    /// PES 처럼 갱신하면 예전 토큰은 바로 죽는다 — 그래서 한 계정은 한 번만 갱신해야 한다
    async fn token_server() -> anyhow::Result<(String, Arc<AtomicUsize>)> {
        let n = Arc::new(AtomicUsize::new(0));
        // clone: Arc — 서버 작업과 시험이 같은 셈을 본다
        let n2 = Arc::clone(&n);
        // 본문을 다 읽고 답한다 — 읽지 않은 본문을 두고 닫으면 Windows 는 연결을 RST(os error 10054)로 끊어 받는 쪽이 답을 잃는다(win-d-0001)
        let app = axum::Router::new().route(
            "/oauth/token",
            axum::routing::post(move |_body: axum::body::Bytes| {
                let n = Arc::clone(&n2);
                async move {
                    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
                    let k = n.fetch_add(1, Ordering::SeqCst) + 1;
                    axum::Json(json!({ "access_token": format!("acc-{k}"), "refresh_token": format!("ref-{k}"), "expires_in": 604800 }))
                }
            }),
        );
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let base = format!("http://{}", l.local_addr()?);
        tokio::spawn(async move {
            let _ = axum::serve(l, app).await;
        });
        Ok((base, n))
    }

    fn put_token(dir: &Path, access: &str, exp: i64) -> Result<()> {
        std::fs::create_dir_all(dir)?;
        std::fs::write(
            dir.join("token.json"),
            json!({ "client_id": "cid", "access": access, "refresh": "ref-0", "exp": exp })
                .to_string(),
        )?;
        Ok(())
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn refresh_runs_once_for_everyone() -> anyhow::Result<()> {
        let (base, n) = token_server().await?;
        let d = tempfile::tempdir()?;
        let p = paths(d.path());
        // 만료 한 시간 전 — 갱신할 때. 갈래 셋 · 알림 · 금고가 한꺼번에 키를 찾는다(각자 계정을 연다)
        put_token(&p.accounts.join("a1"), "acc-0", now_ms() + 3_600_000)?;
        let http = reqwest::Client::new();
        let mut set = tokio::task::JoinSet::new();
        for _ in 0..6 {
            let acc = open(&p, "a1");
            // clone: 작업마다 자기 몫(같은 연결 풀 · 주소)
            let (h, b) = (http.clone(), base.clone());
            set.spawn(async move { acc.key(&h, &b).await.map_err(|e| e.to_string()) });
        }
        let mut got = Vec::new();
        while let Some(r) = set.join_next().await {
            got.push(r?.map_err(anyhow::Error::msg)?);
        }
        assert_eq!(n.load(Ordering::SeqCst), 1, "한 번만 갱신해요");
        assert!(
            got.iter().all(|k| k == "acc-1"),
            "모두 새 토큰을 받아요: {got:?}"
        );
        Ok(())
    }

    fn paths(root: &Path) -> Paths {
        Paths::at(root.join("home"), root.join("conf"))
    }

    #[tokio::test]
    async fn refresh_waits_while_a_run_uses_the_token() -> anyhow::Result<()> {
        let (base, n) = token_server().await?;
        let d = tempfile::tempdir()?;
        let p = paths(d.path());
        let dir = p.accounts.join("a1");
        let http = reqwest::Client::new();
        put_token(&dir, "acc-0", now_ms() + 3 * 86_400_000)?;
        // 라운드가 토큰을 받아 AI 에 넘긴다(아직 넉넉해 갱신하지 않는다)
        let (k, lease) = open(&p, "a1").key_leased(&http, &base).await?;
        assert_eq!((k.as_str(), n.load(Ordering::SeqCst)), ("acc-0", 0));
        // 도는 동안 갱신할 때가 된다 — 다른 갈래는 갱신하지 않고 같은 토큰을 쓴다
        put_token(&dir, "acc-0", now_ms() + 3_600_000)?;
        assert_eq!(open(&p, "a1").key(&http, &base).await?, "acc-0");
        assert_eq!(
            n.load(Ordering::SeqCst),
            0,
            "도는 실행의 토큰을 끊지 않아요"
        );
        drop(lease);
        assert_eq!(open(&p, "a1").key(&http, &base).await?, "acc-1");
        assert_eq!(n.load(Ordering::SeqCst), 1, "실행이 끝나면 갱신해요");
        // 이미 만료된 토큰은 도는 실행이 있어도 갱신한다(어차피 죽은 토큰)
        let (_, lease) = open(&p, "a1").key_leased(&http, &base).await?;
        put_token(&dir, "acc-1", now_ms() - 1000)?;
        assert_eq!(open(&p, "a1").key(&http, &base).await?, "acc-2");
        drop(lease);
        Ok(())
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn refresh_after_401_happens_once() -> anyhow::Result<()> {
        let (base, n) = token_server().await?;
        let d = tempfile::tempdir()?;
        let p = paths(d.path());
        put_token(&p.accounts.join("a1"), "acc-0", now_ms() + 3 * 86_400_000)?;
        let http = reqwest::Client::new();
        // 두 곳이 같은 죽은 토큰(acc-0)으로 401 을 받고 함께 갱신하려 한다
        let (a, b) = (open(&p, "a1"), open(&p, "a1"));
        let (x, y) = tokio::join!(
            a.refresh_now(&http, &base, "acc-0"),
            b.refresh_now(&http, &base, "acc-0")
        );
        assert_eq!((x?, y?), ("acc-1".to_string(), "acc-1".to_string()));
        assert_eq!(n.load(Ordering::SeqCst), 1);
        Ok(())
    }

    /// 계정을 떼면 그 폴더의 갱신 상태 항목도 지운다(FIX-t23-t24-2 ticket-23 5)
    #[test]
    fn forget_drops_the_token_state() -> Result<()> {
        let d = tempfile::tempdir()?;
        let dir = d.path().join("a9");
        let _ = state(&dir);
        assert!(states().contains_key(&dir));
        forget(&dir);
        assert!(!states().contains_key(&dir), "지운 계정 항목이 남지 않아요");
        Ok(())
    }

    #[test]
    fn key_shape() {
        assert!(valid_key("pes_abcdefghijklmnopqrstuv12"));
        assert!(!valid_key("pes_short"));
        assert!(!valid_key("xyz_abcdefghijklmnopqrstuv12"));
        assert!(!valid_key("pes_abcdefghijklmnopqrstu-12"));
    }

    #[test]
    fn ids_sorted_by_number_and_next_id() -> Result<()> {
        let d = tempfile::tempdir()?;
        let p = paths(d.path());
        for (id, f) in [("a10", "key"), ("a2", "token.json"), ("a3", "")] {
            let dir = p.accounts.join(id);
            std::fs::create_dir_all(&dir)?;
            if !f.is_empty() {
                std::fs::write(dir.join(f), "x")?;
            }
        }
        std::fs::create_dir_all(p.accounts.join("junk"))?;
        assert_eq!(
            ids(&p),
            vec!["a2".to_string(), "a10".to_string()],
            "연결 정보가 없는 a3 · 이름이 다른 폴더는 뺀다"
        );
        assert_eq!(next_id(&p), "a11");
        Ok(())
    }

    #[test]
    fn legacy_single_account_moves_to_a1() -> Result<()> {
        let d = tempfile::tempdir()?;
        let p = paths(d.path());
        std::fs::create_dir_all(&p.conf)?;
        std::fs::write(p.conf.join("token.json"), r#"{"access":"x"}"#)?;
        std::fs::write(p.conf.join("mcp.json"), "{}")?;
        assert!(migrate(&p)?);
        assert!(p.accounts.join("a1/token.json").is_file());
        assert!(!p.conf.join("token.json").exists() && !p.conf.join("mcp.json").exists());
        assert_eq!(ids(&p), vec!["a1".to_string()]);
        // 계정이 이미 있으면 다시 옮기지 않는다
        std::fs::write(p.conf.join("key"), "pes_abcdefghijklmnopqrstuv12")?;
        assert!(!migrate(&p)?);
        assert!(p.conf.join("key").is_file());
        Ok(())
    }

    #[test]
    fn me_saved_and_read() -> Result<()> {
        let d = tempfile::tempdir()?;
        save_me(
            d.path(),
            &json!({ "id": 7, "email": "a@b.c", "engine": "codex" }),
        )?;
        assert_eq!(saved_me(d.path()), Some((json!(7), "a@b.c".to_string())));
        Ok(())
    }
}
