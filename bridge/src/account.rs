//! 계정 — ~/.config/pes-bridge/accounts/<aN>/ 의 key(개인 키) 또는 token.json(OAuth 토큰), me.json(누구인지).
//! Node 브리지와 같은 파일 · 같은 꼴이라 예전 연결을 그대로 옮겨 온다(다시 「허용」하지 않아도 된다).
//! 예전 한 계정 설치(~/.config/pes-bridge/token.json · key)는 첫 계정(a1)으로 옮긴다(migrate).
use crate::paths::{Paths, write_private};
use crate::time::now_ms;
use anyhow::{Context, Result, anyhow, bail};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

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

/// 이 키가 누구인지(GET /mcp/me) — 받지 않으면(401 · 연결 오류) None
pub async fn who(http: &reqwest::Client, base: &str, key: &str) -> Option<Value> {
    let r = http
        .get(format!("{base}/mcp/me"))
        .bearer_auth(key)
        .send()
        .await
        .ok()?;
    if !r.status().is_success() {
        return None;
    }
    let v: Value = r.json().await.ok()?;
    v.get("id").filter(|x| !x.is_null())?;
    Some(v)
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

    /// 쓸 키: 직접 넣은 개인 키 → 저장된 토큰(만료 하루 전이면 갱신). 못 받으면 오류(다시 붙여야 한다)
    pub async fn key(&self, http: &reqwest::Client, base: &str) -> Result<String> {
        if let Some(k) = self.file_key() {
            return Ok(k);
        }
        let file = self.dir.join("token.json");
        let raw = std::fs::read_to_string(&file)
            .with_context(|| format!("연결 토큰을 읽지 못했어요: {}", file.display()))?;
        let tok: Value = serde_json::from_str(&raw).context("연결 토큰 파일이 JSON 이 아니에요")?;
        let access = tok
            .get("access")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let exp = tok.get("exp").and_then(Value::as_f64).unwrap_or(0.0);
        let now = now_ms() as f64;
        if exp - now > 86_400_000.0 && !access.is_empty() {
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

    /// 토큰을 지금 갱신한다(알림에 붙지 못하고 PES 가 401 일 때). 개인 키 계정이면 오류
    pub async fn refresh_now(&self, http: &reqwest::Client, base: &str) -> Result<String> {
        let raw =
            std::fs::read_to_string(self.dir.join("token.json")).context("연결 토큰이 없어요")?;
        let tok: Value = serde_json::from_str(&raw).context("연결 토큰 파일이 JSON 이 아니에요")?;
        self.refresh(http, base, &tok).await
    }

    async fn refresh(&self, http: &reqwest::Client, base: &str, tok: &Value) -> Result<String> {
        let refresh = tok
            .get("refresh")
            .and_then(Value::as_str)
            .ok_or_else(|| anyhow!("갱신 토큰이 없어요"))?;
        let client = tok
            .get("client_id")
            .and_then(Value::as_str)
            .ok_or_else(|| anyhow!("client_id 가 없어요"))?;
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
        let t: Value = r.json().await.context("토큰 갱신 답이 JSON 이 아니에요")?;
        let access = t
            .get("access_token")
            .and_then(Value::as_str)
            .ok_or_else(|| anyhow!("토큰 갱신이 거절됐어요"))?;
        let next_refresh = t
            .get("refresh_token")
            .and_then(Value::as_str)
            .unwrap_or(refresh);
        let exp = now_ms() + t.get("expires_in").and_then(Value::as_i64).unwrap_or(0) * 1000;
        let next =
            json!({ "client_id": client, "access": access, "refresh": next_refresh, "exp": exp });
        write_private(
            &self.dir.join("token.json"),
            serde_json::to_string_pretty(&next)?.as_bytes(),
        )?;
        crate::log::line(&format!("[{}] 토큰을 갱신했어요", self.id));
        Ok(access.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paths(root: &Path) -> Paths {
        Paths::at(root.join("home"), root.join("conf"))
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
