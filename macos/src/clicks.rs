// SPDX-FileCopyrightText: 2026 4rtofl
//
// SPDX-License-Identifier: MPL-2.0

//! How many times in a row a button was pressed: macOS reads a double click by the click count each mouse event
//! carries (kCGMouseEventClickState), not by the time between two clicks, so gasho-senju counts them as a person's
//! clicks are counted.
use std::time::{Duration, Instant};

/// Presses of the same button at the same place, each within this of the one before, are counted on.
pub const WITHIN: Duration = Duration::from_millis(500);

#[derive(Default)]
pub struct Clicks {
    last: Option<(u8, (i32, i32), Instant, i64)>,
}

impl Clicks {
    /// A press of `button` at `at`: its click count.
    pub fn press(&mut self, button: u8, at: (i32, i32), now: Instant) -> i64 {
        let n = match self.last {
            Some((b, p, t, n)) if b == button && p == at && now.duration_since(t) <= WITHIN => n + 1,
            _ => 1,
        };
        self.last = Some((button, at, now, n));
        n
    }

    /// The count a let-go carries: the press's.
    pub fn count(&self) -> i64 {
        self.last.map_or(1, |l| l.3)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presses_in_a_row_count_up_and_others_start_again() {
        let mut c = Clicks::default();
        let t = Instant::now();
        assert_eq!(c.press(0, (10, 10), t), 1);
        assert_eq!(c.press(0, (10, 10), t + Duration::from_millis(80)), 2);
        assert_eq!(c.count(), 2);
        assert_eq!(c.press(0, (10, 10), t + Duration::from_millis(160)), 3);
        // Too late, somewhere else, another button.
        assert_eq!(c.press(0, (10, 10), t + Duration::from_secs(2)), 1);
        assert_eq!(c.press(0, (11, 10), t + Duration::from_millis(2100)), 1);
        assert_eq!(c.press(1, (11, 10), t + Duration::from_millis(2200)), 1);
    }
}
