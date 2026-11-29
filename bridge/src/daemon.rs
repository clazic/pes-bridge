//! 상시 실행(티켓 23) — 한 컴퓨터에 붙은 PES 계정 여러 개를 함께 돌린다(Node 브리지 sync · Account 를 옮겼다).
//! - 켤 때 · 30초마다 계정 폴더를 보고 새 계정은 붙이고, 지운 계정은 뗀다(그 계정의 알림 · 일을 모두 멈춘다).
//! - PES 는 한 사람의 외부 AI 연결을 하나만 둔다(새로 「허용」하면 그 사람의 예전 토큰이 끊긴다). 같은 사람(PES 사용자 번호)의
//!   폴더가 둘이면 살아 있는 토큰 쪽을 쓰고, 끊긴 쪽 폴더는 지운다. 같은 사람은 한 번만 붙는다.
//! - 계정마다 갈래 셋(라운드 · 채팅 · 다듬기)이 따로 돈다. 갈래 안에서는 한 번에 하나.
use crate::account::{self, Account};
use crate::engine::{Engine, Kind};
use crate::live::{self, Work};
use crate::local::Local;
use crate::log::line;
use crate::paths::Paths;
use crate::pes::{self, Pes};
use crate::ready::Ready;
use crate::relay::Relay;
use crate::round::{self, Bridge};
use crate::runner::Limits;
use crate::updater::Updater;
use crate::vault::Vault;
use anyhow::{Context, Result};
use pes_update_core::control::{Busy, Control, RunState};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc;
use tokio::task::{JoinHandle, JoinSet};

/// 계정들이 함께 쓰는 것
pub struct Shared {
    pub base: String,
    pub paths: Arc<Paths>,
    pub relay: Arc<Relay>,
    pub http: reqwest::Client,
    pub machine: String,
    /// 컴퓨터 이름 · OS 판 · MAC(켤 때 한 번 읽음)
    pub host: crate::device::HostFacts,
    /// 업데이터(티켓 24)와 말하는 제어 창구 상태 — 계정 여럿의 준비됨 · 알림 붙음을 모으고,
    /// 도는 일 수(라운드 · 채팅 · 다듬기, 모든 계정)로 「쉬는 중」을 알리며 drain 중이면 새 일을 시작하지 않는다
    pub ready: Arc<Ready>,
    /// 판이 낮을 때 업데이터에 「지금 확인」 부탁(컴퓨터에 하나 — 계정마다 따로 부르지 않게)
    pub updater: Arc<Updater>,
    /// 이 컴퓨터의 모델 목록(POST /mcp/models) — 계정들이 함께 쓴다(50분 동안 다시 읽지 않는다)
    pub models: Arc<crate::models::Cache>,
}

/// 일을 시작할 「바쁨」 표 — 업데이터가 drain(교체 준비) 중이면 풀릴 때까지 5초마다 다시 본다(일은 버리지 않고 미룬다).
/// 새 판으로 바뀌면 이 프로세스는 끝나고, 새 판이 알림에 붙을 때 밀린 일을 다시 본다
async fn ticket(ctrl: &Arc<Control>, account: &str, lane: &str) -> Busy {
    let mut said = false;
    loop {
        if let Some(b) = ctrl.work() {
            return b;
        }
        if !said {
            line(&format!(
                "[{account}] 업데이트 대기(drain) 중 — {lane} 일을 미뤄요"
            ));
            said = true;
        }
        tokio::time::sleep(Duration::from_secs(5)).await;
    }
}

/// 이 컴퓨터 정보(POST /mcp/computer) — Node 브리지 deviceInfo 와 같은 이름의 칸
pub fn device_info(machine: &str, host: &crate::device::HostFacts, account: &str) -> Value {
    let engines: Vec<&str> = [Engine::Claude, Engine::Codex, Engine::OpenCode]
        .iter()
        .filter(|e| e.bin().is_some())
        .map(|e| e.id())
        .collect();
    let macs: Vec<Value> = host
        .macs
        .iter()
        .map(|(i, m)| json!({ "iface": i, "mac": m }))
        .collect();
    json!({ "machine": machine, "hostname": host.hostname,
        "os_user": std::env::var("USER").or_else(|_| std::env::var("USERNAME")).unwrap_or_default(),
        "macs": macs, "primary_mac": host.primary_mac, "platform": std::env::consts::OS, "os_version": host.os_version, "arch": std::env::consts::ARCH,
        "bridge_ver": pes::VERSION, "node_ver": "", "engines": engines, "account": account })
}

/// 컴퓨터 확인 결과
#[derive(Debug, PartialEq, Eq)]
pub enum Allowed {
    Yes,
    /// once 인데 허용되지 않았다
    No,
    /// 기다리는 동안 업데이터가 끝내라고 했다(새 판으로 바꾸는 중)
    Exit,
}

/// 이 컴퓨터로 PES 를 써도 될 때까지. 막혔으면 10분마다, PES 에 닿지 않으면 5초부터 두 배씩(10분까지) 다시 묻는다.
/// 그동안 업데이터에 왜 준비되지 못했는지(blocked · offline) 알리고, 업데이터가 끝내라고 하면 기다림을 멈춘다. once 면 한 번만 묻는다
pub async fn wait_allowed(
    pes: &Pes,
    info: &Value,
    once: bool,
    updater: &Updater,
    ready: &Ready,
) -> Allowed {
    let mut said = String::new();
    let mut retry: u32 = 0;
    loop {
        let wait = match pes.computer(info).await {
            Ok((true, _, _)) => {
                if !said.is_empty() {
                    line(&format!(
                        "[{}] 이 컴퓨터가 허용됐어요 — 붙어요",
                        pes.account.id
                    ));
                }
                return Allowed::Yes;
            }
            Ok((false, why, required)) => {
                // 판이 낮아 거절(update_required)이면 outdated — 사람이 막은 blocked 와 다르다(업데이터가 더 새 판을 찾는다)
                ready.not_ready(
                    &pes.account.id,
                    if required.is_some() {
                        RunState::Outdated
                    } else {
                        RunState::Blocked
                    },
                );
                retry = 0;
                if let Some(r) = &required {
                    // 판이 낮다 — 안내 · 업데이터 부탁(같은 최소 판은 30분에 한 번)
                    updater.report(pes, r).await;
                }
                if said != why {
                    line(&format!(
                        "[{}] 이 컴퓨터는 지금 PES 를 쓸 수 없어요 — {why} (10분마다 다시 확인해요)",
                        pes.account.id
                    ));
                }
                said = why;
                Duration::from_secs(600)
            }
            Err(e) => {
                // 교체 순간 PES 가 잠깐 끊긴 것이면 곧 다시 붙게 — 10분을 기다리지 않는다
                ready.not_ready(&pes.account.id, RunState::Offline);
                let w = Duration::from_secs(600.min(5u64 << retry.min(7)));
                retry += 1;
                line(&format!(
                    "[{}] 컴퓨터 확인 오류 — {e:#} ({}초 뒤 다시)",
                    pes.account.id,
                    w.as_secs()
                ));
                said = "오류".to_string();
                w
            }
        };
        if once {
            return Allowed::No;
        }
        tokio::select! {
            () = tokio::time::sleep(wait) => {}
            () = ready.ctrl().exit_requested() => return Allowed::Exit,
        }
    }
}

/// 계정 하나의 일꾼을 만든다
pub async fn bridge_for(
    base: &str,
    paths: &Arc<Paths>,
    relay: &Arc<Relay>,
    updater: &Arc<Updater>,
    acc: Account,
) -> Result<Arc<Bridge>> {
    let pes = Arc::new(Pes::new(base.to_string(), acc)?);
    // clone: Arc — pes_local 서버와 라운드가 같은 PES 연결을 함께 쓴다
    // clone: 경로 — pes_local 서버는 따로 도는 작업이라 자기 몫의 홈 경로를 갖는다
    let (local, local_stop) = Local::start(
        Arc::clone(&pes),
        paths.docs.join(&pes.account.id),
        paths.home.clone(),
    )
    .await
    .context("pes_local 서버를 열지 못했어요")?;
    Ok(Arc::new(Bridge {
        pes,
        local,
        // clone: Arc — 계정들이 같은 경로 · 중계를 함께 쓴다
        paths: Arc::clone(paths),
        limits: Limits::from_env(),
        vault: Vault::default(),
        relay: Arc::clone(relay),
        // clone: Arc — 계정들이 같은 업데이터 부탁 간격을 함께 쓴다
        updater: Arc::clone(updater),
        _local_stop: local_stop,
    }))
}

async fn round_lane(
    b: Arc<Bridge>,
    mut rx: mpsc::Receiver<String>,
    chat: mpsc::Sender<String>,
    ctrl: Arc<Control>,
) {
    // 라운드는 한 번에 하나 — 알림이 몰리면 2초 모아 한 번 확인한다. 실패해도 다음 알림을 받는다
    while let Some(why) = rx.recv().await {
        tokio::time::sleep(Duration::from_secs(2)).await;
        while rx.try_recv().is_ok() {}
        {
            let _b = ticket(&ctrl, &b.pes.account.id, "라운드").await;
            if let Err(e) = round::handle(&b, &why).await {
                line(&format!(
                    "[{}] 라운드 일 확인 오류 — {e:#}",
                    b.pes.account.id
                ));
            }
        }
        // 라운드 중에 놓친 채팅이 있으면
        let _ = chat.try_send("라운드 일 끝".to_string());
    }
}

/// 채팅: 바로 답한다. 답하지 못하고 남은 물음(서버 오류 등)은 30초 · 1분 · 2분 뒤 다시(새 알림이 없어도 놓치지 않게)
async fn chat_lane(
    b: Arc<Bridge>,
    mut rx: mpsc::Receiver<String>,
    me: mpsc::Sender<String>,
    ctrl: Arc<Control>,
) {
    let mut tries: u32 = 0;
    while let Some(why) = rx.recv().await {
        while rx.try_recv().is_ok() {}
        let left = {
            let _b = ticket(&ctrl, &b.pes.account.id, "채팅").await;
            match crate::task::handle(&b, Kind::Chat, &why).await {
                Ok(n) => n,
                Err(e) => {
                    line(&format!("[{}] 채팅 오류 — {e:#}", b.pes.account.id));
                    0
                }
            }
        };
        if left == 0 {
            tries = 0;
            continue;
        }
        if tries >= 3 {
            line(&format!(
                "[{}] 채팅 물음 {left}개가 남았어요 — 다음 알림 때 다시 해요",
                b.pes.account.id
            ));
            tries = 0;
            continue;
        }
        let wait = 30u64 << tries;
        tries += 1;
        line(&format!(
            "[{}] 채팅 물음 {left}개가 남아 {wait}초 뒤 다시 답해요",
            b.pes.account.id
        ));
        // clone: 보내는 쪽 — 기다렸다가 이 갈래에 다시 넣는 작업이 갖는다
        let tx = me.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_secs(wait)).await;
            let _ = tx.send("남은 채팅 다시".to_string()).await;
        });
    }
}

async fn polish_lane(b: Arc<Bridge>, mut rx: mpsc::Receiver<String>, ctrl: Arc<Control>) {
    while let Some(why) = rx.recv().await {
        while rx.try_recv().is_ok() {}
        let _b = ticket(&ctrl, &b.pes.account.id, "다듬기").await;
        if let Err(e) = crate::task::handle(&b, Kind::Polish, &why).await {
            line(&format!("[{}] 다듬기 오류 — {e:#}", b.pes.account.id));
        }
    }
}

/// 모델 목록 올리기 — 붙을 때(quiet false) · 한 시간마다(quiet true). 한 번에 하나, 실패는 로그만(models.rs)
async fn models_lane(
    b: Arc<Bridge>,
    mut rx: mpsc::Receiver<bool>,
    cache: Arc<crate::models::Cache>,
) {
    let cwd = if b.paths.conf.is_dir() {
        b.paths.conf.as_path()
    } else {
        b.paths.home.as_path()
    };
    while let Some(mut quiet) = rx.recv().await {
        // 몰린 것은 한 번으로 — 하나라도 붙음이면 결과를 알린다
        while let Ok(q) = rx.try_recv() {
            quiet &= q;
        }
        crate::models::upload(&b.pes, &cache, &b.paths.home, cwd, quiet).await;
    }
}

/// 계정 하나 — 컴퓨터 확인 → 알림 연결 → 갈래 셋. 이 작업을 멈추면(계정 떼기) 안의 작업도 모두 멈춘다(JoinSet)
async fn account_main(sh: Arc<Shared>, acc: Account) {
    let id = acc.id.to_string();
    // clone: Arc — 계정 작업이 끝난 뒤에도 준비 상태에 까닭을 적는다
    let ready = Arc::clone(&sh.ready);
    if let Err(e) = account_inner(sh, acc).await {
        // 일꾼을 만들지 못했다 — 알리지 않으면 다른 계정의 막힘이 이것을 숨긴다(degraded, 판 탓일 수 있다)
        ready.not_ready(&id, RunState::Degraded);
        line(&format!("[{id}] 계정을 돌리지 못했어요 — {e:#}"));
    }
}

async fn account_inner(sh: Arc<Shared>, acc: Account) -> Result<()> {
    let b = bridge_for(&sh.base, &sh.paths, &sh.relay, &sh.updater, acc).await?;
    let info = device_info(&sh.machine, &sh.host, &b.pes.account.id);
    if wait_allowed(&b.pes, &info, false, &sh.updater, &sh.ready).await != Allowed::Yes {
        // 업데이터가 끝내라고 했다 — 상시 실행(run)이 프로세스를 끝낸다
        return Ok(());
    }
    let mut set = JoinSet::new();
    let (tx, mut rx) = mpsc::channel::<Work>(64);
    let (rtx, rrx) = mpsc::channel::<String>(64);
    let (ctx, crx) = mpsc::channel::<String>(64);
    let (ptx, prx) = mpsc::channel::<String>(64);
    let (mtx, mrx) = mpsc::channel::<bool>(8);
    // clone: Arc — 모델 목록 갈래가 일꾼 · 컴퓨터에 하나인 목록을 함께 쓴다
    set.spawn(models_lane(Arc::clone(&b), mrx, Arc::clone(&sh.models)));
    // 한 시간마다 조용히 다시 올린다(붙어 있지 않아도 — Node modelTick 과 같다)
    // clone: 보내는 쪽 — 시계 작업이 자기 몫으로 갖는다
    let hourly = mtx.clone();
    set.spawn(async move {
        let mut t = tokio::time::interval(crate::models::EVERY);
        t.tick().await;
        loop {
            t.tick().await;
            if hourly.send(true).await.is_err() {
                return;
            }
        }
    });
    // clone: Arc · 보내는 쪽 — 갈래마다 같은 일꾼 · 셈을 함께 쓴다
    set.spawn(round_lane(
        Arc::clone(&b),
        rrx,
        ctx.clone(),
        Arc::clone(sh.ready.ctrl()),
    ));
    set.spawn(chat_lane(
        Arc::clone(&b),
        crx,
        ctx.clone(),
        Arc::clone(sh.ready.ctrl()),
    ));
    set.spawn(polish_lane(
        Arc::clone(&b),
        prx,
        Arc::clone(sh.ready.ctrl()),
    ));
    // clone: Arc — 알림 작업이 일꾼과 같은 PES 연결을 함께 쓴다(작업이 'static 이라 빌릴 수 없다)
    let pes = Arc::clone(&b.pes);
    // clone: 기기 ID 글 — 알림 작업이 자기 몫으로 갖는다
    let machine = sh.machine.clone();
    // clone: Arc — 알림 작업이 컴퓨터에 하나인 업데이터 부탁 간격을 함께 쓴다
    let updater = Arc::clone(&sh.updater);
    // clone: Arc — 알림 작업이 붙음 · 끊김을 컴퓨터에 하나인 제어 창구 상태에 적는다
    let ready = Arc::clone(&sh.ready);
    set.spawn(async move { live::run(&pes, &machine, &updater, tx, &ready).await });
    while let Some(w) = rx.recv().await {
        // 갈래가 밀려 가득 찼으면(64) 이번 알림은 버린다 — 이미 확인이 줄에 있다
        let _ = match w {
            Work::Round(s) => rtx.try_send(s).map_err(|_| ()),
            Work::Chat(s) => ctx.try_send(s).map_err(|_| ()),
            Work::Polish(s) => ptx.try_send(s).map_err(|_| ()),
            Work::Models => mtx.try_send(false).map_err(|_| ()),
        };
    }
    Ok(())
}

struct Live {
    uid: Value,
    handle: JoinHandle<()>,
}

/// 이 계정 키가 누구인지 PES 에 물은 결과
enum Who {
    Me(Value),
    /// PES 가 이 연결을 받지 않는다(/mcp/me 401 · 토큰 갱신 거절) — 확실히 끊겼다
    Dead,
    /// 답을 받지 못했다(닿지 않음 · 5xx · 읽지 못함) — 끊겼는지 모른다
    Unsure(String),
}

async fn who_is(sh: &Shared, acc: &Account) -> Who {
    let key = match acc.key(&sh.http, &sh.base).await {
        Ok(k) => k,
        Err(e) if e.downcast_ref::<account::Rejected>().is_some() => return Who::Dead,
        Err(e) => return Who::Unsure(format!("{e:#}")),
    };
    match account::ask_me(&sh.http, &sh.base, &key).await {
        account::Me::Ok(me) => Who::Me(me),
        account::Me::Rejected => Who::Dead,
        account::Me::Unreachable(why) => Who::Unsure(why),
    }
}

/// 계정 폴더를 보고 붙이고 · 떼고 · 같은 사람을 하나로
async fn sync(sh: &Arc<Shared>, live: &mut HashMap<String, Live>, warned: &mut HashSet<String>) {
    let ids = account::ids(&sh.paths);
    live.retain(|id, l| {
        if !ids.contains(id) {
            l.handle.abort();
            account::forget(&sh.paths.accounts.join(id));
            sh.ready.forget(id);
            line(&format!("[{id}] 계정을 뺐어요"));
            return false;
        }
        // 계정 작업이 멈췄으면(일꾼을 만들지 못함 등) 표에서 빼 — 아래에서 다시 띄운다
        if l.handle.is_finished() {
            line(&format!("[{id}] 계정 작업이 멈춰 있어 다시 띄워요"));
            return false;
        }
        true
    });
    for id in &ids {
        if live.contains_key(id) {
            continue;
        }
        let acc = account::open(&sh.paths, id);
        let me = match who_is(sh, &acc).await {
            Who::Me(m) => m,
            Who::Unsure(why) => {
                // PES 가 답하지 못했다(닿지 않음 · 5xx) — 끊긴 것인지 모르니 아무것도 지우지 않고 30초 뒤 다시 본다
                sh.ready.not_ready(id, RunState::Offline);
                if warned.insert(format!("?{id}")) {
                    line(&format!(
                        "[{id}] PES 에 이 연결을 확인하지 못했어요({why}) — 30초마다 다시 확인해요"
                    ));
                }
                continue;
            }
            Who::Dead => {
                warned.remove(&format!("?{id}"));
                // PES 가 이 연결을 받지 않는다(401 · 갱신 거절) — 같은 사람이 다른 폴더로 다시 붙었으면 이 폴더는 지운다(아니면 다시 붙이라고 한 번 알린다)
                let old = account::saved_me(&acc.dir);
                let twin = old.as_ref().is_some_and(|(uid, _)| {
                    ids.iter().any(|x| {
                        x != id
                            && account::saved_me(&sh.paths.accounts.join(x))
                                .is_some_and(|(u, _)| &u == uid)
                    })
                });
                let who = old.as_ref().map_or(id.as_str(), |(_, e)| e.as_str());
                if twin {
                    sh.ready.forget(id);
                    account::forget(&acc.dir);
                    match std::fs::remove_dir_all(&acc.dir) {
                        Ok(()) => line(&format!(
                            "[{who}] 끊긴 예전 연결({id})을 지웠어요 — 같은 계정의 새 연결을 써요"
                        )),
                        Err(e) => line(&format!(
                            "[{who}] 끊긴 예전 연결({id})을 지우지 못했어요: {e}"
                        )),
                    }
                } else {
                    // 일할 수 없는 키 — 판 탓이 아니다(unlinked)
                    sh.ready.not_ready(id, RunState::Unlinked);
                    if warned.insert(id.to_string()) {
                        line(&format!(
                            "[{who}] 연결이 끊겼어요 — 다시 붙이려면: pes-bridge --add (그 계정으로 「허용」)"
                        ));
                    }
                }
                continue;
            }
        };
        warned.remove(id);
        warned.remove(&format!("?{id}"));
        if let Err(e) = account::save_me(&acc.dir, &me) {
            line(&format!(
                "[{id}] 누구인지(me.json)를 저장하지 못했어요: {e:#}"
            ));
        }
        let uid = me.get("id").map_or(Value::Null, |v| v.to_owned());
        let email = me.get("email").and_then(Value::as_str).unwrap_or(id);
        let dup = live
            .iter()
            .find(|(_, l)| l.uid == uid)
            .map(|(d, _)| d.to_string());
        if let Some(dup) = dup {
            // 같은 사람이 이미 붙어 있다 — 그쪽 토큰이 살아 있으면 이 폴더를 건너뛰고(30초 뒤 다시 본다), 끊겼으면 이 폴더로 바꾼다
            // PES 가 그쪽 연결을 확실히 받지 않을 때(401 · 갱신 거절 · 다른 사람)만 바꾼다 — 답하지 못했으면 그대로 둔다
            let dacc = account::open(&sh.paths, &dup);
            let alive = match who_is(sh, &dacc).await {
                Who::Me(m) => m.get("id") == Some(&uid),
                Who::Unsure(_) => true,
                Who::Dead => false,
            };
            if alive {
                continue;
            }
            if let Some(l) = live.remove(&dup) {
                l.handle.abort();
            }
            sh.ready.forget(&dup);
            account::forget(&dacc.dir);
            if let Err(e) = std::fs::remove_dir_all(&dacc.dir) {
                line(&format!(
                    "[{email}] 끊긴 연결({dup}) 폴더를 지우지 못했어요: {e}"
                ));
            }
            line(&format!(
                "[{email}] 끊긴 연결({dup})을 새 연결({id})로 바꿨어요"
            ));
        }
        line(&format!("[{id}] 계정 {email} 을(를) 붙여요"));
        // clone: Arc — 계정 작업이 함께 쓰는 것을 갖는다
        let handle = tokio::spawn(account_main(Arc::clone(sh), acc));
        live.insert(id.to_string(), Live { uid, handle });
    }
    sh.ready.set_accounts(live.len());
}

/// 상시 실행 — 계정이 하나도 없으면 처음처럼 브라우저 「허용」으로 첫 계정을 붙인다
pub async fn run(sh: Arc<Shared>) -> Result<()> {
    if let Err(e) = account::migrate(&sh.paths) {
        line(&format!("예전 연결 토큰을 옮기지 못했어요 — {e:#}"));
    }
    if account::ids(&sh.paths).is_empty() {
        // 붙은 계정이 없다 — 「허용」을 기다리는 동안 업데이터에 「계정 없음」(판 탓 아님)
        sh.ready.set_accounts(0);
        let dir = sh.paths.accounts.join("a1");
        if let Err(e) = crate::oauth::login(&sh.http, &sh.base, &dir, true).await {
            line(&format!(
                "로그인 연결 실패 — {e:#} (pes-bridge --add 로 붙이면 30초 안에 붙어요)"
            ));
        }
    }
    let mut live: HashMap<String, Live> = HashMap::new();
    let mut warned: HashSet<String> = HashSet::new();
    loop {
        sync(&sh, &mut live, &mut warned).await;
        // 기다리는 동안 업데이터가 끝내라고 하면(drain 뒤 exit — 도는 일이 없을 때만 온다) 끝낸다. 계정 작업은 프로세스와 함께 멈춘다
        tokio::select! {
            () = tokio::time::sleep(Duration::from_secs(30)) => {}
            () = sh.ready.ctrl().exit_requested() => {
                line("업데이터가 끝내라고 해서 끝내요(새 판으로 바꾸는 중)");
                return Ok(());
            }
        }
    }
}
