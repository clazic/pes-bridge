//! pes-bridge-update — PES 브리지 업데이터(티켓 24). 30분마다(로그인 때도) 한 번 돌고 끝난다.
//!
//! 실행: pes-bridge-update [check] [--now] · apply · --version · --build-info · --self-test
//! - check: 새 판 확인 → 서명 확인 → 받기 → 브리지가 쉬면 교체 → 건강 확인, 아니면 되돌리기
//! - apply: 받아 둔 새 판을 지금 바꿔 본다(브리지가 쉬게 되면 부른다). check --now 와 같다
//! - PES_BRIDGE_NO_UPDATE=1 이면 하지 않는다(개발용)
//!
//! 업데이터는 PES 토큰을 갖지 않는다. 결과는 state/update.json 의 events 에 남기고 브리지가 PES 로 올린다.
mod flow;
mod service;

use pes_update_core::log::Log;
use std::process::ExitCode;
use std::time::Duration;

fn flag(name: &str) -> bool {
    std::env::args().any(|a| a == name)
}

fn self_test() -> ExitCode {
    let cfg = match flow::Cfg::from_env() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("자체 시험 실패 — {e}");
            return ExitCode::from(1);
        }
    };
    if let Err(e) = pes_update_core::trust::Trust::for_build() {
        eprintln!("자체 시험 실패 — {e}");
        return ExitCode::from(1);
    }
    if let Err(e) = pes_update_core::fetch::Fetcher::new(&cfg.url) {
        eprintln!("자체 시험 실패 — {e}");
        return ExitCode::from(1);
    }
    println!("ok {}", pes_update_core::trust::build_info());
    ExitCode::SUCCESS
}

#[tokio::main]
async fn main() -> ExitCode {
    if flag("--version") {
        println!("{}", flow::VERSION);
        return ExitCode::SUCCESS;
    }
    if flag("--build-info") {
        println!(
            "pes-bridge-update {} {} platform={}",
            flow::VERSION,
            pes_update_core::trust::build_info(),
            pes_update_core::manifest::platform_key()
        );
        return ExitCode::SUCCESS;
    }
    if flag("--self-test") {
        return self_test();
    }
    let cfg = match flow::Cfg::from_env() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("pes-bridge-update 를 시작하지 못했어요 — {e}");
            return ExitCode::from(1);
        }
    };
    let log = Log::new(cfg.layout.log_file());
    if std::env::var("PES_BRIDGE_NO_UPDATE").as_deref() == Ok("1") {
        log.write("check", "skip", None, None, None, "PES_BRIDGE_NO_UPDATE=1 — 업데이트를 하지 않아요. 판이 낮아지면 PES 가 일을 주지 않을 수 있어요", 0);
        return ExitCode::SUCCESS;
    }
    let mut now = flag("--now") || std::env::args().nth(1).as_deref() == Some("apply");
    // 브리지가 「지금 확인」 표시(run/check-now)를 썼으면 흩기 없이 바로 확인하고 지운다(ticket-23 의 update_required 「지금 확인」).
    // 먼저 지운다 — 확인하는 동안 브리지가 다시 쓰면 다음 실행이 또 바로 확인한다
    let mark = cfg.layout.check_now();
    if mark.exists() {
        now = true;
        let d = match std::fs::remove_file(&mark) {
            Ok(()) => "「지금 확인」 표시가 있어 흩기 없이 바로 확인해요".to_string(),
            Err(e) => {
                format!("「지금 확인」 표시가 있어 바로 확인해요(표시를 지우지 못했어요: {e})")
            }
        };
        log.write("check", "ok", None, None, None, &d, 0);
    }
    if !now {
        // 새 판 발표 직후 모든 PC 가 한꺼번에 받지 않게 0~5분 흩는다(설계 4-2)
        let s = rand::random::<u64>() % 300;
        tokio::time::sleep(Duration::from_secs(s)).await;
    }
    let o = flow::run(&cfg, &log).await;
    log.write(
        "done",
        o.result,
        o.reason.map(|r| r.code()),
        None,
        None,
        &o.detail,
        0,
    );
    ExitCode::from(o.exit_code())
}
