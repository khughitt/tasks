//! Invocation-relative time windows for record selection.

use crate::error::{Error, Result};
use crate::model::Status;
use time::format_description::well_known::Rfc3339;
use time::{Date, Duration, OffsetDateTime};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum WhenExpr {
    Date(Date),
    Instant(OffsetDateTime),
    Relative(Duration),
    Now,
    Unbounded,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DateField {
    Created,
    Updated,
    Completed,
    Closed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TimeMode {
    List,
    Periodic,
    OpenOnly,
    Ready,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PoolOverride {
    Default,
    DoneOnly,
    DoneOrDropped,
}

impl PoolOverride {
    pub(crate) fn includes(self, status: Status, default: bool) -> bool {
        match self {
            Self::Default => default,
            Self::DoneOnly => status == Status::Done,
            Self::DoneOrDropped => matches!(status, Status::Done | Status::Dropped),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct TimeWindow {
    pub field: DateField,
    pub lower: Option<OffsetDateTime>,
    pub upper: Option<OffsetDateTime>,
}

impl DateField {
    pub(crate) const ALL: [Self; 4] = [Self::Created, Self::Updated, Self::Completed, Self::Closed];

    pub(crate) fn parse(value: &str) -> Result<Self> {
        Self::ALL
            .into_iter()
            .find(|field| field.as_str() == value)
            .ok_or_else(|| Error::Validation(format!("invalid --date-field {value:?}")))
    }

    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Created => "created",
            Self::Updated => "updated",
            Self::Completed => "completed",
            Self::Closed => "closed",
        }
    }
}

pub(crate) fn parse_when(value: &str) -> Result<WhenExpr> {
    let invalid = || {
        Error::Validation(format!(
            "invalid time bound {value:?}: expected YYYY-MM-DD, RFC3339 with explicit offset and up to 9 fractional digits, positive <n>h/<n>d/<n>w, now, or unbounded"
        ))
    };
    match value {
        "now" => return Ok(WhenExpr::Now),
        "unbounded" => return Ok(WhenExpr::Unbounded),
        "none" => {
            return Err(Error::Validation(
                "none selects absent field values. Use unbounded to disable a time bound.".into(),
            ));
        }
        _ => {}
    }
    let bytes = value.as_bytes();
    if let [year @ .., b'-', a, b, b'-', c, d] = bytes
        && year.len() == 4
        && year.iter().chain([a, b, c, d]).all(u8::is_ascii_digit)
    {
        return crate::time::calendar_day(value)
            .map(WhenExpr::Date)
            .map_err(|_| invalid());
    }
    if bytes.get(10) == Some(&b'T') {
        let suffix = bytes.get(19..).ok_or_else(invalid)?;
        let offset = if let Some(fraction) = suffix.strip_prefix(b".") {
            let digits = fraction.iter().take_while(|d| d.is_ascii_digit()).count();
            if !(1..=9).contains(&digits) {
                return Err(invalid());
            }
            &fraction[digits..]
        } else {
            suffix
        };
        if !matches!(offset, b"Z" | [b'+' | b'-', _, _, b':', _, _]) {
            return Err(invalid());
        }
        return OffsetDateTime::parse(value, &Rfc3339)
            .map(WhenExpr::Instant)
            .map_err(|_| invalid());
    }
    let (digits, hours_per_unit) = match bytes {
        [digits @ .., b'h'] => (digits, 1),
        [digits @ .., b'd'] => (digits, 24),
        [digits @ .., b'w'] => (digits, 168),
        _ if value == "0" => (bytes, 1),
        _ => return Err(invalid()),
    };
    if digits.is_empty() || !digits.iter().all(u8::is_ascii_digit) {
        return Err(invalid());
    }
    if digits.iter().all(|digit| *digit == b'0') {
        return Err(Error::Validation(format!(
            "zero time bound {value:?}: use now for the current instant or unbounded to disable the bound"
        )));
    }
    if digits[0] == b'0' {
        return Err(invalid());
    }
    let count = value[..digits.len()]
        .parse::<u32>()
        .map_err(|_| invalid())?;
    let max_hours = crate::periodic::MAX_DAYS * 24;
    if count > max_hours / hours_per_unit {
        return Err(Error::Validation(format!(
            "time bound {value:?} exceeds the {} day limit",
            crate::periodic::MAX_DAYS
        )));
    }
    Ok(WhenExpr::Relative(Duration::hours(i64::from(
        count * hours_per_unit,
    ))))
}

impl WhenExpr {
    fn bound(self, now: OffsetDateTime, end: bool) -> Result<Option<OffsetDateTime>> {
        let instant = match self {
            Self::Date(date) if end => date
                .next_day()
                .map(|next| next.midnight().assume_utc())
                .ok_or_else(|| {
                    Error::Validation(format!(
                        "--until {date} extends beyond the supported date range"
                    ))
                })?,
            Self::Date(date) => date.midnight().assume_utc(),
            Self::Instant(instant) => instant,
            Self::Relative(duration) => now.checked_sub(duration).ok_or_else(|| {
                Error::Validation(
                    "relative time bound extends beyond the supported date range".into(),
                )
            })?,
            Self::Now => now,
            Self::Unbounded => return Ok(None),
        };
        Ok(Some(instant))
    }
}

impl TimeWindow {
    pub(crate) fn resolve(
        since: Option<WhenExpr>,
        until: Option<WhenExpr>,
        date_field: Option<&str>,
        now: OffsetDateTime,
    ) -> Result<Option<Self>> {
        let lower = since.unwrap_or(WhenExpr::Unbounded).bound(now, false)?;
        let upper = until.unwrap_or(WhenExpr::Unbounded).bound(now, true)?;
        if lower.is_none() && upper.is_none() {
            return if date_field.is_some() {
                Err(Error::Validation(
                    "--date-field requires an active --since or --until bound".into(),
                ))
            } else {
                Ok(None)
            };
        }
        if let (Some(lower), Some(upper)) = (lower, upper)
            && lower >= upper
        {
            return Err(Error::Validation(format!(
                "--since ({lower}) must be before --until ({upper})"
            )));
        }
        let field = date_field
            .map(DateField::parse)
            .transpose()?
            .unwrap_or(DateField::Updated);
        Ok(Some(Self {
            field,
            lower,
            upper,
        }))
    }

    pub(crate) fn validate_for_mode(
        &self,
        mode: TimeMode,
        explicit_statuses: &[Status],
    ) -> Result<PoolOverride> {
        let (pool, compatible) = match self.field {
            DateField::Created | DateField::Updated => return Ok(PoolOverride::Default),
            DateField::Completed => (PoolOverride::DoneOnly, &[Status::Done][..]),
            DateField::Closed => (
                PoolOverride::DoneOrDropped,
                &[Status::Done, Status::Dropped][..],
            ),
        };
        let field = self.field.as_str();
        if mode == TimeMode::OpenOnly {
            return Err(Error::Validation(format!(
                "--date-field {field} is unavailable with --parked, --pending, or --deferred"
            )));
        }
        if !explicit_statuses.is_empty()
            && !explicit_statuses
                .iter()
                .any(|status| compatible.contains(status))
        {
            let statuses = explicit_statuses
                .iter()
                .map(|s| s.as_str())
                .collect::<Vec<_>>()
                .join(", ");
            return Err(Error::Validation(format!(
                "--date-field {field} is incompatible with --status {statuses}"
            )));
        }
        if mode == TimeMode::List && explicit_statuses.is_empty() {
            Ok(pool)
        } else {
            Ok(PoolOverride::Default)
        }
    }

    pub(crate) fn matches(
        &self,
        status: Status,
        created: &str,
        updated: &str,
        completed: Option<&str>,
        closed: Option<&str>,
    ) -> bool {
        effective_timestamp(self.field, status, created, updated, completed, closed)
            .and_then(|stamp| crate::time::parse(stamp).ok())
            .is_some_and(|stamp| {
                self.lower.is_none_or(|lower| stamp >= lower)
                    && self.upper.is_none_or(|upper| stamp < upper)
            })
    }
}

fn effective_timestamp<'a>(
    field: DateField,
    status: Status,
    created: &'a str,
    updated: &'a str,
    completed: Option<&'a str>,
    closed: Option<&'a str>,
) -> Option<&'a str> {
    match (field, status) {
        (DateField::Created, _) => Some(created),
        (DateField::Updated, _) => Some(updated),
        (DateField::Completed, Status::Done) => completed,
        (DateField::Closed, Status::Done) => closed.or(completed),
        (DateField::Closed, Status::Dropped) => closed,
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use time::format_description::well_known::Rfc3339;

    const STAMP: &str = "2026-12-08T12:00:00Z";

    fn window(
        since: Option<&str>,
        until: Option<&str>,
        field: Option<&str>,
    ) -> Result<Option<TimeWindow>> {
        TimeWindow::resolve(
            since.map(parse_when).transpose()?,
            until.map(parse_when).transpose()?,
            field,
            OffsetDateTime::parse("2026-12-08T12:00:00.750Z", &Rfc3339).unwrap(),
        )
    }

    #[test]
    fn parses_supported_bound_forms() {
        for value in [
            "2026-11-30",
            "2024-02-29",
            "2026-11-30T10:00:00Z",
            "2026-11-30T10:00:00-05:00",
            "2026-11-30T10:00:00+02:30",
            "2026-12-08T12:00:00.5Z",
            "2h",
            "5d",
            "2w",
            "876000h",
            "36500d",
            "5214w",
            "now",
            "unbounded",
        ] {
            assert!(parse_when(value).is_ok(), "{value}");
        }
        assert_eq!(
            parse_when("2h").unwrap(),
            WhenExpr::Relative(Duration::hours(2))
        );
        assert_eq!(
            parse_when("2026-11-30T10:00:00-05:00").unwrap(),
            parse_when("2026-11-30T15:00:00Z").unwrap()
        );
    }

    #[test]
    fn rejects_malformed_bounds() {
        for value in ["0", "0h", "0d", "0w", "00d", "none"] {
            let message = parse_when(value).unwrap_err().to_string();
            assert!(message.contains("unbounded"), "{message}");
        }
        let message = parse_when("none").unwrap_err().to_string();
        assert!(message.contains("absent field"), "{message}");
        for value in [
            "07d",
            "-1d",
            "1.5h",
            "2H",
            "5D",
            "1 d",
            "30m",
            "60s",
            "1y",
            "h",
            "d",
            "w",
            "",
            "2026-11",
            "2026-1-5",
            "2026-02-30",
            "2026-11-30T12:00:00",
            "2026-11-30 12:00:00Z",
            "2026-11-30t12:00:00Z",
            "2026-11-30T12:00:00z",
            "2026-12-08T12:00:00.0000000001Z",
            "2026-12-08T12:00:00.Z",
            "876001h",
            "36501d",
            "5215w",
        ] {
            assert!(parse_when(value).is_err(), "{value}");
        }
    }

    #[test]
    fn resolves_inclusive_and_exclusive_boundaries_at_full_precision() {
        for (since, until, stamp, expected) in [
            (None, Some("now"), STAMP, true),
            (Some("now"), None, STAMP, false),
            (None, Some("2026-12-08T12:00:00.000000001Z"), STAMP, true),
            (Some("2h"), None, "2026-12-08T10:00:00Z", false),
            (Some("2h"), None, "2026-12-08T10:00:01Z", true),
            (Some("7d"), Some("2h"), "2026-12-01T12:00:00Z", false),
            (Some("7d"), Some("2h"), "2026-12-01T12:00:01Z", true),
            (Some("7d"), Some("2h"), "2026-12-08T10:00:00Z", true),
            (Some("7d"), Some("2h"), "2026-12-08T10:00:01Z", false),
            (
                Some("2026-11-01"),
                Some("2026-11-30"),
                "2026-11-01T00:00:00Z",
                true,
            ),
            (
                Some("2026-11-01"),
                Some("2026-11-30"),
                "2026-11-30T23:59:59Z",
                true,
            ),
            (
                Some("2026-11-01"),
                Some("2026-11-30"),
                "2026-12-01T00:00:00Z",
                false,
            ),
        ] {
            let window = window(since, until, None).unwrap().unwrap();
            assert_eq!(
                window.matches(Status::Todo, STAMP, stamp, None, None),
                expected,
                "{since:?} {until:?} {stamp}"
            );
        }
    }

    #[test]
    fn checks_resolved_ranges_and_requires_active_bound_for_field() {
        for (lower, upper) in [
            ("2026-12-01", "2026-11-30"),
            ("2h", "7d"),
            ("2h", "2h"),
            ("now", "now"),
        ] {
            assert!(matches!(
                window(Some(lower), Some(upper), None),
                Err(Error::Validation(_))
            ));
        }
        assert!(window(Some("2026-11-30"), Some("2026-11-30"), None).is_ok());
        assert!(window(None, Some("9999-12-31"), None).is_err());
        assert!(window(None, None, Some("closed")).is_err());
        assert!(window(Some("unbounded"), None, Some("closed")).is_err());
        assert_eq!(window(Some("unbounded"), None, None).unwrap(), None);
    }

    #[test]
    fn closure_fields_use_legacy_done_fallback_and_preserve_eligibility() {
        let closed = window(Some("2026-12-08"), None, Some("closed"))
            .unwrap()
            .unwrap();
        let done = window(Some("2026-12-08"), None, Some("completed"))
            .unwrap()
            .unwrap();
        assert!(closed.matches(Status::Done, STAMP, STAMP, Some(STAMP), None));
        assert!(done.matches(Status::Done, STAMP, STAMP, Some(STAMP), None));
        assert!(!closed.matches(
            Status::Done,
            STAMP,
            STAMP,
            Some(STAMP),
            Some("2026-12-07T12:00:00Z")
        ));
        assert!(!closed.matches(Status::Done, STAMP, STAMP, None, None));
        assert!(!closed.matches(Status::Dropped, STAMP, STAMP, Some(STAMP), None));
        assert!(closed.matches(Status::Dropped, STAMP, STAMP, None, Some(STAMP)));
        assert!(!closed.matches(Status::Todo, STAMP, STAMP, Some(STAMP), Some(STAMP)));
        assert_eq!(
            done.validate_for_mode(TimeMode::List, &[]).unwrap(),
            PoolOverride::DoneOnly
        );
        assert_eq!(
            closed.validate_for_mode(TimeMode::List, &[]).unwrap(),
            PoolOverride::DoneOrDropped
        );
        assert_eq!(
            done.validate_for_mode(TimeMode::List, &[Status::Todo, Status::Done])
                .unwrap(),
            PoolOverride::Default
        );
        assert!(
            closed
                .validate_for_mode(TimeMode::List, &[Status::Todo, Status::Dropped])
                .is_ok()
        );
        assert!(
            closed
                .validate_for_mode(TimeMode::List, &[Status::Moved])
                .is_err()
        );
        assert!(
            done.validate_for_mode(TimeMode::Periodic, &[Status::Dropped])
                .is_err()
        );
        for bound in [done, closed] {
            assert!(bound.validate_for_mode(TimeMode::OpenOnly, &[]).is_err());
            for mode in [TimeMode::Ready, TimeMode::Periodic] {
                assert_eq!(
                    bound.validate_for_mode(mode, &[]).unwrap(),
                    PoolOverride::Default
                );
            }
        }
    }
}
