//! 업데이터 자신의 갱신(설계 5-6) — 브리지가 부른다. 업데이터가 돌지 않을 때(같은 잠금) 바꾸고, 새 업데이터를 --self-test 로 띄워 본다.
//! 업데이터가 남긴 확인된 목록(state/manifest.json + .minisig)을 서명부터 다시 확인해 쓴다.
use crate::fetch::Fetcher;
use crate::fsops::{copy_atomic, rename_retry};
use crate::layout::Layout;
use crate::manifest::platform_key;
use crate::proc::run_capture;
use crate::reason::{Fail, Reason, io_reason};
use crate::state::{Event, UpdateState};
use crate::trust::Trust;
use std::time::{Duration, Instant};

#[derive(Debug, PartialEq, Eq)]
pub enum UpdaterOutcome {
    /// 이미 같은 판 이상
    NotNeeded,
    /// 업데이터가 돌고 있음(잠금) — 다음에
    Locked,
    Updated {
        from: String,
        to: String,
    },
    /// 새 업데이터가 --self-test 를 통과하지 못해 옛 것으로 되돌림
    RolledBack {
        to: String,
        detail: String,
    },
}

const TRIAL: Duration = Duration::from_secs(30);

pub async fn update_updater(
    layout: &Layout,
    trust: &Trust,
    manifest_url: &str,
) -> Result<UpdaterOutcome, Fail> {
    let mbytes = std::fs::read(layout.manifest_cache())
        .map_err(|e| Fail::new(Reason::BadManifest, format!("확인된 목록이 없어요: {e}")))?;
    let sig = std::fs::read_to_string(layout.manifest_sig_cache())
        .map_err(|e| Fail::new(Reason::SigBad, format!("목록 서명이 없어요: {e}")))?;
    let v = trust.verify(&mbytes, &sig)?;
    let m = &v.manifest;
    let p = m.for_platform(&platform_key())?;
    let to = m.updater_version(p).to_string();
    let to_v = crate::version::parse(&to).ok_or_else(|| {
        Fail::new(
            Reason::BadManifest,
            format!("업데이터 판 글자를 읽지 못했어요: {to}"),
        )
    })?;
    let cur = match run_capture(&layout.updater_bin(), &["--version"], TRIAL).await {
        Ok(o) if o.ok => o.stdout.trim().to_string(),
        _ => String::new(),
    };
    if !crate::version::is_newer(&to_v, crate::version::parse(&cur).as_ref()) {
        return Ok(UpdaterOutcome::NotNeeded);
    }
    let Some(_lock) = crate::lock::try_lock(&layout.lock_file())
        .map_err(|e| Fail::new(io_reason(&e), format!("잠금 파일을 열지 못했어요: {e}")))?
    else {
        return Ok(UpdaterOutcome::Locked);
    };
    let started = Instant::now();
    let f = Fetcher::new(manifest_url)?;
    let staged = layout.staged_updater(&to);
    // 업데이터가 목록을 받은 그 릴리스(state/manifest.url)에서 받는다 — latest 를 다시 따라가면 그사이 나온 다른 릴리스와 섞인다
    let release = match std::fs::read_to_string(layout.manifest_url_cache())
        .ok()
        .and_then(|s| reqwest::Url::parse(s.trim()).ok())
    {
        Some(u) => u,
        None => f.resolve_release().await?,
    };
    f.download_checked(
        &Fetcher::sibling_of(&release, &p.updater.file)?,
        &staged,
        p.updater.size,
        &p.updater.sha256,
    )
    .await?;
    // 미리 띄우기 — 판 글자 · --self-test
    let trial = async {
        let o = run_capture(&staged, &["--version"], TRIAL).await.ok()?;
        if !o.ok || crate::version::parse(&o.stdout).as_ref() != Some(&to_v) {
            return None;
        }
        run_capture(&staged, &["--self-test"], TRIAL)
            .await
            .ok()
            .filter(|o| o.ok)
    };
    if trial.await.is_none() {
        let _ = std::fs::remove_file(&staged);
        return Err(Fail::new(
            Reason::TrialFailed,
            format!("새 업데이터 {to} 를 띄워 보지 못했어요"),
        ));
    }
    let bin = layout.updater_bin();
    let had_old = bin.is_file();
    if had_old {
        copy_atomic(&bin, &layout.prev_updater()).map_err(|e| {
            Fail::new(
                io_reason(&e),
                format!("옛 업데이터를 보관하지 못했어요: {e}"),
            )
        })?;
    }
    rename_retry(&staged, &bin)
        .map_err(|e| Fail::new(io_reason(&e), format!("새 업데이터를 넣지 못했어요: {e}")))?;
    let ok_after = run_capture(&bin, &["--self-test"], TRIAL)
        .await
        .map(|o| o.ok)
        .unwrap_or(false);
    let mut st = UpdateState::load(layout);
    let ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
    if ok_after {
        st.push_event(Event {
            at: crate::now(),
            kind: "updater_updated".into(),
            from: Some(cur.to_string()),
            to: Some(to.to_string()),
            reason: None,
            detail: "브리지가 업데이터를 새 판으로 바꿨어요".into(),
            manifest_sha256: Some(crate::fsops::sha256_bytes(&mbytes)),
            ms,
        });
        let _ = st.save(layout);
        return Ok(UpdaterOutcome::Updated { from: cur, to });
    }
    let (detail, restored) = if had_old {
        match copy_atomic(&layout.prev_updater(), &bin) {
            Ok(()) => (
                "새 업데이터가 --self-test 를 통과하지 못해 옛 업데이터로 되돌렸어요".to_string(),
                true,
            ),
            Err(e) => (
                format!("새 업데이터가 --self-test 를 통과하지 못했고 되돌리기도 실패했어요: {e}"),
                false,
            ),
        }
    } else {
        (
            "새 업데이터가 --self-test 를 통과하지 못했어요(되돌릴 옛 업데이터 없음)".to_string(),
            false,
        )
    };
    st.push_event(Event {
        at: crate::now(),
        kind: if restored {
            "updater_rolled_back"
        } else {
            "updater_rollback_failed"
        }
        .into(),
        from: Some(cur),
        to: Some(to.to_string()),
        reason: Some(
            if restored {
                Reason::TrialFailed
            } else {
                Reason::SwapFailed
            }
            .code()
            .into(),
        ),
        detail: detail.to_string(),
        manifest_sha256: Some(crate::fsops::sha256_bytes(&mbytes)),
        ms,
    });
    let _ = st.save(layout);
    if !restored {
        // 되돌리지 못했다 — bin 의 업데이터가 --self-test 를 통과하지 못한 채다. 성공(되돌림)으로 알리지 않는다
        return Err(Fail::new(Reason::SwapFailed, detail));
    }
    Ok(UpdaterOutcome::RolledBack { to, detail })
}
