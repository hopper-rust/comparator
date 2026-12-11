//! A limit per person on `/check`. The site limits each visitor, and it sees the whole bot as one:
//! without this, one person could use up everyone's checks.

use std::collections::{HashMap, VecDeque};
use std::sync::Mutex;
use std::time::{Duration, Instant};

pub const CHECKS: usize = 5;
pub const WINDOW: Duration = Duration::from_secs(10 * 60);

#[derive(Default)]
pub struct Limiter(Mutex<HashMap<u64, VecDeque<Instant>>>);

impl Limiter {
    /// Counts one check for `user`: false when they already did [`CHECKS`] in the last [`WINDOW`].
    pub fn allow(&self, user: u64) -> bool {
        self.allow_at(user, Instant::now())
    }

    fn allow_at(&self, user: u64, now: Instant) -> bool {
        let mut seen = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if seen.len() > 1000 {
            seen.retain(|_, times| times.back().is_some_and(|t| now.duration_since(*t) < WINDOW));
        }
        let times = seen.entry(user).or_default();
        while times.front().is_some_and(|t| now.duration_since(*t) >= WINDOW) {
            times.pop_front();
        }
        if times.len() >= CHECKS {
            return false;
        }
        times.push_back(now);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_person_has_their_own_limit() {
        let (limiter, now) = (Limiter::default(), Instant::now());
        for _ in 0..CHECKS {
            assert!(limiter.allow_at(1, now));
        }
        assert!(!limiter.allow_at(1, now));
        assert!(limiter.allow_at(2, now));
        assert!(limiter.allow_at(1, now + WINDOW));
    }
}
