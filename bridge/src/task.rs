//! 채팅 답 · 「한글로 열기」 다듬기(티켓 23) — 라운드와 따로 돈다. Node 브리지 runChats · runPolish 를 옮겼다.
//! 조사를 하지 않으므로 pes_local · 키 중계 · 웹 · 셸 없이 PES 도구만 준다(engine.rs claude_task_args 등).
//! 판 확인(막는 인자)은 라운드와 같게 거친다 — 옛 판 AI 에는 맡기지 않고 까닭을 신호로 알린다.
use crate::engine::{self, Engine, Kind, Spec};
use crate::log::{Event, line};
use crate::paths::write_private;
use crate::round::Bridge;
use crate::runner::{self, Job};
use anyhow::{Context, Result};
use serde_json::{Map, Value, json};
use std::sync::Arc;

fn list_name(kind: Kind) -> &'static str {
    if kind == Kind::Chat {
        "chats"
    } else {
        "polish"
    }
}

/// 남은 일 수(chats 또는 polish)
pub fn count(out: &Value, kind: Kind) -> usize {
    out.get(list_name(kind))
        .and_then(Value::as_array)
        .map_or(0, Vec::len)
}

/// 맡을 AI 별로 묶는다 → [(엔진, slug 들, 건수)]
pub fn group(out: &Value, kind: Kind, def: Engine) -> Vec<(Engine, Vec<String>, usize)> {
    let mut g: Vec<(Engine, Vec<String>, usize)> = Vec::new();
    for x in out
        .get(list_name(kind))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let e = x
            .get("engine")
            .and_then(Value::as_str)
            .and_then(Engine::parse)
            .unwrap_or(def);
        let slug = x.get("slug").and_then(Value::as_str).unwrap_or_default();
        let i = match g.iter().position(|(ge, _, _)| *ge == e) {
            Some(i) => i,
            None => {
                g.push((e, Vec::new(), 0));
                g.len() - 1
            }
        };
        if let Some((_, slugs, n)) = g.get_mut(i) {
            *n += 1;
            if !slug.is_empty() && !slugs.iter().any(|s| s == slug) {
                slugs.push(slug.to_string());
            }
        }
    }
    g
}

/// 밀린 채팅 · 다듬기를 처리한다 → 끝난 뒤 남은 수(채팅 다시 시도에 쓴다)
pub async fn handle(b: &Bridge, kind: Kind, why: &str) -> Result<usize> {
    let out = b.pes.tool("pending_work", json!({})).await?;
    if let Some(r) = crate::updater::Required::from_json(&out) {
        // 판이 낮아 PES 가 일을 주지 않는다 — 안내 · 업데이터 부탁(같은 최소 판은 30분에 한 번)
        b.updater.report(&b.pes, &r).await;
        return Ok(0);
    }
    if count(&out, kind) == 0 {
        return Ok(0);
    }
    let def = b
        .pes
        .me()
        .await
        .ok()
        .and_then(|m| {
            m.get("engine")
                .and_then(Value::as_str)
                .and_then(Engine::parse)
        })
        .unwrap_or(Engine::Claude);
    for (engine, slugs, n) in group(&out, kind, def) {
        if let Err(e) = run_one(b, kind, engine, &slugs, n, why).await {
            line(&format!(
                "[{}] {} 오류 — {e:#}",
                b.pes.account.id,
                kind.ko()
            ));
        }
    }
    let left = b
        .pes
        .tool("pending_work", json!({}))
        .await
        .map(|o| count(&o, kind))
        .unwrap_or(0);
    Ok(left)
}

async fn log_end(
    b: &Bridge,
    kind: Kind,
    engine: Engine,
    slugs: &[String],
    n: usize,
    error: Option<&str>,
) {
    let action = if kind == Kind::Chat {
        "bridge_chat_end"
    } else {
        "bridge_polish_end"
    };
    for s in slugs {
        let ev = Event {
            action,
            project: Some(s),
            stage: None,
            target: Some(engine.id()),
            how: format!("{} 를 PC 에서 띄움", engine.ko()),
            why_kind: "rule",
            why: format!("pending_work 에 {} {n}건", kind.ko()),
            result: if error.is_some() { "fail" } else { "ok" },
            detail: json!({ "engine": engine.id(), "count": n, "error": error }),
        };
        let j = ev.to_json();
        if let Err(e) = b.pes.bridge_log(&j).await {
            line(&format!(
                "작업 로그를 PES 에 올리지 못해 이 컴퓨터에만 남겨요: {e:#} — {j}"
            ));
        }
    }
}

async fn run_one(
    b: &Bridge,
    kind: Kind,
    engine: Engine,
    slugs: &[String],
    n: usize,
    why: &str,
) -> Result<()> {
    let acc = &b.pes.account.id;
    let label = format!("[{acc}] {}", kind.ko());
    let fail_beat = |why: String| {
        // clone: Arc — 신호는 기다리지 않고 따로 보낸다
        let pes = Arc::clone(&b.pes);
        let body = json!({ "slugs": slugs, "kind": kind.id(), "phase": "error", "error": why.chars().take(200).collect::<String>() });
        async move { pes.beat(&body).await }
    };
    let Some(bin) = engine.bin() else {
        let why = format!(
            "이 컴퓨터에 {} 가 없어요 — 설치 스크립트를 다시 실행해 주세요",
            engine.ko()
        );
        line(&format!("{label} {why}"));
        fail_beat(why).await;
        return Ok(());
    };
    let sup = engine::support(engine, &bin).await;
    if !sup.ok {
        line(&format!(
            "{label} {} 에 맡기지 않아요 — {}",
            engine.ko(),
            sup.why
        ));
        fail_beat(sup.why).await;
        return Ok(());
    }
    let work = b.paths.work.join(acc);
    std::fs::create_dir_all(&work).context("작업 폴더를 만들지 못했어요")?;
    let deny = engine::deny_read_paths(&b.paths.home, &b.paths.conf, &b.paths.docs);
    // 표(_lease): AI 가 도는 동안 이 토큰을 갱신하지 않는다
    let (key, _lease) = b.pes.key_leased().await?;
    // Codex 「기본」: 브리지는 --ignore-user-config 로 띄우니 내 설정의 model 을 직접 넘긴다(Node 브리지 codexModel)
    let codex_default = if engine == Engine::Codex {
        crate::round::default_model(engine, &b.paths.home)
    } else {
        None
    };
    let spec = Spec {
        base: &b.pes.base,
        local_url: "",
        deny_read: &deny,
        work: &work,
        docs: &work,
        skills: &[],
        home: &b.paths.home,
        model: codex_default.as_deref(),
        effort: None,
        windows: cfg!(windows),
    };
    let prompt = format!(
        "{}{}",
        if kind == Kind::Chat {
            crate::prompt::CHAT
        } else {
            crate::prompt::POLISH
        },
        crate::prompt::only_task(slugs)
    );
    let mut env: Vec<(String, String)> = Vec::new();
    let args = match engine {
        Engine::Claude => {
            let cfg = b.pes.account.dir.join(format!("mcp-{}.json", kind.id()));
            write_private(
                &cfg,
                engine::claude_task_mcp(&b.pes.base, &key)
                    .to_string()
                    .as_bytes(),
            )?;
            engine::claude_task_args(&spec, &cfg, kind)
        }
        Engine::Codex => {
            env.push(("PES_MCP_TOKEN".to_string(), key));
            engine::codex_task_args(&spec, kind)
        }
        Engine::OpenCode => {
            let xdg_mine = std::env::var_os("XDG_CONFIG_HOME")
                .map(std::path::PathBuf::from)
                .unwrap_or_else(|| b.paths.home.join(".config"));
            let mine: Map<String, Value> =
                std::fs::read_to_string(xdg_mine.join("opencode").join("opencode.json"))
                    .ok()
                    .and_then(|t| serde_json::from_str::<Value>(&t).ok())
                    .and_then(|v| match v {
                        Value::Object(m) => Some(m),
                        _ => None,
                    })
                    .unwrap_or_default();
            let carry: Map<String, Value> = mine
                .into_iter()
                .filter(|(k, _)| {
                    [
                        "model",
                        "small_model",
                        "provider",
                        "enabled_providers",
                        "disabled_providers",
                    ]
                    .contains(&k.as_str())
                })
                .collect();
            // 갈래마다 따로 — 라운드와 채팅이 함께 돌아도 서로 덮지 않게
            let cfg = b
                .pes
                .account
                .dir
                .join(format!("opencode-{}.json", kind.id()));
            write_private(
                &cfg,
                engine::opencode_task_config(&spec, carry, kind)
                    .to_string()
                    .as_bytes(),
            )?;
            let xdg = b.paths.conf.join("opencode-home");
            std::fs::create_dir_all(&xdg)?;
            env.push(("PES_MCP_TOKEN".to_string(), key));
            env.extend(engine::opencode_env(&cfg, &xdg));
            engine::opencode_args(None)
        }
    };
    line(&format!(
        "{label} ({why}) {n}건 → {} {} 시작",
        engine.ko(),
        sup.version
    ));
    let remove: Vec<&str> = crate::cli::LOCAL_KEY_ENV.to_vec();
    let job = Job {
        engine,
        kind,
        bin: &bin,
        args: &args,
        env: &env,
        remove: &remove,
        prompt: &prompt,
        cwd: &work,
        label: &label,
    };
    // clone: Arc — 신호를 보내는 작업들이 같은 PES 연결을 함께 쓴다
    let outcome = runner::run(&job, Arc::clone(&b.pes), slugs, &b.limits).await;
    let phase = if outcome.error.is_some() {
        "error"
    } else {
        "done"
    };
    b.pes
        .beat(&json!({ "slugs": slugs, "kind": kind.id(), "phase": phase, "error": outcome.error }))
        .await;
    line(&format!(
        "{label} 끝{}",
        outcome
            .error
            .as_deref()
            .map(|e| format!(" — {e}"))
            .unwrap_or_default()
    ));
    log_end(b, kind, engine, slugs, n, outcome.error.as_deref()).await;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn groups_chats_by_engine() {
        let out = json!({ "chats": [{ "slug": "a", "id": 1 }, { "slug": "a", "id": 2 }, { "slug": "b", "id": 3, "engine": "codex" }], "polish": [] });
        let g = group(&out, Kind::Chat, Engine::Claude);
        assert_eq!(g.len(), 2);
        assert_eq!(
            g.first().map(|x| (x.0, x.1.len(), x.2)),
            Some((Engine::Claude, 1, 2))
        );
        assert_eq!(g.get(1).map(|x| (x.0, x.2)), Some((Engine::Codex, 1)));
        assert_eq!(count(&out, Kind::Polish), 0);
    }
}
