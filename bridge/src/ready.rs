//! 업데이터 건강 확인(ticket-24 제어 창구)에 알리는 상태를 붙은 계정 여럿(ticket-23 상시 실행)에서 모은다.
//! - 한 계정이라도 PES 알림에 처음 붙으면 「준비됨」. 한 번 준비되면 알림이 끊겨도 내리지 않는다(잠깐 끊김을 고장으로 보지 않게).
//! - 준비되기 전: 알린 계정의 까닭을 모은다. 앞선 것부터 degraded(일꾼을 만들지 못함 — 판 탓일 수 있다) · outdated(PES 가 판이 낮다고 함) ·
//!   offline(PES 에 닿지 않음) · blocked(PES 가 이 컴퓨터를 막음 — 사람이 막음) · unlinked(일할 계정 없음 · 키가 죽음).
//!   그래서 모두 막힘일 때만 blocked 다(업데이터가 끝없이 기다리는 것은 사람이 막았을 때뿐).
//! - 아직 아무것도 알리지 않은 계정(붙는 중 — 컴퓨터 확인 전)은 모으기에서 뺀다. 붙는 계정은 컴퓨터 확인 · 알림 연결 · 일꾼 만들기
//!   어디서 멈추든 반드시 하나를 알린다(daemon · live) — 알리지 않은 채 남는 계정이 없게.
//! - 붙은 계정이 하나도 없고 알린 까닭도 없으면(로그인 기다림) unlinked.
//! - 「알림 붙음」(live_connected)은 지금 붙어 있는 계정이 하나라도 있을 때.
use pes_update_core::control::{Control, RunState};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

pub struct Ready {
    ctrl: Arc<Control>,
    inner: Mutex<Inner>,
}

#[derive(Default)]
struct Inner {
    /// 준비되기 전 계정마다 알린 까닭(Blocked · Offline)
    why: HashMap<String, RunState>,
    /// 지금 알림에 붙어 있는 계정
    live: HashSet<String>,
    /// 붙은(일꾼을 띄운) 계정이 하나도 없다
    no_accounts: bool,
}

/// 준비되기 전 까닭의 앞섬 — 큰 것이 이긴다
fn rank(s: RunState) -> u8 {
    match s {
        RunState::Degraded => 5,
        RunState::Outdated => 4,
        RunState::Offline => 3,
        RunState::Blocked => 2,
        RunState::Unlinked => 1,
        RunState::Starting | RunState::Ready => 0,
    }
}

impl Ready {
    pub fn new(ctrl: Arc<Control>) -> Arc<Self> {
        Arc::new(Self {
            ctrl,
            inner: Mutex::new(Inner::default()),
        })
    }

    pub fn ctrl(&self) -> &Arc<Control> {
        &self.ctrl
    }

    /// 붙은(일꾼을 띄운) 계정 수 — 제어 창구에 알리고, 0 이면 「계정 없음」을 모으기에 넣는다
    pub fn set_accounts(&self, n: usize) {
        self.ctrl.set_accounts(n);
        let Ok(mut g) = self.inner.lock() else {
            return;
        };
        g.no_accounts = n == 0;
        self.settle(&g);
    }

    /// 계정 하나가 준비되지 못한 까닭(Blocked · Offline · Outdated · Unlinked · Degraded). 이미 준비됐으면 바꾸지 않는다
    pub fn not_ready(&self, account: &str, why: RunState) {
        let Ok(mut g) = self.inner.lock() else {
            return;
        };
        g.why.insert(account.to_string(), why);
        self.settle(&g);
    }

    /// 계정 하나가 알림에 붙음 · 끊김
    pub fn live(&self, account: &str, on: bool) {
        let Ok(mut g) = self.inner.lock() else {
            return;
        };
        if on {
            g.live.insert(account.to_string());
            g.why.remove(account);
            self.ctrl.set_state(RunState::Ready);
        } else {
            g.live.remove(account);
        }
        self.ctrl.set_live(!g.live.is_empty());
        self.settle(&g);
    }

    /// 계정을 뗐다 — 그 계정이 알린 것을 지운다
    pub fn forget(&self, account: &str) {
        let Ok(mut g) = self.inner.lock() else {
            return;
        };
        g.why.remove(account);
        g.live.remove(account);
        self.ctrl.set_live(!g.live.is_empty());
        self.settle(&g);
    }

    fn settle(&self, g: &Inner) {
        if self.ctrl.state() == RunState::Ready {
            return;
        }
        // 알린 계정만 본다(아직 알리지 않은 계정은 뺀다 — 머리 주석)
        let worst = g.why.values().copied().max_by_key(|s| rank(*s));
        self.ctrl.set_state(match worst {
            Some(s) => s,
            None if g.no_accounts => RunState::Unlinked,
            None => RunState::Starting,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ready() -> Arc<Ready> {
        Ready::new(Control::new("t"))
    }

    #[test]
    fn starts_as_starting() {
        let r = ready();
        assert_eq!(r.ctrl().health().state, "starting");
        assert!(!r.ctrl().health().live_connected);
    }

    #[test]
    fn blocked_only_when_every_account_is_blocked() {
        let r = ready();
        r.not_ready("a1", RunState::Blocked);
        assert_eq!(r.ctrl().health().state, "blocked");
        r.not_ready("a2", RunState::Offline);
        assert_eq!(r.ctrl().health().state, "offline");
        r.not_ready("a2", RunState::Blocked);
        assert_eq!(r.ctrl().health().state, "blocked");
        r.forget("a1");
        r.not_ready("a3", RunState::Offline);
        assert_eq!(r.ctrl().health().state, "offline");
    }

    #[test]
    fn one_live_account_makes_ready_and_ready_sticks() {
        let r = ready();
        r.not_ready("a1", RunState::Blocked);
        r.not_ready("a2", RunState::Offline);
        r.live("a2", true);
        let h = r.ctrl().health();
        assert_eq!(h.state, "ready");
        assert!(h.live_connected);
        // 붙은 뒤 끊기거나 다른 계정이 막혀도 준비됨은 그대로, 붙음만 내린다
        r.live("a2", false);
        r.not_ready("a2", RunState::Offline);
        r.not_ready("a1", RunState::Blocked);
        let h = r.ctrl().health();
        assert_eq!(h.state, "ready");
        assert!(!h.live_connected);
    }

    /// 아직 아무것도 알리지 않은 계정(붙는 중)은 모으기에서 뺀다 — 알린 계정만 본다
    #[test]
    fn accounts_that_have_not_reported_are_ignored() {
        let r = ready();
        r.set_accounts(2);
        r.not_ready("a1", RunState::Blocked);
        // a2 는 아직 컴퓨터 확인 전
        assert_eq!(r.ctrl().health().state, "blocked");
    }

    /// 일꾼을 만들지 못한 계정(degraded)은 막힌 계정이 숨기지 않는다 — 막힘이면 업데이터가 끝없이 기다린다
    #[test]
    fn worker_failure_is_not_hidden_by_blocked() {
        let r = ready();
        r.not_ready("a1", RunState::Blocked);
        r.not_ready("a2", RunState::Degraded);
        assert_eq!(r.ctrl().health().state, "degraded");
    }

    /// 판이 낮음(outdated)은 닿지 않음 · 막힘 · 계정 없음보다 앞선다 — 더 새 판이 있어야 붙는다
    #[test]
    fn outdated_wins_over_offline_blocked_unlinked() {
        let r = ready();
        r.not_ready("a1", RunState::Offline);
        r.not_ready("a2", RunState::Blocked);
        r.not_ready("a3", RunState::Unlinked);
        assert_eq!(r.ctrl().health().state, "offline");
        r.not_ready("a2", RunState::Outdated);
        assert_eq!(r.ctrl().health().state, "outdated");
    }

    /// 막힘과 계정 없음만 있으면 막힘(사람이 막았다), 계정 없음만 있으면 unlinked
    #[test]
    fn blocked_over_unlinked() {
        let r = ready();
        r.not_ready("a1", RunState::Unlinked);
        assert_eq!(r.ctrl().health().state, "unlinked");
        r.not_ready("a2", RunState::Blocked);
        assert_eq!(r.ctrl().health().state, "blocked");
    }

    /// 붙은 계정이 하나도 없으면(로그인 기다림) unlinked, 계정이 생기면 다시 starting
    #[test]
    fn no_account_is_unlinked() {
        let r = ready();
        r.set_accounts(0);
        assert_eq!(r.ctrl().health().state, "unlinked");
        r.set_accounts(1);
        assert_eq!(r.ctrl().health().state, "starting");
        assert_eq!(r.ctrl().health().accounts, 1);
    }

    #[test]
    fn live_connected_while_any_account_is_on() {
        let r = ready();
        r.live("a1", true);
        r.live("a2", true);
        r.live("a1", false);
        assert!(r.ctrl().health().live_connected);
        r.forget("a2");
        assert!(!r.ctrl().health().live_connected);
    }
}
