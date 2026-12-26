//! # Vacation
//!
//! An account's auto-reply, as the backends keeping one (JMAP, Gmail)
//! agree on it: whether it is on, the window it answers in, and what it
//! answers.

use anyhow::{Result, anyhow};
use chrono::{DateTime, NaiveDate, Utc};
use io_pim::mail::vacation::PimVacation;
use schemars::JsonSchema;
use serde::Serialize;

/// An account's auto-reply.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Vacation {
    /// Whether the auto-reply is sent.
    pub enabled: bool,
    /// When it starts answering, RFC 3339 in UTC, `null` for no start.
    pub start: Option<String>,
    /// When it stops answering, RFC 3339 in UTC, `null` for no end.
    pub end: Option<String>,
    /// The subject of the reply, `null` for the backend's default.
    pub subject: Option<String>,
    /// The plain text body of the reply.
    pub text: Option<String>,
    /// The HTML body of the reply.
    pub html: Option<String>,
}

impl From<PimVacation> for Vacation {
    fn from(vacation: PimVacation) -> Self {
        Self {
            enabled: vacation.enabled,
            start: vacation.start,
            end: vacation.end,
            subject: vacation.subject,
            text: vacation.text,
            html: vacation.html,
        }
    }
}

/// Parses a `--from` or `--to` value: an RFC 3339 date-time, or a bare
/// `YYYY-MM-DD` read as midnight UTC.
pub fn parse_date(value: &str) -> Result<DateTime<Utc>> {
    if let Ok(date) = DateTime::parse_from_rfc3339(value) {
        return Ok(date.with_timezone(&Utc));
    }

    NaiveDate::parse_from_str(value, "%Y-%m-%d")
        .ok()
        .and_then(|date| date.and_hms_opt(0, 0, 0))
        .map(|date| date.and_utc())
        .ok_or_else(|| anyhow!("Invalid date `{value}`: expected RFC 3339 or YYYY-MM-DD"))
}

#[cfg(test)]
mod tests {
    use io_pim::mail::vacation::pim_vacation_date;

    use super::*;

    #[test]
    fn a_date_is_rfc_3339_or_a_bare_day_in_utc() {
        let offset = parse_date("2026-12-24T10:00:00+02:00").unwrap();
        assert_eq!(pim_vacation_date(offset), "2026-12-24T08:00:00Z");

        let day = parse_date("2026-12-24").unwrap();
        assert_eq!(pim_vacation_date(day), "2026-12-24T00:00:00Z");

        assert!(parse_date("24/12/2026").is_err());
    }

    /// The window prints as `start` and `end`, `from` and `to` naming
    /// addresses everywhere else.
    #[test]
    fn the_window_prints_as_start_and_end() {
        let vacation = Vacation {
            enabled: true,
            start: Some(String::from("2026-12-24T00:00:00Z")),
            ..Default::default()
        };

        let json = serde_json::to_value(&vacation).unwrap();
        assert_eq!(json["start"], "2026-12-24T00:00:00Z");
        assert_eq!(json["end"], serde_json::Value::Null);
        assert!(json.get("from").is_none() && json.get("to").is_none());
    }
}
