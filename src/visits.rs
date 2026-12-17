//! One optional visitor at a time, on the same stoppable clock as the scene.

use std::time::Duration;

pub(crate) const INTERVALS: [(&str, u32); 5] =
    [("&Off", 0), ("Every &5 minutes", 5 * 60), ("Every &15 minutes", 15 * 60), ("Every &hour", 3600), ("Every &4 hours", 4 * 3600)];

#[derive(Default, PartialEq)]
enum State {
    #[default]
    Waiting,
    Loading,
    Cancelled,
}

#[derive(Default)]
pub(crate) struct Visits {
    seconds: u32,
    next: Option<Duration>,
    state: State,
}

impl Visits {
    pub(crate) fn seconds(&self) -> u32 {
        self.seconds
    }

    pub(crate) fn set(&mut self, seconds: u32, now: Duration) {
        self.cancel();
        self.seconds = seconds;
        self.next = (seconds != 0).then(|| now + Duration::from_secs(seconds.into()));
    }

    pub(crate) fn cancel(&mut self) {
        if self.state == State::Loading {
            self.state = State::Cancelled;
        }
    }

    pub(crate) fn deadline(&self) -> Option<Duration> {
        self.next.filter(|_| self.state == State::Waiting)
    }

    /// A blocked or missed turn expires. Never replay a backlog after sleep.
    pub(crate) fn due(&mut self, now: Duration, allowed: bool) -> bool {
        if !allowed {
            self.cancel();
        }
        let Some(due) = self.deadline().filter(|&due| now >= due) else { return false };
        let interval = Duration::from_secs(self.seconds.into());
        self.next = Some(now + interval);
        if !allowed || now - due >= interval {
            return false;
        }
        self.state = State::Loading;
        true
    }

    /// The loader can finish after pause, a settings change, or even a sleep.
    pub(crate) fn finish(&mut self, now: Duration) -> bool {
        if std::mem::take(&mut self.state) != State::Loading {
            return false;
        }
        let fresh = self.next.is_some_and(|deadline| now < deadline);
        self.next = Some(now + Duration::from_secs(self.seconds.into()));
        fresh
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn visits_are_opt_in_and_never_catch_up_after_sleep() {
        let sec = Duration::from_secs;
        let mut visits = Visits::default();
        assert_eq!(visits.deadline(), None);
        assert!(!visits.due(sec(86_400), true));
        visits.set(14_400, sec(10));
        assert!(!visits.due(sec(14_409), true));
        assert!(visits.due(sec(14_410), true));
        assert_eq!(visits.deadline(), None);
        assert!(!visits.due(sec(14_411), true));
        assert!(visits.finish(sec(14_412)));
        assert!(!visits.due(sec(86_400), true));
        assert_eq!(visits.deadline(), Some(sec(100_800)));
        assert!(visits.due(sec(100_800), true));
        assert!(!visits.finish(sec(200_000)));
        assert_eq!(visits.deadline(), Some(sec(214_400)));
    }

    #[test]
    fn blocked_turns_and_cancelled_loads_never_arrive_late() {
        let sec = Duration::from_secs;
        let mut visits = Visits::default();
        visits.set(5, sec(0));
        assert!(!visits.due(sec(5), false));
        assert!(!visits.due(sec(6), true));
        assert!(visits.due(sec(10), true));
        assert!(!visits.due(sec(11), false));
        assert!(!visits.finish(sec(12)));
        assert!(visits.due(sec(15), true));
        visits.set(10, sec(16));
        assert!(!visits.finish(sec(17)));
        assert!(visits.due(sec(26), true));
        visits.set(0, sec(27));
        assert!(!visits.finish(sec(27)));
        assert_eq!(visits.deadline(), None);
    }
}
