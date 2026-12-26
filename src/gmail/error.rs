//! # Gmail error
//!
//! Codes what Gmail refused, and reads a refusal into the result a `gmail`
//! command prints.

use io_gmail::v1::{
    history_poll::GmailHistoryPollError,
    send::{GmailApiError, GmailSendError},
};

use crate::error::{code::ErrorCode, refusal::Refusal};

/// The code of a Gmail refusal in an error chain, as [`refusal_of`] reads
/// it.
pub(crate) fn refusal_code(cause: &(dyn std::error::Error + 'static)) -> Option<ErrorCode> {
    refusal_of(send_error(cause)?.api()?)
}

/// The Gmail exchange error `cause` is, a history poll round's included.
///
/// The round's variant is transparent, so the chain never shows that
/// exchange error as a cause of its own.
fn send_error<'a>(cause: &'a (dyn std::error::Error + 'static)) -> Option<&'a GmailSendError> {
    match cause.downcast_ref::<GmailHistoryPollError>() {
        Some(GmailHistoryPollError::Send(err)) => Some(err),
        Some(_) => None,
        None => cause.downcast_ref::<GmailSendError>(),
    }
}

/// The code of what Gmail refused: a rate limit (429, or a 403 naming one)
/// or the daily quota is `rate-limited`, another 403 `permission-denied`.
pub(crate) fn refusal_of(err: &GmailApiError) -> Option<ErrorCode> {
    if err.is_rate_limited() || is_daily_limit(err) {
        Some(ErrorCode::RateLimited)
    } else if err.status == 403 {
        Some(ErrorCode::PermissionDenied)
    } else {
        None
    }
}

/// Whether Google refused the daily quota, by reason or message; the
/// unauthenticated daily limit aside, which a missing credential meets.
fn is_daily_limit(err: &GmailApiError) -> bool {
    let text: String = err
        .message
        .chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect();
    let named = text.contains("dailylimit") || text.contains("perday");

    err.has_reason("dailyLimitExceeded") || (named && !text.contains("unauthenticated"))
}

/// The refusal of a Gmail error in a chain: status, first reason (else the
/// canonical status) and message.
pub(crate) fn refusal(cause: &(dyn std::error::Error + 'static)) -> Option<Refusal> {
    let err = send_error(cause)?.api()?;
    let reason = err.reasons.first().or(err.google_status.as_ref());

    Some(Refusal {
        status: Some(err.status),
        reason: reason.cloned(),
        message: err.message.clone(),
        code: None,
        retry_after: err.retry_after.map(|delay| delay.as_secs()),
    })
}

#[cfg(test)]
mod tests {
    use anyhow::Error;
    use io_gmail::v1::send::{GmailApiError, GmailSendError};

    use crate::error::{code::ErrorCode, report};

    fn refused(status: u16, reason: &str) -> Error {
        let err = GmailApiError {
            status,
            message: String::from("Refused"),
            reasons: vec![reason.into()],
            ..Default::default()
        };
        let err = GmailSendError::Api(Box::new(err));
        Error::from(err).context("Cannot list Gmail labels")
    }

    /// A rate limit codes `rate-limited`, another 403 `permission-denied`,
    /// the rest uncoded.
    #[test]
    fn a_whole_refusal_is_coded() {
        let code = |status, reason| report::code(&refused(status, reason));

        assert_eq!(code(429, "rateLimitExceeded"), Some(ErrorCode::RateLimited));
        assert_eq!(
            code(403, "userRateLimitExceeded"),
            Some(ErrorCode::RateLimited)
        );
        assert_eq!(
            code(403, "insufficientPermissions"),
            Some(ErrorCode::PermissionDenied)
        );
        assert_eq!(code(500, "backendError"), None);
    }

    /// A daily quota is a rate limit as the family codes it, though
    /// waiting a minute does not lift it, where it was `permission-denied`.
    #[test]
    fn a_daily_limit_is_rate_limited() {
        let code = |status, reason| report::code(&refused(status, reason));

        assert_eq!(
            code(403, "dailyLimitExceeded"),
            Some(ErrorCode::RateLimited)
        );
    }

    /// A history poll round refused reads as the exchange it wraps: both
    /// variants are transparent, so the chain never shows that exchange.
    #[test]
    fn a_history_poll_refusal_is_coded_and_read() {
        use io_gmail::v1::history_poll::GmailHistoryPollError;

        use crate::{error::refusal::refusal_of, gmail::error::refusal};

        let err = GmailApiError {
            status: 429,
            message: String::from("Refused"),
            reasons: vec![String::from("rateLimitExceeded")],
            ..Default::default()
        };
        let err = GmailHistoryPollError::Send(GmailSendError::Api(Box::new(err)));
        let err = Error::from(err).context("Cannot poll");

        assert_eq!(report::code(&err), Some(ErrorCode::RateLimited));
        let refusal = refusal_of(&[refusal], &err).expect("refusal read");
        assert_eq!(refusal.status, Some(429));
        assert_eq!(refusal.reason.as_deref(), Some("rateLimitExceeded"));
    }
}
