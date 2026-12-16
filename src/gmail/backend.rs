//! # Gmail backend
//!
//! The Gmail auto-reply in the CLI's own [`crate::unified::email`] types,
//! glue over the io-gmail client [`GmailClient`] wraps.

use anyhow::Result;
use chrono::{DateTime, Utc};
use io_gmail::v1::client::GmailRun;

use crate::{
    gmail::client::GmailClient,
    unified::email::vacation::{Vacation, VacationPatch, date_from_millis},
};

impl GmailClient {
    /// Reads the auto-reply (`settings.getVacation`), its window in UTC.
    pub fn get_vacation(&mut self) -> Result<Vacation> {
        let settings = self.app.gmail_vacation_get(&mut self.session)?;

        Ok(Vacation {
            enabled: settings.enable_auto_reply,
            start: settings.start_time.map(date_from_millis),
            end: settings.end_time.map(date_from_millis),
            subject: settings.response_subject,
            text: settings.response_body_plain_text,
            html: settings.response_body_html,
        })
    }

    /// Changes what `patch` names of the auto-reply and returns it; read
    /// first since `settings.updateVacation` replaces the whole settings.
    pub fn set_vacation(&mut self, patch: VacationPatch) -> Result<Vacation> {
        let mut settings = self.app.gmail_vacation_get(&mut self.session)?;

        if let Some(enabled) = patch.enabled {
            settings.enable_auto_reply = enabled;
        }
        let millis = |date: DateTime<Utc>| date.timestamp_millis().to_string();

        if let Some(from) = patch.from {
            settings.start_time = from.map(millis);
        }
        if let Some(to) = patch.to {
            settings.end_time = to.map(millis);
        }
        if let Some(subject) = patch.subject {
            settings.response_subject = subject;
        }
        if let Some(text) = patch.text {
            settings.response_body_plain_text = text;
        }
        if let Some(html) = patch.html {
            settings.response_body_html = html;
        }

        self.app
            .gmail_vacation_update(&mut self.session, settings)?;

        self.get_vacation()
    }
}
