//! PES 브리지(Rust) — PES 에서 일을 받아 이 컴퓨터의 AI 로 라운드 · 채팅 답 · 다듬기를 돌리고,
//! 조사(조사 CLI · 원문 열기 · ego-browser)는 pes_local MCP 도구로 PC 에서 하고 원본을 PES 근거 기록으로 올린다(티켓 22).
//! 여러 계정 · 키 중계 · 채팅 · 다듬기 · 설치는 티켓 23, 업데이터는 티켓 24.
//!
//! 실행: pes-bridge                       상시 실행(붙은 계정 모두 — 설치 스크립트가 launchd · 작업 스케줄러에 등록)
//!       pes-bridge --add [--no-open]     계정 더하기(브라우저에서 그 계정으로 「허용」, --no-open 은 주소만 보인다)
//!       pes-bridge --list                붙은 계정과 누구인지
//!       pes-bridge --remove <번호|이메일>  계정 떼기
//!       pes-bridge [--account aN] --once 알림 없이 밀린 일(라운드 · 채팅 · 다듬기)을 한 번 보고 끝낸다
//!       pes-bridge --version · --check · --build-info · --self-test
//! 업데이터(pes-bridge-update, 티켓 24)와는 로컬 제어 창구(update-core control: health · drain · exit)로 말한다.
mod account;
mod cli;
mod daemon;
mod device;
mod engine;
mod events;
mod guard;
mod html;
mod live;
mod local;
mod log;
mod models;
mod oauth;
mod paths;
mod pes;
mod proc;
mod prompt;
mod ready;
mod relay;
mod round;
mod runner;
mod task;
mod time;
mod updater;
mod vault;

use anyhow::{Context, Result};
use log::line;
use serde_json::Value;
use std::process::ExitCode;
use std::sync::Arc;

fn arg(name: &str) -> Option<String> {
    let mut it = std::env::args().skip_while(|a| a != name);
    it.next()?;
    it.next()
}

fn flag(name: &str) -> bool {
    std::env::args().any(|a| a == name)
}

fn http() -> Result<reqwest::Client> {
    reqwest::Client::builder()
        .user_agent(concat!("pes-bridge/", env!("CARGO_PKG_VERSION")))
        .timeout(std::time::Duration::from_secs(60))
        .build()
        .context("HTTP 클라이언트를 만들지 못했어요")
}

async fn check(paths: &paths::Paths) -> ExitCode {
    for e in [
        engine::Engine::Claude,
        engine::Engine::Codex,
        engine::Engine::OpenCode,
    ] {
        match e.bin() {
            None => println!("{}: 없음", e.ko()),
            Some(b) => {
                let s = engine::support(e, &b).await;
                println!(
                    "{}: {} {}{}",
                    e.ko(),
                    b.display(),
                    s.version,
                    if s.ok {
                        " — 라운드 받음".to_string()
                    } else {
                        format!(" — 받지 않음: {}", s.why)
                    }
                );
            }
        }
    }
    for t in [
        "kosis",
        "vworld",
        "sgis",
        "korean-law",
        "kordoc",
        "ego-browser",
    ] {
        println!(
            "{t}: {}",
            paths::which(t).map_or("없음".to_string(), |p| p.display().to_string())
        );
    }
    let ids = account::ids(paths);
    println!(
        "계정 {}개: {}",
        ids.len(),
        if ids.is_empty() {
            "없음".to_string()
        } else {
            ids.join(", ")
        }
    );
    ExitCode::SUCCESS
}

/// --list : 붙은 계정과 누구인지
async fn list(paths: &paths::Paths, base: &str) -> Result<ExitCode> {
    if let Err(e) = account::migrate(paths) {
        line(&format!("예전 연결 토큰을 옮기지 못했어요 — {e:#}"));
    }
    let http = http()?;
    let ids = account::ids(paths);
    if ids.is_empty() {
        println!("붙은 계정이 없어요 — pes-bridge --add");
    }
    for id in ids {
        let a = account::open(paths, &id);
        // 갱신하지 않는다 — 켜져 있는 브리지가 이 토큰으로 AI 를 돌리는 중일 수 있다(갱신하면 PES 가 끊는다)
        let (key, me) = match a.stored_key() {
            Some(k) => {
                let me = account::who(&http, base, &k).await;
                (true, me)
            }
            None => (false, None),
        };
        let shown = match &me {
            Some(m) => m
                .get("email")
                .and_then(Value::as_str)
                .unwrap_or("(이메일 없음)")
                .to_string(),
            None if key => "(누구인지 확인하지 못함)".to_string(),
            None => "(토큰 만료 — 켜져 있는 PES 브리지가 갱신해요. 안 되면 다시 붙여야 해요)"
                .to_string(),
        };
        let blocked = me
            .as_ref()
            .and_then(|m| m.get("blocked"))
            .and_then(Value::as_str)
            .map(|b| format!("  · 막힘: {b}"))
            .unwrap_or_default();
        println!("{id}  {shown}{blocked}");
    }
    Ok(ExitCode::SUCCESS)
}

/// --add : 계정 하나 더 붙이기. PES 는 한 사람의 연결을 하나만 두므로, 이미 붙은 사람을 다시 「허용」하면 예전 폴더를 지우고 새 토큰으로 바꾼다
async fn add(paths: &paths::Paths, base: &str) -> Result<ExitCode> {
    if let Err(e) = account::migrate(paths) {
        line(&format!("예전 연결 토큰을 옮기지 못했어요 — {e:#}"));
    }
    let http = http()?;
    let id = account::next_id(paths);
    let dir = paths.accounts.join(&id);
    if let Err(e) = oauth::login(&http, base, &dir, !flag("--no-open")).await {
        line(&format!("계정을 붙이지 못했어요: {e:#}"));
        if let Err(e) = std::fs::remove_dir_all(&dir)
            && e.kind() != std::io::ErrorKind::NotFound
        {
            line(&format!(
                "만들던 계정 폴더를 지우지 못했어요({}): {e}",
                dir.display()
            ));
        }
        return Ok(ExitCode::from(1));
    }
    // 막 받은 토큰 — 갱신할 일이 없으니 읽기만 한다
    let me = match account::open(paths, &id).stored_key() {
        Some(key) => account::who(&http, base, &key).await,
        None => None,
    };
    let mut same: Vec<String> = Vec::new();
    if let Some(m) = &me {
        account::save_me(&dir, m)?;
        let uid = m.get("id");
        for x in account::ids(paths) {
            if x != id
                && account::saved_me(&paths.accounts.join(&x)).is_some_and(|(u, _)| Some(&u) == uid)
            {
                std::fs::remove_dir_all(paths.accounts.join(&x))
                    .with_context(|| format!("예전 연결({x}) 폴더를 지우지 못했어요"))?;
                same.push(x);
            }
        }
    }
    let email = me
        .as_ref()
        .and_then(|m| m.get("email"))
        .and_then(Value::as_str)
        .unwrap_or_default();
    if same.is_empty() {
        println!(
            "계정 {id}{} 을(를) 붙였어요 — 켜져 있는 PES 브리지가 30초 안에 알림에 붙어요",
            if email.is_empty() {
                String::new()
            } else {
                format!(" ({email})")
            }
        );
    } else {
        println!(
            "{email} 은(는) 이미 {} 로 붙어 있었어요 — 새 연결({id})로 바꿨어요(PES 는 한 사람에 연결 하나). 다른 계정을 붙이려면 그 계정으로 로그인된 브라우저에서 「허용」 하세요(--no-open 으로 주소만 받을 수 있어요)",
            same.join(", ")
        );
    }
    Ok(ExitCode::SUCCESS)
}

/// --remove <번호 또는 이메일> : 계정 떼기(토큰 폴더를 지운다. PES 「연결」의 연결 기록은 PES 화면에서 지운다)
async fn remove(paths: &paths::Paths, base: &str) -> Result<ExitCode> {
    let want = arg("--remove").unwrap_or_default().trim().to_string();
    let ids = account::ids(paths);
    let mut id = ids.iter().find(|x| **x == want).map(|x| x.to_string());
    if id.is_none() && !want.is_empty() {
        // 이메일: 저장해 둔 것 먼저, 없으면 PES 에 묻는다
        id = ids
            .iter()
            .find(|x| account::saved_me(&paths.accounts.join(x)).is_some_and(|(_, e)| e == want))
            .map(|x| x.to_string());
        if id.is_none() {
            let http = http()?;
            for x in &ids {
                if let Some(k) = account::open(paths, x).stored_key()
                    && account::who(&http, base, &k)
                        .await
                        .and_then(|m| m.get("email").and_then(Value::as_str).map(str::to_string))
                        .as_deref()
                        == Some(want.as_str())
                {
                    id = Some(x.to_string());
                    break;
                }
            }
        }
    }
    let Some(id) = id else {
        println!(
            "없는 계정이에요: {} — pes-bridge --list 로 보세요",
            if want.is_empty() {
                "(번호 · 이메일을 적어 주세요)"
            } else {
                want.as_str()
            }
        );
        return Ok(ExitCode::from(1));
    };
    std::fs::remove_dir_all(paths.accounts.join(&id))
        .with_context(|| format!("계정 {id} 폴더를 지우지 못했어요"))?;
    println!("계정 {id} 을(를) 뗐어요 — 켜져 있는 PES 브리지가 30초 안에 연결을 끊어요");
    Ok(ExitCode::SUCCESS)
}

/// --once : 한 계정의 밀린 일(라운드 · 채팅 · 다듬기)을 한 번 보고 끝낸다(시험 · 손으로 돌릴 때)
async fn once(paths: paths::Paths, base: &str) -> Result<ExitCode> {
    if let Err(e) = account::migrate(&paths) {
        line(&format!("예전 연결 토큰을 옮기지 못했어요 — {e:#}"));
    }
    let acc = account::pick(&paths, arg("--account").as_deref())?;
    line(&format!(
        "PES 브리지(Rust {}) — 계정 {} · {base} · 한 번 확인",
        pes::VERSION,
        acc.id
    ));
    let paths = Arc::new(paths);
    let relay = relay::Relay::start()
        .await
        .context("로컬 중계를 열지 못했어요")?;
    let updater = Arc::new(updater::Updater::new());
    let b = daemon::bridge_for(base, &paths, &relay, &updater, acc).await?;
    let machine = device::machine_id(&paths.conf).await;
    let host = device::host_facts().await;
    // 한 번 확인은 제어 창구를 열지 않는다(업데이터가 보는 것은 상시 실행) — 상태는 이 안에서만 쓴다
    let ready = ready::Ready::new(pes_update_core::control::Control::new(pes::VERSION));
    if daemon::wait_allowed(
        &b.pes,
        &daemon::device_info(&machine, &host, &b.pes.account.id),
        true,
        &updater,
        &ready,
    )
    .await
        != daemon::Allowed::Yes
    {
        return Ok(ExitCode::from(2));
    }
    let mut ok = true;
    if let Err(e) = round::handle(&b, "한 번 확인").await {
        line(&format!("오류 — {e:#}"));
        ok = false;
    }
    for k in [engine::Kind::Chat, engine::Kind::Polish] {
        if let Err(e) = task::handle(&b, k, "한 번 확인").await {
            line(&format!("{} 오류 — {e:#}", k.ko()));
            ok = false;
        }
    }
    Ok(if ok {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    })
}

async fn real_main() -> Result<ExitCode> {
    if flag("--version") {
        println!("{}", pes::VERSION);
        return Ok(ExitCode::SUCCESS);
    }
    if flag("--build-info") {
        // 배포 검사(scripts/release-check.sh)가 본다 — 시험 빌드(trust=test)는 내보내지 않는다
        println!(
            "pes-bridge {} {} platform={}",
            pes::VERSION,
            pes_update_core::trust::build_info(),
            pes_update_core::manifest::platform_key()
        );
        return Ok(ExitCode::SUCCESS);
    }
    if flag("--self-test") {
        // 업데이터가 새 판을 미리 띄워 볼 때 — 설정 폴더 · 설치 폴더만 읽는다(네트워크 없음)
        paths::Paths::new()?;
        pes_update_core::layout::Layout::from_env()
            .ok_or_else(|| anyhow::anyhow!("설치 폴더를 찾지 못했어요"))?;
        println!("ok {}", pes::VERSION);
        return Ok(ExitCode::SUCCESS);
    }
    let base = std::env::var("PES_BASE").unwrap_or_else(|_| "https://pes.seliq.kr".to_string());
    let paths = paths::Paths::new()?;
    if flag("--check") {
        return Ok(check(&paths).await);
    }
    if flag("--list") {
        return list(&paths, &base).await;
    }
    if flag("--add") {
        return add(&paths, &base).await;
    }
    if flag("--remove") {
        return remove(&paths, &base).await;
    }
    if flag("--once") {
        return once(paths, &base).await;
    }
    line(&format!("PES 브리지(Rust {}) — {base}", pes::VERSION));
    // 로컬 제어 창구(업데이터가 쉬는지 묻고 끝내라고 한다). 못 열면 알리고 일은 계속한다 — 업데이터는 교체하지 않는다.
    // 「준비됨」은 PES 컴퓨터 확인을 통과하고 알림에 붙은 뒤(live.rs) — 그 전에는 왜 준비되지 못했는지(blocked · offline) 알린다
    let ctrl = pes_update_core::control::Control::new(pes::VERSION);
    let layout = pes_update_core::layout::Layout::from_env();
    let mut served = false;
    match &layout {
        Some(l) => match pes_update_core::control::serve(&ctrl, l).await {
            Ok(_) => served = true,
            Err(e) => line(&format!(
                "제어 창구를 열지 못했어요 — {e:#} (업데이트는 이 판으로 미뤄져요)"
            )),
        },
        None => line("설치 폴더를 찾지 못해 제어 창구를 열지 않았어요"),
    }
    let machine = device::machine_id(&paths.conf).await;
    let sh = Arc::new(daemon::Shared {
        base,
        paths: Arc::new(paths),
        relay: relay::Relay::start()
            .await
            .context("로컬 중계를 열지 못했어요")?,
        http: http()?,
        machine,
        host: device::host_facts().await,
        ready: ready::Ready::new(ctrl),
        updater: Arc::new(updater::Updater::new()),
        models: Arc::new(models::Cache::default()),
    });
    let r = daemon::run(sh).await;
    if served && let Some(l) = &layout {
        drop_control_info(l);
    }
    r?;
    Ok(ExitCode::SUCCESS)
}

/// 끝날 때 자기 제어 창구 기록(run/control.json)을 지운다 — 업데이터가 죽은 창구를 묻거나 다시 쓰인 pid 를 끄지 않게.
/// 다른 프로세스(새로 켜진 판)가 쓴 기록이면 지우지 않는다
fn drop_control_info(l: &pes_update_core::layout::Layout) {
    let mine = pes_update_core::control::read_info(l).is_some_and(|i| i.pid == std::process::id());
    if !mine {
        return;
    }
    if let Err(e) = pes_update_core::control::remove_info(l) {
        line(&format!(
            "제어 창구 기록(run/control.json)을 지우지 못했어요 — {e}"
        ));
    }
}

#[tokio::main]
async fn main() -> ExitCode {
    match real_main().await {
        Ok(c) => c,
        Err(e) => {
            line(&format!("PES 브리지를 시작하지 못했어요 — {e:#}"));
            ExitCode::from(1)
        }
    }
}
