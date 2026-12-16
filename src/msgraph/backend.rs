//! # Microsoft Graph backend
//!
//! The Graph adapter of the unified client, glue over the
//! io-msgraph client [`MsgraphClient`] wraps.
//!
//! Graph is folder-based, and a unified flag reads from a scalar field of
//! the message, `isRead` or the follow-up flag, or from its categories.

use std::collections::BTreeSet;

use anyhow::Result;
use chrono::{DateTime, FixedOffset};
use io_msgraph::v1::{
    client::MsgraphRun,
    rest::users::{
        mail_folders::{MsgraphMailFolder, list::MsgraphMailFolderListParams},
        messages::{
            MsgraphFlagStatus, MsgraphImportance, MsgraphMessage, MsgraphRecipient,
            list::{MsgraphMessageListParams, MsgraphMessageListResponse},
        },
    },
};

use crate::{
    msgraph::{client::MsgraphClient, search},
    unified::email::{
        address::Address,
        envelope::{Envelope, EnvelopePage, normalize_message_id},
        flag::{Flag, IanaFlag},
        mailbox::MailboxRole,
        search::{query::SearchEmailsQuery, sort::eval::sort_envelopes},
    },
};

/// OData `$select` for envelope listing: the message fields backing the
/// unified [`Envelope`], returned in one round-trip.
const ENVELOPE_SELECT: &str = "id,subject,from,toRecipients,sentDateTime,receivedDateTime,isRead,isDraft,hasAttachments,internetMessageId,importance,flag,categories";

/// The well-known folder names carrying a special-use role, a stable Graph
/// contract accepted in place of a folder id.
const WELL_KNOWN_FOLDERS: [(&str, MailboxRole); 6] = [
    ("inbox", MailboxRole::Inbox),
    ("sentitems", MailboxRole::Sent),
    ("drafts", MailboxRole::Drafts),
    ("deleteditems", MailboxRole::Trash),
    ("junkemail", MailboxRole::Junk),
    ("archive", MailboxRole::Archive),
];

/// The largest page Graph serves of a message listing (`$top`), asked for
/// when the whole listing is wanted.
const MESSAGES_MAX_TOP: u32 = 1000;

/// The levels of a nested folder's name are joined with it, as on Gmail.
const FOLDER_DELIMITER: char = '/';

impl MsgraphClient {
    /// Appends the folders under `parent` (the top when `None`) to
    /// `out`, each followed by its own children, every page read.
    ///
    /// With `path`, only the folder named by that path is appended, and
    /// only the folders whose path leads to it are walked. A next link
    /// off Graph's origin is refused before any request.
    pub(super) fn list_folders_under(
        &mut self,
        parent: Option<&str>,
        prefix: &str,
        path: Option<&str>,
        out: &mut Vec<(String, MsgraphMailFolder)>,
    ) -> Result<()> {
        let params = MsgraphMailFolderListParams {
            top: Some(100),
            ..Default::default()
        };
        let mut page = match parent {
            Some(id) => {
                self.app
                    .msgraph_mail_child_folder_list(&mut self.session, id, &params)?
                    .response
            }
            None => {
                self.app
                    .msgraph_mail_folder_list(&mut self.session, &params)?
                    .response
            }
        };

        loop {
            for folder in page.value {
                let name = format!("{prefix}{}", folder.display_name);
                let id = folder.id.clone();
                let children = folder.child_folder_count.unwrap_or(0);
                let (named, nested) = walk_step(path, &name, children);
                let prefix = format!("{name}{FOLDER_DELIMITER}");

                if named {
                    out.push((name, folder));
                }

                if nested {
                    self.list_folders_under(Some(&id), &prefix, path, out)?;
                }
            }

            let Some(next) = page.next_link else {
                return Ok(());
            };
            page = self.page_get(&next, None)?.response;
        }
    }

    /// Lists envelopes from the `mailbox` folder, page 1 the most recent,
    /// through `$skip`; without a page size, every page is read.
    ///
    /// Graph answers a next link after an exactly full last page too, so
    /// one message past the page is asked: a page follows when it exists.
    pub fn list_envelopes(
        &mut self,
        mailbox: &str,
        page: Option<u32>,
        page_size: Option<u32>,
        _with_attachment: bool,
    ) -> Result<EnvelopePage> {
        let (top, skip) = envelope_window(page, page_size);

        let params = MsgraphMessageListParams {
            top: Some(top),
            skip,
            select: Some(ENVELOPE_SELECT),
            ..Default::default()
        };
        let response = self
            .app
            .msgraph_message_list(&mut self.session, Some(mailbox), &params)?
            .response;

        let (messages, more) = match page_size {
            Some(size) if top > size => page_cut(response.value, 0, size as usize),
            Some(_) => (response.value, response.next_link.is_some()),
            None => (self.messages_to_the_end(response)?, false),
        };

        let envelopes = messages.into_iter().map(envelope_from).collect();
        Ok(EnvelopePage { envelopes, more })
    }

    /// Searches the `mailbox` folder through KQL `$search`, a lone
    /// `message-id` clause through `$filter` on `internetMessageId`.
    ///
    /// Graph refuses `$skip` and `$orderby` beside `$search`, so the links
    /// reach one message past the page, sorted locally (newest first, Graph
    /// answering by relevance); without a page size, every page is read.
    pub fn search_envelopes(
        &mut self,
        mailbox: &str,
        query: Option<&SearchEmailsQuery>,
        page: Option<u32>,
        page_size: Option<u32>,
        with_attachment: bool,
    ) -> Result<EnvelopePage> {
        let sort = query.and_then(|query| query.sort.as_deref());

        let Some(filter) = query.and_then(|query| query.filter.as_ref()) else {
            let mut listed = self.list_envelopes(mailbox, page, page_size, with_attachment)?;
            sort_envelopes(&mut listed.envelopes, sort);
            return Ok(listed);
        };

        let (search, odata_filter) = match search::message_id_filter(filter) {
            Some(odata_filter) => (None, Some(odata_filter)),
            None => (Some(search::filter_to_search(filter)?), None),
        };

        let window = search_window(page, page_size);
        let top = search_top(window);

        let params = MsgraphMessageListParams {
            top: Some(top),
            select: Some(ENVELOPE_SELECT),
            search: search.as_deref(),
            filter: odata_filter.as_deref(),
            ..Default::default()
        };
        let response = self
            .app
            .msgraph_message_list(&mut self.session, Some(mailbox), &params)?
            .response;

        let (messages, more) = match window {
            Some((start, end)) => {
                let messages = messages_past(response, end, |link| self.messages_next_page(link))?;
                page_cut(messages, start, end)
            }
            None => (self.messages_to_the_end(response)?, false),
        };

        let mut envelopes: Vec<Envelope> = messages.into_iter().map(envelope_from).collect();
        sort_envelopes(&mut envelopes, sort);

        Ok(EnvelopePage { envelopes, more })
    }

    /// The messages of `response` and of every page its next links lead
    /// to.
    fn messages_to_the_end(
        &mut self,
        mut response: MsgraphMessageListResponse,
    ) -> Result<Vec<MsgraphMessage>> {
        let mut messages = Vec::new();

        loop {
            messages.append(&mut response.value);

            let Some(next) = response.next_link else {
                return Ok(messages);
            };

            response = self.messages_next_page(&next)?;
        }
    }

    /// Follows one message paging link.
    ///
    /// A link off Graph's origin is refused before any request, so the
    /// bearer token never leaves it.
    fn messages_next_page(&mut self, link: &str) -> Result<MsgraphMessageListResponse> {
        Ok(self.page_get(link, None)?.response)
    }
}

/// The well-known folder name carrying `role`, `None` for a role no
/// well-known folder carries.
pub(super) fn well_known_name(role: &MailboxRole) -> Option<&'static str> {
    WELL_KNOWN_FOLDERS
        .iter()
        .find(|(_, known)| known == role)
        .map(|(name, _)| *name)
}

/// Whether the folder at path `name` is the one sought at `path` (any
/// without one), and whether its `children` lead to `path` and are walked.
fn walk_step(path: Option<&str>, name: &str, children: u64) -> (bool, bool) {
    let prefix = format!("{name}{FOLDER_DELIMITER}");
    let named = path.is_none_or(|path| path == name);
    let nested = children > 0 && path.is_none_or(|path| path.starts_with(&prefix));

    (named, nested)
}

/// The `$top` and `$skip` of page `page` (from 1) of `page_size` messages,
/// one past the page; without a page size, the largest page from the first.
fn envelope_window(page: Option<u32>, page_size: Option<u32>) -> (u32, Option<u32>) {
    let page = page.unwrap_or(1).max(1);

    match page_size {
        Some(size) => (
            size.saturating_add(1).min(MESSAGES_MAX_TOP),
            Some((page - 1) * size),
        ),
        None => (MESSAGES_MAX_TOP, None),
    }
}

/// The window of the 1-indexed page `page` of `page_size` messages: its
/// first index and the index past it, `None` without a page size.
fn search_window(page: Option<u32>, page_size: Option<u32>) -> Option<(usize, usize)> {
    page_size.map(|size| {
        let start = (page.unwrap_or(1).max(1) as usize - 1).saturating_mul(size as usize);
        (start, start.saturating_add(size as usize))
    })
}

/// The `$top` of a search reading `window`: one message past it, at most
/// the largest page.
fn search_top(window: Option<(usize, usize)>) -> u32 {
    match window {
        Some((_, end)) => u32::try_from(end.saturating_add(1))
            .map_or(MESSAGES_MAX_TOP, |top| top.min(MESSAGES_MAX_TOP)),
        None => MESSAGES_MAX_TOP,
    }
}

/// The items of `items` in the window `start..end`, and whether one past
/// it was read, a page then following.
fn page_cut<T>(mut items: Vec<T>, start: usize, end: usize) -> (Vec<T>, bool) {
    let more = items.len() > end;
    items.truncate(end);
    (items.split_off(start.min(items.len())), more)
}

/// The messages of `response` and of the pages its next links lead to,
/// read through `next` until more than `end` are read or no link is left.
fn messages_past(
    mut response: MsgraphMessageListResponse,
    end: usize,
    mut next: impl FnMut(&str) -> Result<MsgraphMessageListResponse>,
) -> Result<Vec<MsgraphMessage>> {
    let mut messages = Vec::new();

    loop {
        messages.append(&mut response.value);

        if messages.len() > end {
            return Ok(messages);
        }
        let Some(link) = response.next_link else {
            return Ok(messages);
        };
        response = next(&link)?;
    }
}

/// Folds a Graph message into the unified [`Envelope`] shape. `size` is
/// `None`, Graph's message resource carrying no raw size.
///
/// `in_reply_to` stays empty: Graph keeps In-Reply-To in
/// `internetMessageHeaders` alone, which a listing does not select.
pub(crate) fn envelope_from(message: MsgraphMessage) -> Envelope {
    let flags = flags_from_message(&message);
    let message_id = message
        .internet_message_id
        .as_deref()
        .and_then(normalize_message_id);
    let date = message
        .sent_date_time
        .as_deref()
        .and_then(parse_rfc3339)
        .or_else(|| {
            message
                .received_date_time
                .as_deref()
                .and_then(parse_rfc3339)
        });
    let from = message.from.map(address_from).into_iter().collect();
    let to = message
        .to_recipients
        .into_option()
        .into_iter()
        .flatten()
        .map(address_from)
        .collect();

    Envelope {
        id: message.id,
        message_id,
        in_reply_to: Vec::new(),
        flags,
        subject: message.subject,
        from,
        to,
        date,
        size: None,
        has_attachment: message.has_attachments,
    }
}

/// Derives the unified flag set from a Graph message's scalar fields and
/// categories.
fn flags_from_message(message: &MsgraphMessage) -> BTreeSet<Flag> {
    let mut flags = BTreeSet::new();

    if message.is_read == Some(true) {
        flags.insert(Flag::from_iana(IanaFlag::Seen));
    }
    if matches!(
        message.flag.as_ref().and_then(|flag| flag.flag_status),
        Some(MsgraphFlagStatus::Flagged)
    ) {
        flags.insert(Flag::from_iana(IanaFlag::Flagged));
    }
    if message.importance == Some(MsgraphImportance::High) {
        flags.insert(Flag::from_iana(IanaFlag::Important));
    }
    if message.is_draft == Some(true) {
        flags.insert(Flag::from_iana(IanaFlag::Draft));
    }
    for category in message.categories.as_option().into_iter().flatten() {
        flags.insert(Flag::from_raw(category.clone()));
    }

    flags
}

/// Converts a Graph recipient into a unified [`Address`].
fn address_from(recipient: MsgraphRecipient) -> Address {
    Address {
        name: recipient.email_address.name,
        email: recipient.email_address.address.unwrap_or_default(),
    }
}

/// Parses the RFC 3339 timestamp Graph reports a date with.
fn parse_rfc3339(raw: &str) -> Option<DateTime<FixedOffset>> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    DateTime::parse_from_rfc3339(trimmed).ok()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use crate::{
        msgraph::backend::{envelope_from, well_known_name},
        unified::email::mailbox::MailboxRole,
    };

    /// Graph gives no size of the raw message, so an envelope prints it
    /// `null`, where it printed `0`, an empty message's size.
    #[test]
    fn an_envelope_size_graph_does_not_give_is_null() {
        let message = serde_json::from_value(json!({"id": "m1"})).unwrap();
        let envelope = serde_json::to_value(envelope_from(message)).unwrap();
        assert_eq!(envelope["size"], serde_json::Value::Null, "{envelope}");
    }

    #[test]
    fn a_role_reads_as_its_well_known_name() {
        assert_eq!(well_known_name(&MailboxRole::Trash), Some("deleteditems"));
        assert_eq!(well_known_name(&MailboxRole::Sent), Some("sentitems"));
        assert_eq!(well_known_name(&MailboxRole::All), None);
    }
}

#[cfg(test)]
mod page_tests {
    use io_msgraph::v1::rest::users::messages::{MsgraphMessage, list::MsgraphMessageListResponse};

    use crate::msgraph::backend::{
        MESSAGES_MAX_TOP, envelope_window, messages_past, page_cut, search_top, search_window,
    };

    /// A page of `ids`, with the next link Graph answers after an exactly
    /// full last page too.
    fn page(ids: &[&str], link: bool) -> MsgraphMessageListResponse {
        let value = ids
            .iter()
            .map(|id| MsgraphMessage {
                id: id.to_string(),
                ..Default::default()
            })
            .collect();
        let next = "https://graph.microsoft.com/v1.0/me/messages?$skiptoken=x";

        MsgraphMessageListResponse {
            value,
            next_link: link.then(|| next.to_string()),
            ..Default::default()
        }
    }

    fn ids(messages: &[MsgraphMessage]) -> Vec<&str> {
        messages.iter().map(|m| m.id.as_str()).collect()
    }

    /// Five messages five a page: one message past the page is asked, so an
    /// exactly full last page has no next one, whatever link Graph sends.
    #[test]
    fn an_exactly_full_last_page_has_no_next() {
        assert_eq!(envelope_window(Some(1), Some(5)), (6, Some(0)));
        assert_eq!(envelope_window(Some(3), Some(2)), (3, Some(4)));
        assert_eq!(envelope_window(None, None), (MESSAGES_MAX_TOP, None));

        let listed = page(&["1", "2", "3", "4", "5"], true).value;
        let (messages, more) = page_cut(listed, 0, 5);
        assert_eq!(ids(&messages), ["1", "2", "3", "4", "5"]);
        assert!(!more);

        let (messages, more) = page_cut(page(&["1", "2", "3"], true).value, 0, 2);
        assert_eq!(ids(&messages), ["1", "2"]);
        assert!(more);
    }

    /// A search reads one message past its page through the links, so an
    /// exactly full last page has no next one either.
    #[test]
    fn a_search_page_reads_one_message_past_it() {
        let window = search_window(Some(1), Some(2));
        assert_eq!(window, Some((0, 2)));
        assert_eq!(search_top(window), 3);
        assert_eq!(search_top(search_window(Some(2), Some(2))), 5);
        assert_eq!(search_top(None), MESSAGES_MAX_TOP);

        let mut links = Vec::new();
        let messages = messages_past(page(&["1", "2"], true), 2, |link| {
            links.push(link.to_string());
            Ok(page(&[], false))
        })
        .unwrap();
        assert_eq!(links.len(), 1);
        let (messages, more) = page_cut(messages, 0, 2);
        assert_eq!(ids(&messages), ["1", "2"]);
        assert!(!more);

        let last = page(&["1", "2", "3", "4"], false);
        let messages = messages_past(last, 4, |_| unreachable!("no link to follow")).unwrap();
        let (messages, more) = page_cut(messages, 2, 4);
        assert_eq!(ids(&messages), ["3", "4"]);
        assert!(!more);

        let full = page(&["1", "2", "3", "4", "5"], true);
        let messages = messages_past(full, 4, |_| unreachable!("read past the page")).unwrap();
        let (messages, more) = page_cut(messages, 2, 4);
        assert_eq!(ids(&messages), ["3", "4"]);
        assert!(more);
    }
}

#[cfg(test)]
mod read_tests {
    use crate::msgraph::backend::walk_step;

    /// A path lists only the folders leading to it, never one off the path;
    /// without a path every folder is listed and walked.
    #[test]
    fn a_path_walks_only_the_folders_leading_to_it() {
        let path = Some("Projets/Alpha");
        assert_eq!(walk_step(path, "Other", 20), (false, false));
        assert_eq!(walk_step(path, "Projets", 1), (false, true));
        assert_eq!(walk_step(path, "Projets/Alpha", 0), (true, false));
        assert_eq!(walk_step(path, "Projets/Alphabet", 2), (false, false));

        assert_eq!(walk_step(None, "Other", 20), (true, true));
        assert_eq!(walk_step(None, "Other", 0), (true, false));

        assert_eq!(walk_step(Some("a/b"), "a/b", 0), (true, false));
        assert_eq!(walk_step(Some("a/b"), "a", 1), (false, true));
    }
}
