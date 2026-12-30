//! A stop IPC can beat its start. Keep that window independent of completed
//! jobs so a burst of late stops cannot evict a pending cancellation.
use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};

const WINDOW: Duration = Duration::from_secs(120);
const LIMIT: usize = 128;

#[derive(Default)]
struct Recent(VecDeque<(String, Instant)>);

impl Recent {
    fn contains(&mut self, id: &str, now: Instant) -> bool {
        while self
            .0
            .front()
            .is_some_and(|(_, at)| now.saturating_duration_since(*at) >= WINDOW)
        {
            self.0.pop_front();
        }
        self.0.iter().any(|(known, _)| known == id)
    }
    fn insert(&mut self, id: String, now: Instant) {
        if self.contains(&id, now) {
            return;
        }
        if self.0.len() >= LIMIT {
            self.0.pop_front();
        }
        self.0.push_back((id, now));
    }
}

#[derive(Default)]
pub(crate) struct RequestHistory {
    early: Recent,
    finished: Recent,
    closed: bool,
}

impl RequestHistory {
    // Request IDs are unique per invocation. A replay must not supersede the
    // current job or consume a slot while its previous IPC may still arrive.
    pub fn stale(&mut self, id: Option<&str>) -> bool {
        let now = Instant::now();
        self.closed
            || id.is_some_and(|id| self.early.contains(id, now) || self.finished.contains(id, now))
    }
    pub fn cancel_unknown(&mut self, id: String) {
        let now = Instant::now();
        if !self.closed && !self.finished.contains(&id, now) {
            self.early.insert(id, now);
        }
    }
    pub fn finish(&mut self, id: String) {
        if !self.closed {
            self.finished.insert(id, Instant::now());
        }
    }
    pub fn close(&mut self) {
        self.closed = true;
        self.early.0.clear();
        self.finished.0.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn duplicates_do_not_refresh_or_evict_early_stops_and_entries_expire() {
        let start = Instant::now();
        let mut recent = Recent::default();
        recent.insert("first".into(), start);
        for _ in 0..2 * LIMIT {
            recent.insert("repeat".into(), start + Duration::from_secs(1));
        }
        recent.insert("first".into(), start + Duration::from_secs(5));
        assert_eq!(recent.0.len(), 2);
        assert!(recent.contains("first", start + Duration::from_secs(6)));
        assert!(!recent.contains("first", start + WINDOW));
        assert!(recent.contains("repeat", start + WINDOW));
        let mut jobs = RequestHistory::default();
        jobs.cancel_unknown("early".into());
        for i in 0..2 * LIMIT {
            jobs.finish(i.to_string());
            jobs.cancel_unknown(i.to_string());
        }
        assert!(jobs.stale(Some("early")));
        assert_eq!(jobs.early.0.len(), 1);
        assert_eq!(jobs.finished.0.len(), LIMIT);
        jobs.close();
        assert!(jobs.stale(None));
        assert!(jobs.early.0.is_empty() && jobs.finished.0.is_empty());
    }
}
