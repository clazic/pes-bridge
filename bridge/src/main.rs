//! PES 브리지(Rust) — 티켓 22: 계정 하나로 PES 에서 라운드 일을 받아 이 컴퓨터의 AI 로 돌리고,
//! 조사(조사 CLI · 원문 열기 · ego-browser)는 pes_local MCP 도구로 PC 에서 하고 원본을 PES 근거 기록으로 올린다.
//! 여러 계정 · 키 중계 · 채팅 · 다듬기 · 설치는 티켓 23, 업데이터는 티켓 24.
//!
//! 실행: pes-bridge [--account aN] [--once]   · pes-bridge --version · pes-bridge --check · pes-bridge --self-test
//! 업데이터(pes-bridge-update, 티켓 24)와는 로컬 제어 창구(update-core control: health · drain · exit)로 말한다.
mod account;
mod cli;
mod device;
mod engine;
mod events;
mod guard;
mod html;
mod live;
mod local;
mod log;
mod paths;
mod pes;
mod proc;
mod prompt;
mod round;
mod runner;
mod time;

use anyhow::{Context, Result};
use log::line;
use serde_json::json;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

fn arg(name: &str) -> Option<String> {
    let mut it = std::env::args().skip_while(|a| a != name);
    it.next()?;
    it.next()
}

fn flag(name: &str) -> bool {
    std::env::args().any(|a| a == name)
}

async fn check() -> ExitCode {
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
    ExitCode::SUCCESS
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
    if flag("--check") {
        return Ok(check().await);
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
    let acc = account::pick(&paths, arg("--account").as_deref())?;
    line(&format!(
        "PES 브리지(Rust {}) — 계정 {} · {base}",
        pes::VERSION,
        acc.id
    ));
    let pes = Arc::new(pes::Pes::new(base, acc)?);
    // clone: Arc — pes_local 서버와 라운드가 같은 PES 연결을 함께 쓴다
    // clone: 경로 — pes_local 서버는 따로 도는 작업이라 자기 몫의 경로를 갖는다(Paths 는 라운드가 쓴다)
    let local = local::Local::start(
        Arc::clone(&pes),
        paths.docs.join(&pes.account.id),
        paths.home.clone(),
    )
    .await
    .context("pes_local 서버를 열지 못했어요")?;
    let once = flag("--once");
    // 로컬 제어 창구(업데이터가 쉬는지 묻고 끝내라고 한다). 못 열면 알리고 일은 계속한다 — 업데이터는 교체하지 않는다.
    let ctrl = pes_update_core::control::Control::new(pes::VERSION);
    if !once {
        match pes_update_core::layout::Layout::from_env() {
            Some(l) => {
                if let Err(e) = pes_update_core::control::serve(&ctrl, &l).await {
                    line(&format!(
                        "제어 창구를 열지 못했어요 — {e:#} (업데이트는 이 판으로 미뤄져요)"
                    ));
                }
            }
            None => line("설치 폴더를 찾지 못해 제어 창구를 열지 않았어요"),
        }
        ctrl.set_accounts(1);
        // 「준비됨」은 PES 컴퓨터 확인을 통과하고 알림에 붙은 뒤에 알린다(live.rs) — 켜지기만 한 판을 업데이터가 건강하다고 보지 않게.
        // 그 전에는 왜 준비되지 못했는지(blocked · offline) 알린다 — 업데이터가 판 탓인지 PES 탓인지 가린다
    }
    let machine = device::machine_id(&paths.conf).await;
    let engines: Vec<&str> = [
        engine::Engine::Claude,
        engine::Engine::Codex,
        engine::Engine::OpenCode,
    ]
    .iter()
    .filter(|e| e.bin().is_some())
    .map(|e| e.id())
    .collect();
    let info = json!({ "machine": machine, "hostname": std::env::var("HOSTNAME").unwrap_or_default(), "os_user": std::env::var("USER").or_else(|_| std::env::var("USERNAME")).unwrap_or_default(),
        "macs": [], "primary_mac": "", "platform": std::env::consts::OS, "os_version": "", "arch": std::env::consts::ARCH, "bridge_ver": pes::VERSION, "node_ver": "", "engines": engines, "account": pes.account.id });
    let b = round::Bridge {
        pes,
        local,
        paths,
        limits: runner::Limits::from_env(),
    };

    // 이 컴퓨터로 PES 를 써도 되나 — --once 도 이 확인을 거친다. 막혔으면 10분마다, PES 에 닿지 않으면 5초부터 늘려 가며(10분까지) 다시 묻는다(--once 는 끝낸다)
    let mut retry: u32 = 0;
    loop {
        let wait = match b.pes.computer(&info).await {
            Ok((true, _, _)) => break,
            Ok((false, why, _)) => {
                ctrl.set_state(pes_update_core::control::RunState::Blocked);
                line(&format!(
                    "이 컴퓨터는 지금 PES 를 쓸 수 없어요 — {why} (10분마다 다시 확인해요)"
                ));
                Duration::from_secs(600)
            }
            Err(e) => {
                // 교체 순간 PES 가 잠깐 끊긴 것이면 곧 다시 붙게 — 10분을 기다리지 않는다
                ctrl.set_state(pes_update_core::control::RunState::Offline);
                let w = Duration::from_secs(600.min(5u64 << retry.min(7)));
                retry += 1;
                line(&format!(
                    "컴퓨터 확인 오류 — {e:#} ({}초 뒤 다시)",
                    w.as_secs()
                ));
                w
            }
        };
        if once {
            return Ok(ExitCode::from(2));
        }
        // 기다리는 동안에도 업데이터가 끝내라고 하면 끝낸다(새 판이 다시 묻는다)
        tokio::select! {
            () = tokio::time::sleep(wait) => {}
            () = ctrl.exit_requested() => {
                line("업데이터가 끝내라고 해서 끝내요(새 판으로 바꾸는 중)");
                return Ok(ExitCode::SUCCESS);
            }
        }
    }
    if once {
        // 알림 없이 한 번만 밀린 일을 보고 끝낸다(시험 · 손으로 돌릴 때)
        return Ok(match round::handle(&b, "한 번 확인").await {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                line(&format!("오류 — {e:#}"));
                ExitCode::from(1)
            }
        });
    }
    let (tx, mut rx) = tokio::sync::mpsc::channel::<String>(64);
    // clone: Arc — 알림 작업과 라운드 작업이 같은 PES 연결을 함께 쓴다
    let pes2 = Arc::clone(&b.pes);
    // clone: Arc — 알림 작업이 붙음 · 끊김을 제어 창구 상태에 적는다
    let ctrl2 = Arc::clone(&ctrl);
    tokio::spawn(async move { live::run(&pes2, &machine, tx, &ctrl2).await });
    // 라운드는 한 번에 하나 — 알림이 몰리면 2초 모아 한 번 확인한다. 실패해도 다음 알림을 받는다
    // drain 중이면 일을 시작하지 않고 미뤄 둔다(풀리면 5초 안에 확인, 새 판으로 바뀌면 새 판이 붙을 때 밀린 일을 본다)
    let mut missed: Option<String> = None;
    let mut tick = tokio::time::interval(Duration::from_secs(5));
    loop {
        let why = tokio::select! {
            m = rx.recv() => match m {
                Some(w) => w,
                None => break,
            },
            () = ctrl.exit_requested() => {
                line("업데이터가 끝내라고 해서 끝내요(새 판으로 바꾸는 중)");
                return Ok(ExitCode::SUCCESS);
            }
            _ = tick.tick() => match missed.take() {
                Some(w) => w,
                None => continue,
            },
        };
        tokio::time::sleep(Duration::from_secs(2)).await;
        while rx.try_recv().is_ok() {}
        let Some(_busy) = ctrl.work() else {
            line("업데이트 대기(drain) 중 — 일 확인을 미뤄요");
            missed = Some(why);
            continue;
        };
        if let Err(e) = round::handle(&b, &why).await {
            line(&format!(
                "[{}] 라운드 일 확인 오류 — {e:#}",
                b.pes.account.id
            ));
        }
    }
    Ok(ExitCode::SUCCESS)
}

#[tokio::main]
async fn main() -> ExitCode {
    let code = match real_main().await {
        Ok(c) => c,
        Err(e) => {
            line(&format!("PES 브리지를 시작하지 못했어요 — {e:#}"));
            ExitCode::from(1)
        }
    };
    // 끝날 때 자기 제어 창구 기록(run/control.json)을 지운다 — 업데이터가 죽은 창구를 묻거나 다시 쓰인 pid 를 끄지 않게
    if let Some(l) = pes_update_core::layout::Layout::from_env()
        && let Err(e) = pes_update_core::control::remove_info(&l)
    {
        line(&format!(
            "제어 창구 기록(run/control.json)을 지우지 못했어요 — {e}"
        ));
    }
    code
}
