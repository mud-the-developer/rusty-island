//! The bar's clock: local time (chrono, the system's time zone), sent on minute boundaries.

use super::desk::DeskMsg;
use chrono::{Datelike, Timelike};
use island_core::bar::LocalTime;
use smithay_client_toolkit::reexports::calloop::channel::Sender;
use std::time::{Duration, SystemTime};

/// Starts the `clock` thread: sends [`DeskMsg::Clock`] now and then at each minute boundary, sleeping
/// [`next_minute_delay`] (computed again each tick, so it does not drift). Stops when the main loop is gone.
pub(super) fn spawn(tx: Sender<DeskMsg>) {
    let run = move || {
        loop {
            if tx.send(DeskMsg::Clock(local_time(&chrono::Local::now()))).is_err() {
                return;
            }
            std::thread::sleep(next_minute_delay(SystemTime::now()));
        }
    };
    if let Err(e) = std::thread::Builder::new().name("clock".into()).spawn(run) {
        eprintln!("rusty-island: no clock thread: {e}");
    }
}

/// How long from `now` to the start of the next minute (in (0, 60 s]; exactly on a boundary: a whole minute).
#[must_use]
pub fn next_minute_delay(now: SystemTime) -> Duration {
    const MINUTE: u128 = 60_000_000_000;
    // before 1970 (a broken clock): a whole minute, then try again
    let since = now.duration_since(SystemTime::UNIX_EPOCH).unwrap_or_default().as_nanos();
    let left = MINUTE - since % MINUTE;
    Duration::from_nanos(u64::try_from(left).unwrap_or(60_000_000_000))
}

/// The clock's fields of a chrono time.
fn local_time<T: Datelike + Timelike>(t: &T) -> LocalTime {
    let small = |n: u32| u8::try_from(n).unwrap_or(u8::MAX);
    LocalTime {
        year: t.year(),
        month: small(t.month()),
        day: small(t.day()),
        weekday: small(t.weekday().num_days_from_monday()),
        hour: small(t.hour()),
        minute: small(t.minute()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(secs: u64, nanos: u32) -> SystemTime {
        SystemTime::UNIX_EPOCH + Duration::new(secs, nanos)
    }

    #[test]
    fn the_delay_reaches_the_next_minute_boundary() {
        // 2026-12-11 03:40:00 UTC
        let minute = 1_796_960_400;
        assert_eq!(minute % 60, 0);
        assert_eq!(next_minute_delay(at(minute, 0)), Duration::from_secs(60), "on a boundary: a whole minute");
        assert_eq!(next_minute_delay(at(minute, 1)), Duration::new(59, 999_999_999));
        assert_eq!(next_minute_delay(at(minute + 59, 999_999_999)), Duration::from_nanos(1));
        assert_eq!(next_minute_delay(at(minute + 17, 250_000_000)), Duration::new(42, 750_000_000));
        assert_eq!(next_minute_delay(at(0, 0) - Duration::from_secs(5)), Duration::from_secs(60), "before 1970");
    }

    #[test]
    fn local_time_takes_the_fields_with_monday_as_zero() {
        let t = chrono::NaiveDate::from_ymd_opt(2026, 12, 12).unwrap().and_hms_opt(3, 40, 59).unwrap();
        assert_eq!(local_time(&t), LocalTime { year: 2026, month: 12, day: 12, weekday: 5, hour: 3, minute: 40 });
    }
}
