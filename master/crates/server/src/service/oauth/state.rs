use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};

pub(super) const STATE_LIFETIME: Duration = Duration::from_secs(300);
const STATE_LIMIT: usize = 10_000;

#[derive(Clone, Copy)]
pub(super) enum Flow {
    Login,
    Bind(i64),
}

impl Flow {
    pub fn failure_path(self) -> &'static str {
        match self {
            Self::Login => "/login",
            Self::Bind(_) => "/admin/profile",
        }
    }

    pub fn success_path(self) -> &'static str {
        match self {
            Self::Login => "/admin/servers",
            Self::Bind(_) => "/admin/profile",
        }
    }
}

pub(super) struct Pending {
    pub provider: String,
    pub flow: Flow,
    pub callback: String,
}

#[derive(Default)]
pub(super) struct States {
    entries: VecDeque<(String, Pending, Instant)>,
}

impl States {
    pub fn insert(&mut self, token: String, pending: Pending, now: Instant) {
        self.clear_expired(now);
        if self.entries.len() == STATE_LIMIT {
            self.entries.pop_front();
        }
        self.entries
            .push_back((token, pending, now + STATE_LIFETIME));
    }

    pub fn take(&mut self, token: &str, now: Instant) -> Option<Pending> {
        self.clear_expired(now);
        let index = self.entries.iter().position(|entry| entry.0 == token)?;
        self.entries.remove(index).map(|(_, pending, _)| pending)
    }

    fn clear_expired(&mut self, now: Instant) {
        while self.entries.front().is_some_and(|entry| entry.2 <= now) {
            self.entries.pop_front();
        }
    }
}
