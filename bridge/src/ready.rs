//! 업데이터 건강 확인(ticket-24 제어 창구)에 알리는 상태를 붙은 계정 여럿(ticket-23 상시 실행)에서 모은다.
//! - 한 계정이라도 PES 알림에 처음 붙으면 「준비됨」. 한 번 준비되면 알림이 끊겨도 내리지 않는다(잠깐 끊김을 고장으로 보지 않게).
//! - 준비되기 전: 알린 계정이 모두 「막힘」(PES 가 이 컴퓨터를 막음)이면 blocked, 그 밖(PES 에 닿지 않음 섞임)은 offline.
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

    /// 계정 하나가 준비되지 못한 까닭(Blocked · Offline). 이미 준비됐으면 바꾸지 않는다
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
        if self.ctrl.state() == RunState::Ready || g.why.is_empty() {
            return;
        }
        let all_blocked = g.why.values().all(|s| *s == RunState::Blocked);
        self.ctrl.set_state(if all_blocked {
            RunState::Blocked
        } else {
            RunState::Offline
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
