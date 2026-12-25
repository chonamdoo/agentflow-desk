use chrono::{DateTime, Datelike, Duration, NaiveDate, TimeZone, Utc};

use crate::migrate::DbError;

/// The local day and month that budgets are counted in, with their edges in UTC.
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
