//! 조사 도구 키 금고(Vault) — PES 에 등록된 키(POST /mcp/tool-keys)를 받아 이 프로세스의 메모리에만 둔다(Node 브리지 relay.mjs Vault 와 같은 길).
//! - 계정 폴더의 기기 키(device.json)로 서명한 요청만 서버가 받는다(연결 토큰만으로는 받지 못한다 — 토큰은 AI 프로세스도 갖는다).
//! - 요청마다 일회용 ECDH P-256 키를 보내고, 서버는 그 키로만 풀리는 AES-256-GCM 암호문을 준다(HKDF-SHA256, salt = nonce, info = "pes-tool-keys v1", AAD = "<ts>.<nonce>").
//! - 키는 파일 · 환경 변수 · 로그에 쓰지 않는다. 로컬 중계(relay.rs)가 조사 CLI 의 요청에 끼워 넣는다.
//! - 받지 못하면(예전 서버 404 · 연결 문제) None — 그때 조사 CLI 는 이 컴퓨터 CLI 의 키로 돈다(티켓 22 동작).
use crate::log::line;
use crate::pes::Pes;
use crate::time::now_ms;
use aes_gcm::aead::{Aead, KeyInit, Payload};
use aes_gcm::{Aes256Gcm, Nonce};
use anyhow::{Context, Result, anyhow, bail};
use base64::Engine as _;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use hkdf::Hkdf;
use p256::PublicKey;
use p256::ecdh::EphemeralSecret;
use p256::elliptic_curve::sec1::ToEncodedPoint;
use serde_json::{Map, Value, json};
use sha2::Sha256;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::Mutex;

/// 키 하나 — id: 서버의 키 번호(사용량 보고에 쓴다)
pub struct ToolKey {
    pub id: Value,
    pub key: String,
    pub secret: Option<String>,
}

/// 도구 하나의 키 풀 — extra: VWorld 등록 도메인 등
#[derive(Default)]
pub struct Pool {
    pub keys: Vec<ToolKey>,
    pub extra: String,
}

/// 서버가 내준 키(도구 이름 → 풀)
pub type Tools = HashMap<String, Pool>;

pub const INFO: &[u8] = b"pes-tool-keys v1";

/// 서버 답(평문 JSON {tools:{…}})을 풀로 바꾼다
pub fn parse_tools(v: &Value) -> Tools {
    let mut out = Tools::new();
    let Some(m) = v.get("tools").and_then(Value::as_object) else {
        return out;
    };
    for (name, t) in m {
        let keys = t
            .get("keys")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|k| {
                let key = k
                    .get("key")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())?;
                Some(ToolKey {
                    id: k.get("id").map_or(json!(0), |x| x.to_owned()),
                    key: key.to_string(),
                    secret: k.get("secret").and_then(Value::as_str).map(str::to_string),
                })
            })
            .collect();
        let extra = match t.get("extra") {
            Some(Value::String(s)) => s.to_string(),
            _ => String::new(),
        };
        out.insert(name.to_string(), Pool { keys, extra });
    }
    out
}

/// 서버 답 {spk, iv, ct} 를 푼다(내 일회용 키 · nonce · ts 로)
pub fn open_sealed(eph: &EphemeralSecret, nonce: &str, ts: i64, resp: &Value) -> Result<Value> {
    let get = |k: &str| -> Result<Vec<u8>> {
        let s = resp
            .get(k)
            .and_then(Value::as_str)
            .ok_or_else(|| anyhow!("서버 답에 {k} 가 없어요"))?;
        STANDARD
            .decode(s)
            .with_context(|| format!("서버 답의 {k} 를 읽지 못했어요"))
    };
    let peer = PublicKey::from_sec1_bytes(&get("spk")?)
        .map_err(|_| anyhow!("서버 공개 키가 맞지 않아요"))?;
    let shared = eph.diffie_hellman(&peer);
    let hk = Hkdf::<Sha256>::new(Some(nonce.as_bytes()), shared.raw_secret_bytes());
    let mut okm = [0u8; 32];
    hk.expand(INFO, &mut okm)
        .map_err(|_| anyhow!("키를 만들지 못했어요(HKDF)"))?;
    let aes = Aes256Gcm::new_from_slice(&okm).map_err(|_| anyhow!("키 길이가 맞지 않아요"))?;
    let iv: [u8; 12] = get("iv")?
        .try_into()
        .map_err(|_| anyhow!("서버 답의 iv 길이가 맞지 않아요"))?;
    let aad = format!("{ts}.{nonce}");
    let plain = aes
        .decrypt(
            &Nonce::from(iv),
            Payload {
                msg: &get("ct")?,
                aad: aad.as_bytes(),
            },
        )
        .map_err(|_| anyhow!("키 암호문을 풀지 못했어요(위조 · 손상)"))?;
    serde_json::from_slice(&plain).context("풀린 키가 JSON 이 아니에요")
}

#[derive(Default)]
struct State {
    cache: Option<(Instant, Arc<Tools>)>,
    off_until: Option<Instant>,
}

/// 계정 하나의 금고 — 5분 동안은 받은 것을 다시 쓰고, 못 받으면 1분(예전 서버면 1시간) 쉰다
#[derive(Default)]
pub struct Vault {
    st: Mutex<State>,
}

impl Vault {
    pub async fn keys(&self, pes: &Pes) -> Option<Arc<Tools>> {
        let mut st = self.st.lock().await;
        if let Some((at, t)) = &st.cache
            && at.elapsed() < Duration::from_secs(300)
        {
            // clone: Arc — 실행마다 같은 키 묶음을 함께 쓴다(키 글자는 복사하지 않는다)
            return Some(Arc::clone(t));
        }
        if st.off_until.is_some_and(|u| Instant::now() < u) {
            return st.cache.as_ref().map(|(_, t)| Arc::clone(t));
        }
        match fetch(pes).await {
            Ok(Some(t)) => {
                let t = Arc::new(t);
                st.cache = Some((Instant::now(), Arc::clone(&t)));
                Some(t)
            }
            Ok(None) => {
                st.off_until = Some(Instant::now() + Duration::from_secs(3600));
                None
            }
            Err(e) => {
                line(&format!(
                    "[{}] 조사 도구 키를 받지 못했어요 — {e:#} (이 컴퓨터 CLI 의 키로 해요)",
                    pes.account.id
                ));
                st.off_until = Some(Instant::now() + Duration::from_secs(60));
                None
            }
        }
    }
}

/// 로컬 중계가 센 키별 호출 수를 PES 「도구」 창 사용량에 더한다(POST /mcp/tool-usage, 기기 키 서명). 실패해도 일에는 지장 없다
pub async fn report(pes: &Pes, usage: &Map<String, Value>) {
    {
        if usage.is_empty() {
            return;
        }
        let u = Value::Object(usage.to_owned()).to_string();
        let ts = now_ms();
        let nonce = URL_SAFE_NO_PAD.encode(rand::random::<[u8; 24]>());
        let sig = pes.sign(&format!("pes-tool-usage\n{ts}\n{nonce}\n{u}"));
        match pes
            .post_bound(
                "/mcp/tool-usage",
                &json!({ "ts": ts, "nonce": nonce, "u": u, "sig": sig }),
            )
            .await
        {
            Ok((200, _)) => {}
            Ok((s, j)) => line(&format!(
                "[{}] 조사 도구 사용량을 올리지 못했어요 — {}",
                pes.account.id,
                j.get("error")
                    .and_then(Value::as_str)
                    .map_or_else(|| format!("HTTP {s}"), str::to_string)
            )),
            Err(e) => line(&format!(
                "[{}] 조사 도구 사용량을 올리지 못했어요 — {e:#}",
                pes.account.id
            )),
        }
    }
}

/// 한 번 받기 — Ok(None): 서버에 길이 없다(예전 서버)
async fn fetch(pes: &Pes) -> Result<Option<Tools>> {
    let eph = EphemeralSecret::random(&mut rand::rngs::OsRng);
    // WebCrypto exportKey('raw') 와 같은 꼴(압축 안 한 65바이트)
    let epk = STANDARD.encode(eph.public_key().to_encoded_point(false).as_bytes());
    let nonce = URL_SAFE_NO_PAD.encode(rand::random::<[u8; 24]>());
    let ts = now_ms();
    let sig = pes.sign(&format!("pes-tool-keys\n{ts}\n{nonce}\n{epk}"));
    let (status, j) = pes
        .post_bound(
            "/mcp/tool-keys",
            &json!({ "ts": ts, "nonce": nonce, "epk": epk, "sig": sig }),
        )
        .await?;
    if status == 404 || status == 405 {
        return Ok(None);
    }
    if status != 200 || j.get("ct").is_none() {
        bail!(
            "{}",
            j.get("error")
                .and_then(Value::as_str)
                .map_or_else(|| format!("HTTP {status}"), str::to_string)
        );
    }
    Ok(Some(parse_tools(&open_sealed(&eph, &nonce, ts, &j)?)))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 서버 쪽(PES)이 하는 암호화를 흉내 내 브리지가 푼다
    #[test]
    fn sealed_keys_roundtrip_and_tamper() -> Result<()> {
        let eph = EphemeralSecret::random(&mut rand::rngs::OsRng);
        let epk = PublicKey::from_sec1_bytes(&eph.public_key().to_sec1_bytes())
            .map_err(|_| anyhow!("pk"))?;
        let srv = EphemeralSecret::random(&mut rand::rngs::OsRng);
        let shared = srv.diffie_hellman(&epk);
        let nonce = "nonce-abc";
        let ts = 1_700_000_000_000i64;
        let hk = Hkdf::<Sha256>::new(Some(nonce.as_bytes()), shared.raw_secret_bytes());
        let mut okm = [0u8; 32];
        hk.expand(INFO, &mut okm).map_err(|_| anyhow!("hkdf"))?;
        let aes = Aes256Gcm::new_from_slice(&okm).map_err(|_| anyhow!("aes"))?;
        let iv: [u8; 12] = rand::random();
        let plain = json!({ "tools": { "kosis": { "keys": [{ "id": 11, "key": "KOSISKEY-123456" }] }, "sgis": { "keys": [{ "id": 3, "key": "SID", "secret": "SSEC" }] }, "vworld": { "keys": [], "extra": "pes.example" } } }).to_string();
        let aad = format!("{ts}.{nonce}");
        let ct = aes
            .encrypt(
                &Nonce::from(iv),
                Payload {
                    msg: plain.as_bytes(),
                    aad: aad.as_bytes(),
                },
            )
            .map_err(|_| anyhow!("enc"))?;
        let resp = json!({ "spk": STANDARD.encode(srv.public_key().to_sec1_bytes()), "iv": STANDARD.encode(iv), "ct": STANDARD.encode(&ct) });
        let tools = parse_tools(&open_sealed(&eph, nonce, ts, &resp)?);
        let k = tools
            .get("kosis")
            .and_then(|p| p.keys.first())
            .ok_or_else(|| anyhow!("kosis"))?;
        assert_eq!((k.key.as_str(), &k.id), ("KOSISKEY-123456", &json!(11)));
        assert_eq!(
            tools
                .get("sgis")
                .and_then(|p| p.keys.first())
                .and_then(|k| k.secret.as_deref()),
            Some("SSEC")
        );
        assert_eq!(
            tools
                .get("vworld")
                .map(|p| (p.keys.len(), p.extra.as_str())),
            Some((0, "pes.example"))
        );
        // 다른 ts(AAD) · 고친 암호문은 풀리지 않는다
        assert!(open_sealed(&eph, nonce, ts + 1, &resp).is_err());
        let mut bad = ct;
        if let Some(b) = bad.first_mut() {
            *b ^= 1;
        }
        let resp2 = json!({ "spk": resp["spk"], "iv": resp["iv"], "ct": STANDARD.encode(&bad) });
        assert!(open_sealed(&eph, nonce, ts, &resp2).is_err());
        Ok(())
    }
}
