use std::fmt::Display;

use chrono::{DateTime, Local, TimeZone};

use crate::theme::StatusTone;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum HeaderStatus {
    EmergencyStop,
    Reconnecting,
    Running,
    Ready,
}

impl HeaderStatus {
    pub(crate) fn of(emergency_stop: bool, reconnecting: bool, running: bool) -> Self {
        if emergency_stop {
            Self::EmergencyStop
        } else if reconnecting {
            Self::Reconnecting
        } else if running {
            Self::Running
        } else {
            Self::Ready
        }
    }

    pub(crate) fn spec(self) -> (&'static str, &'static str, StatusTone) {
        match self {
            Self::EmergencyStop => ("⊘", "전체 정지", StatusTone::Failed),
            Self::Reconnecting => ("●", RECONNECTING, StatusTone::Needs),
            Self::Running => ("●", "실행 중", StatusTone::Running),
            Self::Ready => ("●", "준비됨", StatusTone::Done),
        }
    }
}

pub(crate) const RECONNECTING: &str = "다시 연결 중…";

pub(crate) fn clock_now() -> String {
    clock_label(&Local::now())
}

fn clock_label<Tz>(moment: &DateTime<Tz>) -> String
where
    Tz: TimeZone,
    Tz::Offset: Display,
{
    moment.format("%H:%M:%S").to_string()
}

#[cfg(test)]
mod tests {
    use chrono::{FixedOffset, Utc};

    use super::*;

    #[test]
    fn the_header_keeps_its_order_and_never_says_ready_while_reconnecting() {
        for running in [false, true] {
            for reconnecting in [false, true] {
                assert_eq!(
                    HeaderStatus::of(true, reconnecting, running).spec().1,
                    "전체 정지"
                );
            }
            assert_eq!(
                HeaderStatus::of(false, true, running).spec().1,
                "다시 연결 중…"
            );
        }
        assert_eq!(HeaderStatus::of(false, false, true).spec().1, "실행 중");
        assert_eq!(HeaderStatus::of(false, false, false).spec().1, "준비됨");
    }

    #[test]
    fn the_clock_follows_the_time_zone_across_midnight() {
        let moment = Utc
            .with_ymd_and_hms(2026, 12, 21, 17, 29, 45)
            .single()
            .expect("moment");
        for (hours, expected) in [(9, "02:29:45"), (0, "17:29:45"), (-8, "09:29:45")] {
            let zone = FixedOffset::east_opt(hours * 3600).expect("zone");
            assert_eq!(clock_label(&moment.with_timezone(&zone)), expected);
        }
        let zone = FixedOffset::west_opt(3 * 3600).expect("zone");
        let early = Utc
            .with_ymd_and_hms(2026, 12, 22, 1, 5, 9)
            .single()
            .expect("moment");
        assert_eq!(clock_label(&early.with_timezone(&zone)), "22:05:09");
    }
}
