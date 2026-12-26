//! # Envelope list
//!
//! The `envelope list` command, listing one page of a mailbox, and the
//! cells of an envelope the listings of the raw commands print.

use std::collections::BTreeSet;

use anyhow::Result;
use chrono::{DateTime, FixedOffset, Local};
use clap::{Parser, value_parser};
use io_pim::{capability::PimCapability, mail::envelope::PimEnvelopeListParams, run::PimRun};
use io_pim_backends::BackendKind;
use pimalaya_cli::{clap::args::PageTokenArg, printer::Printer, sanitize};

use crate::{
    error::item::partial_when,
    session::Session,
    unified::{
        email::{address::Address, envelope::Envelope, flag::Flag},
        envelope::output::{EnvelopeListOutput, Rows},
        mailbox::arg::MailboxArg,
        run::{self, unified},
    },
};

/// List the envelopes of a mailbox, most recent first.
///
/// `envelope search` is the same listing with a filter and a sort.
///
/// A message the listing cannot read is an entry of `errors`, the rest
/// of the page still listed; the command then exits 3.
#[derive(Debug, Parser)]
pub struct EnvelopeListCommand {
    #[command(flatten)]
    pub mailbox: MailboxArg,
    /// Page number, starting at 1, which holds the most recent
    /// envelopes.
    #[arg(long, short = 'p')]
    #[arg(value_name = "N", default_value = "1", conflicts_with = "page_token")]
    #[arg(value_parser = value_parser!(u32).range(1..))]
    pub page: u32,
    /// Maximum number of envelopes per page.
    ///
    /// Omitted, the configured `envelope.list.page-size` answers, and 25
    /// is the hard fallback.
    #[arg(long = "page-size", short = 's')]
    #[arg(value_name = "N")]
    pub page_size: Option<u32>,
    #[command(flatten)]
    pub page_token: PageTokenArg,
    /// Render recipients instead of senders, which is what a sent
    /// mailbox wants.
    #[arg(long, short)]
    pub recipient: bool,
    /// Tell which envelopes carry an attachment, which on some backends
    /// costs one extra lookup per envelope.
    #[arg(long = "has-attachment")]
    pub has_attachment: bool,
}

/// The cells of an envelope's line, sanitized: its id, its flags, its date,
/// its senders' names and its subject.
pub fn envelope_cells(env: &Envelope, datetime_fmt: &str, local_tz: bool) -> [String; 5] {
    [
        sanitize::text(&env.id).into_owned(),
        format_flags(&env.flags, env.has_attachment),
        format_date(env.date, datetime_fmt, local_tz),
        sanitize::text(&format_names(&env.from)).into_owned(),
        sanitize::text(env.subject.as_deref().unwrap_or_default()).into_owned(),
    ]
}

/// Renders the flags as four fixed columns: `*` unread, `R` answered, `!`
/// flagged, `@` attachment, a blank otherwise or when unknown.
pub fn format_flags(flags: &BTreeSet<Flag>, has_attachment: Option<bool>) -> String {
    let marks = [
        (!flags.iter().any(Flag::is_seen), '*'),
        (flags.iter().any(Flag::is_answered), 'R'),
        (flags.iter().any(Flag::is_flagged), '!'),
        (has_attachment == Some(true), '@'),
    ];

    marks
        .into_iter()
        .map(|(on, mark)| if on { mark } else { ' ' })
        .collect()
}

/// Renders the display names of addresses, comma-separated, the email
/// standing for a nameless one.
pub fn format_names(addrs: &[Address]) -> String {
    addrs
        .iter()
        .map(|a| match &a.name {
            Some(name) if !name.is_empty() => name.as_str(),
            _ => a.email.as_str(),
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// Renders addresses as a comma-separated list of `Name <email>`, or the
/// bare email when it has no name.
#[cfg(feature = "imap")]
pub fn format_addresses(addrs: &[Address]) -> String {
    addrs
        .iter()
        .map(|a| match &a.name {
            Some(name) if !name.is_empty() => format!("{name} <{}>", a.email),
            _ => a.email.clone(),
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// Renders a date with a chrono `strftime` format, in the local timezone
/// when asked for, nothing without one.
pub fn format_date(date: Option<DateTime<FixedOffset>>, fmt: &str, local_tz: bool) -> String {
    match date {
        None => String::new(),
        Some(date) if local_tz => date.with_timezone(&Local).format(fmt).to_string(),
        Some(date) => date.format(fmt).to_string(),
    }
}

impl EnvelopeListCommand {
    /// Lists one page of envelopes of the mailbox, its alias resolved,
    /// most recent first.
    pub fn execute(self, printer: &mut impl Printer, session: &mut Session) -> Result<()> {
        let capabilities = [PimCapability::EnvelopeList];
        unified(session, &capabilities, false, |opened| {
            let page = run::page(self.page, self.page_token.token.as_deref())?;
            opened.reach(&capabilities)?;

            let account = &opened.account;
            let size = self.page_size.unwrap_or(account.envelopes_list_page_size());
            let size = Some(size).filter(|size| *size > 0);
            let mailbox = self.mailbox.resolve(account);
            let params = PimEnvelopeListParams {
                mailbox: &mailbox,
                page,
                size,
                attachment: self.has_attachment,
            };

            let kind = opened.served(&[PimCapability::EnvelopeList]);

            let listing = opened.run(&[PimCapability::EnvelopeList], |app, backends| {
                app.envelope_list(backends, &params)
            })?;

            let backend = kind.map(BackendKind::name);
            let account = &opened.account;
            let rows = Rows {
                datetime_fmt: account.datetime_fmt(),
                local_tz: account.datetime_local_tz(),
                recipient: self.recipient,
            };
            let name = opened.account.name().to_string();
            let output =
                EnvelopeListOutput::new(name, backend, mailbox, (page, size), rows, listing);
            printer.out(&output)?;
            partial_when(&output.errors)
        })
    }
}
