//! The decisions of [`crate::app`] that need no window, clock or player, so
//! that tests can check them.

use std::time::{Duration, Instant};

/// Pause reasons. Playback runs only while none is set.
pub mod reason {
    pub const COVERED: u8 = 1 << 0;
    pub const MANUAL: u8 = 1 << 1;
    pub const LOCKED: u8 = 1 << 2;
    pub const DISCONNECTED: u8 = 1 << 3;
    pub const DISPLAY_OFF: u8 = 1 << 4;
    /// Battery Saver (`GUID_POWER_SAVING_STATUS`).
    pub const SAVER: u8 = 1 << 5;
    /// Energy Saver (`GUID_ENERGY_SAVER_STATUS`). Kept apart from `SAVER` so
    /// one notification cannot clear the other.
    pub const ENERGY_SAVER: u8 = 1 << 6;
    /// A program from `pause_apps` is in front.
    pub const APP: u8 = 1 << 7;
    /// Found by the poll timer, so these must not stop it.
    pub const POLLED: u8 = COVERED | APP;
    /// Both saver flags. They pause only when the user turns that on.
    pub const SAVERS: u8 = SAVER | ENERGY_SAVER;
}

pub struct Pauses {
    /// All known reasons, also the saver ones while they do not count.
    known: u8,
    pub savers_count: bool,
}

impl Pauses {
    pub fn new(savers_count: bool) -> Self {
        Self {
            known: 0,
            savers_count,
        }
    }

    pub fn set(&mut self, flags: u8, on: bool) {
        if on {
            self.known |= flags;
        } else {
            self.known &= !flags;
        }
    }

    fn current(&self) -> u8 {
        if self.savers_count {
            self.known
        } else {
            self.known & !reason::SAVERS
        }
    }

    pub fn any(&self) -> bool {
        self.current() != 0
    }

    pub fn has(&self, flag: u8) -> bool {
        self.current() & flag != 0
    }

    /// True when only the poll can end the pause, or when there is none.
    pub fn need_poll(&self) -> bool {
        self.current() & !reason::POLLED == 0
    }

    /// The most important reason, or an empty text.
    pub fn text(&self) -> &'static str {
        const ORDER: [(u8, &str); 7] = [
            (reason::MANUAL, "manual"),
            (reason::LOCKED, "locked"),
            (reason::DISCONNECTED, "disconnected"),
            (reason::DISPLAY_OFF, "display off"),
            (reason::SAVERS, "energy saver"),
            (reason::COVERED, "covered"),
            (reason::APP, "app rule"),
        ];
        ORDER
            .iter()
            .find(|(flag, _)| self.has(*flag))
            .map_or("", |(_, text)| text)
    }
}

/// How many polls in a row must see the desktop before a released decoder
/// opens again. A tiling manager uncovers it briefly between workspaces.
const REOPEN_POLLS: u32 = 3;

#[derive(Default)]
pub struct Coverage {
    uncovered_polls: u32,
}

impl Coverage {
    /// Takes one poll result. `None` means: keep the last answer for now.
    pub fn poll(&mut self, covered: bool, released: bool) -> Option<bool> {
        if covered {
            self.uncovered_polls = 0;
            return Some(true);
        }
        self.uncovered_polls = self.uncovered_polls.saturating_add(1);
        // The last frame is still on screen, so the wait does not show.
        (!released || self.uncovered_polls >= REOPEN_POLLS).then_some(false)
    }
}

/// Spaces out attempts at something that keeps failing. The first new attempt
/// is immediate. A failure long after the previous one starts over.
#[derive(Default)]
pub struct Backoff {
    failures: u32,
    until: Option<Instant>,
}

impl Backoff {
    const FIRST: Duration = Duration::from_millis(500);
    const LONGEST: Duration = Duration::from_secs(10);
    const FORGET: Duration = Duration::from_secs(30);

    pub fn ready(&self, now: Instant) -> bool {
        self.until.is_none_or(|until| now >= until)
    }

    /// Returns true for the first failure of a series, for the log.
    pub fn failed(&mut self, now: Instant) -> bool {
        if self
            .until
            .is_some_and(|until| now.saturating_duration_since(until) > Self::FORGET)
        {
            self.reset();
        }
        let wait = match self.failures {
            0 => Duration::ZERO,
            n => (Self::FIRST * 2u32.pow((n - 1).min(8))).min(Self::LONGEST),
        };
        self.until = Some(now + wait);
        self.failures += 1;
        self.failures == 1
    }

    pub fn reset(&mut self) {
        *self = Self::default();
    }
}

/// Counts graphics devices lost in quick succession. A driver update can lose
/// several; a video that crashes the driver would lose them forever.
#[derive(Default)]
pub struct Losses {
    count: u32,
    last: Option<Instant>,
}

impl Losses {
    const MOST: u32 = 5;
    const FORGET: Duration = Duration::from_secs(60);

    /// Returns false when it is time to give up.
    pub fn lost(&mut self, now: Instant) -> bool {
        if self
            .last
            .is_none_or(|last| now.duration_since(last) >= Self::FORGET)
        {
            self.count = 0;
        }
        self.last = Some(now);
        self.count += 1;
        self.count <= Self::MOST
    }
}

/// What the player on the desktop does now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Now {
    Absent,
    Playing,
    /// Paused, and the decoder is still there.
    Paused,
    /// Only the last frame is left.
    Released,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Nothing,
    Open,
    Reopen,
    Resume,
    Pause,
}

pub fn next_step(may_play: bool, now: Now) -> Step {
    match (may_play, now) {
        (true, Now::Absent) => Step::Open,
        (true, Now::Released) => Step::Reopen,
        (true, Now::Paused) => Step::Resume,
        (false, Now::Playing) => Step::Pause,
        _ => Step::Nothing,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn savers_pause_only_when_they_count() {
        let mut pauses = Pauses::new(false);
        pauses.set(reason::SAVER, true);
        pauses.set(reason::ENERGY_SAVER, true);
        assert!(!pauses.any());
        pauses.savers_count = true;
        assert_eq!(pauses.text(), "energy saver");
        // One notification does not clear the other.
        pauses.set(reason::SAVER, false);
        assert!(pauses.any());
        pauses.set(reason::ENERGY_SAVER, false);
        assert!(!pauses.any());
    }

    #[test]
    fn a_hidden_desktop_keeps_the_poll_but_a_lock_stops_it() {
        let mut pauses = Pauses::new(false);
        pauses.set(reason::COVERED, true);
        assert!(pauses.any() && pauses.need_poll());
        pauses.set(reason::LOCKED, true);
        assert!(!pauses.need_poll());
        assert_eq!(pauses.text(), "locked");
        pauses.set(reason::MANUAL, true);
        assert_eq!(pauses.text(), "manual");
    }

    #[test]
    fn only_a_released_decoder_waits_for_a_steady_desktop() {
        let mut coverage = Coverage::default();
        assert_eq!(coverage.poll(true, false), Some(true));
        assert_eq!(coverage.poll(false, false), Some(false));

        assert_eq!(coverage.poll(true, true), Some(true));
        assert_eq!(coverage.poll(false, true), None);
        assert_eq!(coverage.poll(false, true), None);
        // Covered again: the count starts over.
        assert_eq!(coverage.poll(true, true), Some(true));
        assert_eq!(coverage.poll(false, true), None);
        assert_eq!(coverage.poll(false, true), None);
        assert_eq!(coverage.poll(false, true), Some(false));
    }

    #[test]
    fn attempts_get_rarer_and_start_over_after_a_quiet_time() {
        let mut now = Instant::now();
        let mut backoff = Backoff::default();
        assert!(backoff.ready(now));
        assert!(backoff.failed(now));
        assert!(backoff.ready(now));
        for wait in [500, 1_000, 2_000, 4_000, 8_000, 10_000, 10_000] {
            assert!(!backoff.failed(now));
            assert!(!backoff.ready(now + Duration::from_millis(wait - 1)));
            now += Duration::from_millis(wait);
            assert!(backoff.ready(now));
        }
        assert!(backoff.failed(now + Duration::from_secs(60)));
    }

    #[test]
    fn a_few_lost_devices_are_normal_but_not_a_long_series() {
        let start = Instant::now();
        let mut losses = Losses::default();
        for second in 0..5 {
            assert!(losses.lost(start + Duration::from_secs(second)));
        }
        assert!(!losses.lost(start + Duration::from_secs(5)));
        assert!(losses.lost(start + Duration::from_secs(65)));
    }

    #[test]
    fn steps() {
        assert_eq!(next_step(true, Now::Absent), Step::Open);
        assert_eq!(next_step(true, Now::Released), Step::Reopen);
        assert_eq!(next_step(true, Now::Paused), Step::Resume);
        assert_eq!(next_step(true, Now::Playing), Step::Nothing);
        assert_eq!(next_step(false, Now::Playing), Step::Pause);
        for now in [Now::Absent, Now::Paused, Now::Released] {
            assert_eq!(next_step(false, now), Step::Nothing);
        }
    }
}
