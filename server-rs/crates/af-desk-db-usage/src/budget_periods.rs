use chrono::{DateTime, Datelike, Duration, NaiveDate, TimeZone, Utc};

use af_desk_db_core::DbError;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BudgetPeriods {
    pub day: NaiveDate,
    pub month: NaiveDate,
    pub day_start: DateTime<Utc>,
    pub month_start: DateTime<Utc>,
    pub next_day_start: DateTime<Utc>,
}

impl BudgetPeriods {
    pub fn at<Tz: TimeZone>(tz: &Tz, now: DateTime<Utc>) -> Result<Self, DbError> {
        let day = now.with_timezone(tz).date_naive();
        let month = day.with_day(1).unwrap_or(day);
        Ok(Self {
            day,
            month,
            day_start: first_instant(tz, day)?,
            month_start: first_instant(tz, month)?,
            next_day_start: first_instant(tz, day + Duration::days(1))?,
        })
    }
}

fn first_instant<Tz: TimeZone>(tz: &Tz, date: NaiveDate) -> Result<DateTime<Utc>, DbError> {
    let midnight = date.and_time(chrono::NaiveTime::MIN);
    (0..=4)
        .find_map(|half_hours| {
            tz.from_local_datetime(&(midnight + Duration::minutes(30 * half_hours)))
                .earliest()
        })
        .map(|start| start.with_timezone(&Utc))
        .ok_or_else(|| DbError::InvalidInput {
            code: "invalid_datetime",
            message: format!("No first instant for local date {date}"),
        })
}

#[cfg(test)]
mod tests {
    use chrono::FixedOffset;

    use super::*;

    #[test]
    fn budget_periods_computes_local_day_and_month_edges_in_utc() {
        let tz = FixedOffset::east_opt(9 * 3600).expect("offset");
        let now = DateTime::parse_from_rfc3339("2026-11-15T01:30:00+09:00")
            .expect("dt")
            .with_timezone(&Utc);
        let periods = BudgetPeriods::at(&tz, now).expect("periods");
        assert_eq!(periods.day.to_string(), "2026-11-15");
        assert_eq!(periods.month.to_string(), "2026-11-01");
        assert_eq!(periods.day_start.to_rfc3339(), "2026-11-14T15:00:00+00:00");
        assert_eq!(
            periods.next_day_start.to_rfc3339(),
            "2026-11-15T15:00:00+00:00"
        );
        assert_eq!(
            periods.month_start.to_rfc3339(),
            "2026-10-31T15:00:00+00:00"
        );
    }
}
