//! # Microsoft Graph backend
//!
//! The Graph adapter of the unified client, glue over the
//! io-msgraph client [`MsgraphClient`] wraps.
//!
//! Graph is folder-based, and a unified flag maps onto a scalar field of
//! the message, `isRead` or the follow-up flag, or onto its categories.
//! There is no `add_message`: a MIME message Graph creates stays a draft.

use std::{
    collections::{BTreeMap, BTreeSet},
    thread,
    time::Duration,
};

use anyhow::{Context, Error, Result, anyhow};
use chrono::{DateTime, FixedOffset};
use io_msgraph::v1::{
    client::MsgraphRun,
    field::MsgraphField,
    page::MsgraphPage,
    rest::{
        batch::{MsgraphBatchRequest, MsgraphBatchResponse},
        users::{
            mail_folders::{MsgraphMailFolder, list::MsgraphMailFolderListParams},
            messages::{
                MsgraphFlagStatus, MsgraphFollowupFlag, MsgraphImportance, MsgraphMessage,
                MsgraphRecipient,
                list::{MsgraphMessageListParams, MsgraphMessageListResponse},
            },
        },
    },
    send::{MsgraphSendError, path_segment, user_path},
};
use pimalaya_cli::sanitize;
use serde_json::{Value, json};

use crate::{
    error::{
        ErrorCode, ItemError, existing_mailbox, message_not_found, missing_message, unknown_message,
    },
    msgraph::{
        client::{MsgraphClient, names_no_message, refusal_of},
        search,
    },
    unified::email::{
        address::Address,
        envelope::{Envelope, EnvelopePage, normalize_message_id},
        flag::{Flag, FlagOp, IanaFlag},
        mailbox::{Mailbox, MailboxRole},
        outcome::Outcome,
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

/// The sub-requests one `$batch` holds: Graph runs them in parallel and
/// throttles past four concurrent requests per mailbox.
const BATCH_CONCURRENCY: usize = 4;

/// How many times a throttled sub-request is sent again.
const BATCH_RETRIES: usize = 3;

/// The longest `Retry-After` honoured between two tries, in seconds.
const BATCH_MAX_WAIT: u64 = 10;

impl MsgraphClient {
    /// Lists every Graph mail folder as a mailbox named by its path, counted
    /// through `$batch`; one whose count Graph refuses is listed without.
    pub fn list_mailboxes(&mut self, with_counts: bool) -> Result<Outcome<Vec<Mailbox>>> {
        let roles = self.folder_roles()?;
        let mut folders = Vec::new();
        self.list_folders_under(None, "", None, &mut folders)?;

        let requests = match with_counts {
            true => count_requests(&self.session.user_id, &folders)?,
            false => Vec::new(),
        };
        let responses = match requests.is_empty() {
            true => Vec::new(),
            false => self.batch_all(requests.clone())?,
        };

        let mut mailboxes: Vec<Mailbox> = folders
            .into_iter()
            .map(|(name, folder)| {
                let role = roles
                    .iter()
                    .find(|(id, _)| *id == folder.id)
                    .map(|(_, role)| role.clone());
                mailbox_from(name, folder, role, with_counts)
            })
            .collect();
        let errors = counts_from(&mut mailboxes, &requests, responses);

        Ok(Outcome {
            value: mailboxes,
            errors,
        })
    }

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

    /// Resolves the well-known folder names to ids, Graph v1.0 listing
    /// folders without them; a name the mailbox lacks is skipped.
    fn folder_roles(&mut self) -> Result<Vec<(String, MailboxRole)>> {
        let user = user_path(&self.session.user_id)?;
        let requests: Vec<_> = WELL_KNOWN_FOLDERS
            .iter()
            .map(|(name, _)| MsgraphBatchRequest {
                id: name.to_string(),
                method: "GET".into(),
                url: format!("/{user}/mailFolders/{name}?$select=id"),
                ..Default::default()
            })
            .collect();

        let responses = self.batch_all(requests)?;
        roles_from(responses)
    }

    /// Sends `requests` [`BATCH_CONCURRENCY`] at a time, retrying a 429, or
    /// a 5xx to a safe method, after the delay Graph asks for.
    ///
    /// One response per request, one still failing after [`BATCH_RETRIES`]
    /// tries keeping its last error status.
    fn batch_all(
        &mut self,
        mut requests: Vec<MsgraphBatchRequest>,
    ) -> Result<Vec<MsgraphBatchResponse>> {
        let mut done = Vec::with_capacity(requests.len());

        for attempt in 0..=BATCH_RETRIES {
            let (mut answered, retry, wait) =
                batch_round(&requests, attempt < BATCH_RETRIES, |chunk| {
                    let batch = self.app.msgraph_batch(&mut self.session, chunk)?;
                    Ok(batch.response.responses)
                })?;
            done.append(&mut answered);

            if retry.is_empty() {
                break;
            }

            thread::sleep(wait);
            requests = retry;
        }

        Ok(done)
    }

    /// Keeps the ids of `ids` naming a message of the folder `mailbox`,
    /// each once, in the given order, beside the error of each other one.
    ///
    /// Graph message ids are account-wide and its message endpoints take
    /// no folder, so without this a command would act on a message of
    /// another folder.
    fn ids_in_folder<'a>(
        &mut self,
        mailbox: &str,
        ids: &[&'a str],
    ) -> Result<Outcome<Vec<&'a str>>> {
        let user = user_path(&self.session.user_id)?;
        let mut unique: Vec<&str> = Vec::with_capacity(ids.len());
        let mut requests = Vec::with_capacity(ids.len());
        let mut errors = Vec::new();

        for id in ids {
            if unique.contains(id) {
                continue;
            }

            let Ok(segment) = path_segment(id) else {
                errors.push(missing_message(id));
                continue;
            };

            requests.push(MsgraphBatchRequest {
                id: unique.len().to_string(),
                method: "GET".into(),
                url: format!("/{user}/messages/{segment}?$select=id,parentFolderId"),
                ..Default::default()
            });
            unique.push(id);
        }

        if requests.is_empty() {
            return Ok(Outcome {
                value: Vec::new(),
                errors,
            });
        }

        let responses = self.batch_all(requests)?;
        Ok(ids_found(&unique, responses, mailbox).after(errors))
    }

    /// Sends one `$batch` request per id, returning how many succeeded
    /// beside each other one's error.
    fn write_each(
        &mut self,
        ids: &[&str],
        request: impl Fn(String) -> MsgraphBatchRequest,
    ) -> Result<Outcome<usize>> {
        let user = user_path(&self.session.user_id)?;
        let mut requests = Vec::with_capacity(ids.len());

        for (index, id) in ids.iter().enumerate() {
            let mut sub = request(format!("/{user}/messages/{}", path_segment(id)?));
            sub.id = index.to_string();
            requests.push(sub);
        }

        if requests.is_empty() {
            return Ok(Outcome::from(0));
        }

        let responses = self.batch_all(requests)?;
        Ok(written(ids, responses))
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

    /// Applies `flags` to the ids the folder `mailbox` holds, one PATCH
    /// each, returning how many it patched beside each other id's error.
    ///
    /// An empty patch (`$Forwarded` has no Graph field) sends nothing, an
    /// empty PATCH being a wasted request that could still fail.
    pub fn store_flags(
        &mut self,
        mailbox: &str,
        ids: &[&str],
        flags: &[Flag],
        op: FlagOp,
    ) -> Result<Outcome<usize>> {
        let found = self.ids_in_folder(mailbox, ids)?;
        let patch = flag_patch(flags, op);

        if patch == MsgraphMessage::default() {
            return Ok(found.map(|ids| ids.len()));
        }

        let body = serde_json::to_value(&patch).context("Cannot serialize the message patch")?;
        let patched = self.write_each(&found.value, |url| json_request("PATCH", url, &body))?;

        Ok(patched.after(found.errors))
    }

    /// Fetches one message's raw RFC 5322 bytes via `$value`, once a plain
    /// get found it in the folder `mailbox` and read its flags.
    ///
    /// The id names the message account-wide, so a message of another
    /// folder is not found; `$value` carries no `parentFolderId` to check.
    pub fn get_message(
        &mut self,
        mailbox: &str,
        id: &str,
        seen: bool,
    ) -> Result<(Vec<u8>, BTreeSet<Flag>)> {
        let select = "id,parentFolderId,isRead,isDraft,importance,flag,categories";
        let message = self
            .app
            .msgraph_message_get(&mut self.session, id, Some(select), None)
            .map_err(|err| read_error(id, err))?
            .response;
        let folder = message.parent_folder_id.as_deref();
        if !in_folder(folder, mailbox) && !in_folder(folder, &self.resolve_mailbox_id(mailbox)?) {
            return Err(not_in_folder(id, mailbox));
        }

        let raw = self
            .app
            .msgraph_message_get_raw(&mut self.session, id)
            .map_err(|err| read_error(id, err))?
            .response;
        let mut flags = flags_from_message(&message);

        if seen {
            let seen = Flag::from_iana(IanaFlag::Seen);
            flags.insert(seen.clone());
            self.app.msgraph_message_update(
                &mut self.session,
                id,
                &flag_patch(&[seen], FlagOp::Add),
            )?;
        }

        Ok((raw, flags))
    }

    /// Copies the ids the folder `from` holds into `to`, returning how many
    /// it copied beside each other id's error.
    pub fn copy_messages(&mut self, from: &str, to: &str, ids: &[&str]) -> Result<Outcome<usize>> {
        let found = self.ids_in_folder(from, ids)?;
        let body = json!({ "destinationId": to });

        let copied = self.write_each(&found.value, |url| {
            json_request("POST", format!("{url}/copy"), &body)
        })?;

        Ok(copied.after(found.errors))
    }

    /// Moves the ids the folder `from` holds into `to`, returning how many
    /// it moved beside each other id's error.
    ///
    /// Moving into `from` itself leaves them as they are.
    pub fn move_messages(&mut self, from: &str, to: &str, ids: &[&str]) -> Result<Outcome<usize>> {
        let found = self.ids_in_folder(from, ids)?;
        if from == to {
            return Ok(found.map(|ids| ids.len()));
        }

        let body = json!({ "destinationId": to });
        let moved = self.write_each(&found.value, |url| {
            json_request("POST", format!("{url}/move"), &body)
        })?;

        Ok(moved.after(found.errors))
    }

    /// Deletes the ids the folder `mailbox` holds, returning how many it
    /// deleted beside each other id's error.
    ///
    /// From Deleted Items this is a hard delete.
    pub fn delete_messages(&mut self, mailbox: &str, ids: &[&str]) -> Result<Outcome<usize>> {
        let found = self.ids_in_folder(mailbox, ids)?;

        let deleted = self.write_each(&found.value, |url| MsgraphBatchRequest {
            method: "DELETE".into(),
            url,
            ..Default::default()
        })?;

        Ok(deleted.after(found.errors))
    }

    /// Creates the folder `name` at the top, or under `parent`, returning
    /// its id.
    ///
    /// A child is created at the top then moved, io-msgraph creating only
    /// top-level folders; a failed move leaves it there, the error says so.
    /// A namesake, even hidden, is `mailbox-duplicate` before any request.
    pub fn create_mailbox(&mut self, name: &str, parent: Option<&str>) -> Result<String> {
        if let Some(parent) = parent
            && self.holds_child(parent, name)?
        {
            let cause = anyhow!("Microsoft Graph folder `{parent}` holds `{name}`");
            return Err(existing_mailbox(name, cause));
        }

        let folder = MsgraphMailFolder {
            display_name: name.to_string(),
            ..Default::default()
        };

        let created = match self
            .app
            .msgraph_mail_folder_create(&mut self.session, &folder)
        {
            Ok(created) => created.response,
            Err(err) if duplicate_at_top(parent, &err) => {
                return Err(existing_mailbox(name, err));
            }
            Err(err) => return Err(err.into()),
        };
        self.forget_mailboxes();

        let Some(parent) = parent else {
            return Ok(created.id);
        };

        let moved = self
            .app
            .msgraph_mail_folder_move(&mut self.session, &created.id, parent)
            .with_context(|| {
                format!("Folder `{name}` created at the top, not moved under `{parent}`")
            })?
            .response;

        Ok(moved.id)
    }

    /// Whether the folder `parent` holds one named `name`, hidden ones
    /// included, every page read.
    fn holds_child(&mut self, parent: &str, name: &str) -> Result<bool> {
        let params = MsgraphMailFolderListParams {
            top: Some(100),
            include_hidden_folders: Some(true),
            ..Default::default()
        };
        let mut page = self
            .app
            .msgraph_mail_child_folder_list(&mut self.session, parent, &params)?
            .response;

        loop {
            if holds_named(&page.value, name) {
                return Ok(true);
            }

            let Some(next) = page.next_link else {
                return Ok(false);
            };
            page = self.page_get(&next, None)?.response;
        }
    }

    /// Renames the folder `mailbox` to `name`, its parent kept, returning
    /// its unchanged id.
    pub fn rename_mailbox(&mut self, mailbox: &str, name: &str) -> Result<String> {
        let folder = MsgraphMailFolder {
            display_name: name.to_string(),
            ..Default::default()
        };

        self.app
            .msgraph_mail_folder_update(&mut self.session, mailbox, &folder)?;
        self.forget_mailboxes();
        Ok(mailbox.to_string())
    }

    /// Deletes the folder `mailbox` with the messages and the folders it
    /// holds (`DELETE /mailFolders/{id}`).
    pub fn delete_mailbox(&mut self, mailbox: &str) -> Result<()> {
        self.app
            .msgraph_mail_folder_delete(&mut self.session, mailbox)?;
        self.forget_mailboxes();
        Ok(())
    }

    /// Sends a raw RFC 5322 message via `POST /sendMail` (MIME form);
    /// Graph saves it to Sent Items.
    pub fn send_message(&mut self, raw: &[u8]) -> Result<()> {
        self.app.msgraph_mail_send_mime(&mut self.session, raw)?;
        Ok(())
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

/// The failure of a request reading the message `id`: `message-not-found`
/// when Graph knows no such message, Graph's answer kept in `sources`.
fn read_error(id: &str, err: MsgraphSendError) -> anyhow::Error {
    let unknown = err
        .api()
        .is_some_and(|api| names_no_message(api.status, &api.code));

    match unknown {
        true => unknown_message(id, err),
        false => err.into(),
    }
}

/// Whether Graph refused a folder creation as naming a folder it holds:
/// `409 ErrorFolderExists`.
fn names_existing_folder(err: &MsgraphSendError) -> bool {
    err.api()
        .is_some_and(|api| api.status == 409 && api.code == "ErrorFolderExists")
}

/// Whether `err` refusing a create at the top is a duplicate: a folder
/// asked under `parent` is made at the top first, a namesake there no clash.
fn duplicate_at_top(parent: Option<&str>, err: &MsgraphSendError) -> bool {
    parent.is_none() && names_existing_folder(err)
}

/// Whether one of `folders` is named `name`.
fn holds_named(folders: &[MsgraphMailFolder], name: &str) -> bool {
    folders.iter().any(|folder| folder.display_name == name)
}

/// Whether the folder at path `name` is the one sought at `path` (any
/// without one), and whether its `children` lead to `path` and are walked.
fn walk_step(path: Option<&str>, name: &str, children: u64) -> (bool, bool) {
    let prefix = format!("{name}{FOLDER_DELIMITER}");
    let named = path.is_none_or(|path| path == name);
    let nested = children > 0 && path.is_none_or(|path| path.starts_with(&prefix));

    (named, nested)
}

/// Whether a message of the folder `parent_folder_id` is in `folder`.
fn in_folder(parent_folder_id: Option<&str>, folder: &str) -> bool {
    parent_folder_id == Some(folder)
}

/// The `message-not-found` of the message `id` read in the folder
/// `mailbox` that does not hold it.
fn not_in_folder(id: &str, mailbox: &str) -> Error {
    message_not_found(format!("Message `{id}` not found in `{mailbox}`"))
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

/// One round of `$batch` calls over `requests`, [`BATCH_CONCURRENCY`] at a
/// time through `send`: the responses kept, the requests to resend, the wait.
///
/// A part is resent only when `retry`, as [`is_retryable`] says, after the
/// longest delay Graph asks (one second by default), at most
/// [`BATCH_MAX_WAIT`].
fn batch_round(
    requests: &[MsgraphBatchRequest],
    retry: bool,
    mut send: impl FnMut(&[MsgraphBatchRequest]) -> Result<Vec<MsgraphBatchResponse>>,
) -> Result<(
    Vec<MsgraphBatchResponse>,
    Vec<MsgraphBatchRequest>,
    Duration,
)> {
    let mut done = Vec::with_capacity(requests.len());
    let mut again = Vec::new();
    let mut wait = 0;

    for chunk in requests.chunks(BATCH_CONCURRENCY) {
        for response in send(chunk)? {
            let Some(request) = chunk.iter().find(|r| r.id == response.id) else {
                continue;
            };

            if retry && is_retryable(&request.method, response.status) {
                wait = wait.max(response.retry_after().unwrap_or(1));
                again.push(request.clone());
            } else {
                done.push(response);
            }
        }
    }

    Ok((done, again, Duration::from_secs(wait.min(BATCH_MAX_WAIT))))
}

/// Converts one Graph mail folder named `name` into the unified
/// [`Mailbox`] shape, its total left for [`counts_from`] to fill.
///
/// `totalItemCount` counts contacts and events too (deleted ones land in
/// Deleted Items), so only a 0 is a message count; `unreadItemCount`
/// matched the unread messages live, so it is read as is.
fn mailbox_from(
    name: String,
    folder: MsgraphMailFolder,
    role: Option<MailboxRole>,
    with_counts: bool,
) -> Mailbox {
    let total = (with_counts && folder.total_item_count == Some(0)).then_some(0);
    let unread = folder.unread_item_count.filter(|_| with_counts);

    Mailbox {
        id: folder.id,
        name,
        role,
        total,
        unread,
    }
}

/// The `$batch` requests counting the messages of `folders` by `$count`,
/// each under the folder's index; a folder holding no item is not asked.
fn count_requests(
    user_id: &str,
    folders: &[(String, MsgraphMailFolder)],
) -> Result<Vec<MsgraphBatchRequest>> {
    let user = user_path(user_id)?;
    let mut requests = Vec::new();

    for (index, (_, folder)) in folders.iter().enumerate() {
        if folder.total_item_count == Some(0) {
            continue;
        }

        requests.push(MsgraphBatchRequest {
            id: index.to_string(),
            method: "GET".into(),
            url: format!(
                "/{user}/mailFolders/{}/messages?$select=id&$top=1&$count=true",
                path_segment(&folder.id)?,
            ),
            ..Default::default()
        });
    }

    Ok(requests)
}

/// Fills the totals of `mailboxes` from the [`count_requests`] answers; a
/// failed count is `mailbox-unreadable`, both its counts then `null`.
fn counts_from(
    mailboxes: &mut [Mailbox],
    requests: &[MsgraphBatchRequest],
    mut responses: Vec<MsgraphBatchResponse>,
) -> Vec<ItemError> {
    let mut errors = Vec::new();

    for request in requests {
        let Some(index) = request.id.parse::<usize>().ok() else {
            continue;
        };
        let Some(mailbox) = mailboxes.get_mut(index) else {
            continue;
        };

        let response = responses
            .iter()
            .position(|response| response.id == request.id)
            .map(|position| responses.swap_remove(position));

        let count = match response {
            Some(response) => response
                .parse::<MsgraphPage<Value>>()
                .map_err(anyhow::Error::from)
                .and_then(|page| page.count.context("Graph answered no `@odata.count`")),
            None => Err(anyhow!(
                "Graph batch answer holds no response for this count"
            )),
        };

        match count {
            Ok(count) => mailbox.total = Some(count),
            Err(err) => {
                let err = err.context("Cannot count the messages of the folder");
                let mut error = ItemError::new(Some(&mailbox.id), &err);
                error.code = Some(ErrorCode::MailboxUnreadable);
                errors.push(error);
                mailbox.total = None;
                mailbox.unread = None;
            }
        }
    }

    errors
}

/// Reads the well-known folder ids off their `$batch` responses.
///
/// A 404 means the mailbox has no such folder and is skipped; any other
/// failure is an error, a role silently missing sending `-m sent` to
/// Graph as a folder id.
fn roles_from(responses: Vec<MsgraphBatchResponse>) -> Result<Vec<(String, MailboxRole)>> {
    let mut roles = Vec::new();

    for response in responses {
        let Some((name, role)) = WELL_KNOWN_FOLDERS
            .iter()
            .find(|(name, _)| *name == response.id)
        else {
            continue;
        };

        if response.status == 404 {
            continue;
        }

        let folder = response
            .parse::<MsgraphMailFolder>()
            .with_context(|| format!("Cannot resolve the well-known folder `{name}`"))?;
        roles.push((folder.id, role.clone()));
    }

    Ok(roles)
}

/// Keeps the ids whose response names a message of the folder `mailbox`,
/// beside each other id's error, another folder's being not found.
fn ids_found<'a>(
    ids: &[&'a str],
    responses: Vec<MsgraphBatchResponse>,
    mailbox: &str,
) -> Outcome<Vec<&'a str>> {
    let mut outcome = Outcome::from(Vec::with_capacity(ids.len()));

    for (id, response) in ids.iter().zip(answered(ids, responses)) {
        let Some(response) = response else {
            outcome.errors.push(unanswered(id));
            continue;
        };

        if !(200..300).contains(&response.status) {
            outcome.errors.push(part_error(id, response));
            continue;
        }

        match response.parse::<MsgraphMessage>() {
            Ok(message) if message.parent_folder_id.as_deref() == Some(mailbox) => {
                outcome.value.push(*id);
            }
            Ok(_) => outcome.errors.push(missing_message(id)),
            Err(err) => outcome.errors.push(ItemError {
                id: Some(id.to_string()),
                code: Some(ErrorCode::MessageUnreadable),
                error: String::from("Cannot parse the Graph message"),
                sources: vec![err.to_string()],
            }),
        }
    }

    outcome
}

/// Counts the ids of `ids` whose `$batch` response, answered under the
/// id's index, is a success, beside the error of each other id.
fn written(ids: &[&str], responses: Vec<MsgraphBatchResponse>) -> Outcome<usize> {
    let mut outcome = Outcome::from(0);

    for (id, response) in ids.iter().zip(answered(ids, responses)) {
        match response {
            None => outcome.errors.push(unanswered(id)),
            Some(response) if (200..300).contains(&response.status) => outcome.value += 1,
            Some(response) => outcome.errors.push(part_error(id, response)),
        }
    }

    outcome
}

/// The `$batch` responses in the order of `ids`, each answered under its
/// id's index, `None` for one the answer left out.
fn answered(
    ids: &[&str],
    responses: Vec<MsgraphBatchResponse>,
) -> Vec<Option<MsgraphBatchResponse>> {
    let mut answered: Vec<_> = ids.iter().map(|_| None).collect();

    for response in responses {
        if let Some(slot) = response
            .id
            .parse::<usize>()
            .ok()
            .and_then(|i| answered.get_mut(i))
        {
            *slot = Some(response);
        }
    }

    answered
}

/// The item error of the message `id` a `$batch` answer left out.
fn unanswered(id: &str) -> ItemError {
    ItemError {
        id: Some(id.to_owned()),
        code: None,
        error: String::from("Graph batch answer holds no response for this message"),
        sources: Vec::new(),
    }
}

/// The item error of the message `id` a `$batch` part failed on, coded by
/// its status and Graph's `error.code`, both kept in `sources`.
///
/// A 404, or a 400 Graph codes `ErrorInvalidIdMalformed`, is a message not
/// found; any other 400 is a request Graph refused, no missing message.
/// `ErrorQuotaExceeded` or a 507 is a quota refusal, whatever the status.
fn part_error(id: &str, response: MsgraphBatchResponse) -> ItemError {
    let status = response.status;
    let (code, message) = match response.parse::<Value>() {
        Err(MsgraphSendError::Api(err)) => (err.code, err.message),
        _ => (String::new(), String::new()),
    };

    let item_code = match names_no_message(status, &code) {
        true => Some(ErrorCode::MessageNotFound),
        false => refusal_of(status, &code),
    };

    let mut sources = vec![format!("HTTP {status}")];
    if !code.is_empty() {
        sources.push(sanitize::text(&code).into_owned());
    }

    let error = match message.is_empty() {
        true => format!("Graph refused the message with status {status}"),
        false => format!("Graph refused the message: {}", sanitize::text(&message)),
    };

    ItemError {
        id: Some(id.to_owned()),
        code: item_code,
        error,
        sources,
    }
}

/// A `$batch` request with a JSON body.
fn json_request(method: &str, url: String, body: &Value) -> MsgraphBatchRequest {
    MsgraphBatchRequest {
        method: method.into(),
        url,
        headers: BTreeMap::from([("Content-Type".into(), "application/json".into())]),
        body: Some(body.clone()),
        ..Default::default()
    }
}

/// Whether a `$batch` part answered `status` to `method` is worth sending
/// again.
///
/// A throttled one is, whatever the method; one answered a transient server
/// failure only for a safe method, since a write answered 5xx may have landed.
fn is_retryable(method: &str, status: u16) -> bool {
    let transient = matches!(status, 500 | 502 | 503 | 504);
    let safe = matches!(method, "GET" | "HEAD" | "OPTIONS" | "TRACE");

    status == 429 || (transient && safe)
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

/// Builds the PATCH body applying `flags` under `op`: `Set` drives every
/// flag field and replaces `categories`, `Add`/`Remove` touch those named.
fn flag_patch(flags: &[Flag], op: FlagOp) -> MsgraphMessage {
    let mut patch = MsgraphMessage::default();

    match op {
        FlagOp::Set => {
            patch.is_read = Some(flags.iter().any(Flag::is_seen));
            patch.flag = Some(followup(flags.iter().any(Flag::is_flagged)));
            patch.importance = Some(importance(flags.iter().any(Flag::is_important)));
            let categories = flags
                .iter()
                .filter(|flag| flag.iana().is_none())
                .map(|flag| flag.raw().to_string())
                .collect();
            patch.categories = MsgraphField::Set(categories);
        }
        FlagOp::Add => {
            for flag in flags {
                if flag.is_seen() {
                    patch.is_read = Some(true);
                }
                if flag.is_flagged() {
                    patch.flag = Some(followup(true));
                }
                if flag.is_important() {
                    patch.importance = Some(MsgraphImportance::High);
                }
            }
        }
        FlagOp::Remove => {
            for flag in flags {
                if flag.is_seen() {
                    patch.is_read = Some(false);
                }
                if flag.is_flagged() {
                    patch.flag = Some(followup(false));
                }
                if flag.is_important() {
                    patch.importance = Some(MsgraphImportance::Normal);
                }
            }
        }
    }

    patch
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

/// Maps the unified `\Flagged` onto a Graph follow-up flag.
fn followup(flagged: bool) -> MsgraphFollowupFlag {
    let flag_status = if flagged {
        MsgraphFlagStatus::Flagged
    } else {
        MsgraphFlagStatus::NotFlagged
    };
    MsgraphFollowupFlag {
        flag_status: Some(flag_status),
    }
}

/// Maps the unified `$Important` onto a Graph importance.
fn importance(important: bool) -> MsgraphImportance {
    if important {
        MsgraphImportance::High
    } else {
        MsgraphImportance::Normal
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
    use io_msgraph::v1::rest::batch::{MsgraphBatchResponse, MsgraphBatchResponses};
    use serde_json::json;

    use crate::{
        error::{ErrorCode, ItemError},
        msgraph::backend::{
            envelope_from, flag_patch, ids_found, roles_from, well_known_name, written,
        },
        unified::email::{
            flag::{Flag, FlagOp, IanaFlag},
            mailbox::MailboxRole,
        },
    };

    fn response(id: &str, status: u16, body: serde_json::Value) -> MsgraphBatchResponse {
        MsgraphBatchResponse {
            id: id.to_string(),
            status,
            body: Some(body),
            ..Default::default()
        }
    }

    #[test]
    fn a_throttled_role_lookup_fails_rather_than_dropping_the_role() {
        let throttled = vec![
            response("inbox", 200, json!({"id": "f1"})),
            response(
                "archive",
                404,
                json!({"error": {"code": "ErrorItemNotFound"}}),
            ),
            response(
                "sentitems",
                429,
                json!({"error": {"code": "ApplicationThrottled"}}),
            ),
        ];
        let err = roles_from(throttled).unwrap_err();
        assert!(format!("{err:#}").contains("sentitems"), "got: {err:#}");

        let missing_archive = vec![
            response("inbox", 200, json!({"id": "f1"})),
            response(
                "archive",
                404,
                json!({"error": {"code": "ErrorItemNotFound"}}),
            ),
        ];
        let roles = roles_from(missing_archive).unwrap();
        assert_eq!(roles, vec![(String::from("f1"), MailboxRole::Inbox)]);
    }

    #[test]
    fn a_flag_set_clears_the_categories_it_does_not_name() {
        let seen = Flag::from_iana(IanaFlag::Seen);
        let patch = serde_json::to_value(flag_patch(&[seen], FlagOp::Set)).unwrap();
        assert_eq!(patch["categories"], json!([]));
    }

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

    fn codes(errors: &[ItemError]) -> Vec<(Option<&str>, Option<ErrorCode>)> {
        errors
            .iter()
            .map(|error| (error.id.as_deref(), error.code))
            .collect()
    }

    /// Another folder's message, a 404 or a 400 `ErrorInvalidIdMalformed` is
    /// not found; another 400 is refused, a missing part coded `null`.
    #[test]
    fn a_lookup_keeps_the_messages_of_the_folder() {
        let ids = ["in", "elsewhere", "gone", "malformed", "refused", "lost"];
        let responses = vec![
            response("0", 200, json!({"id": "in", "parentFolderId": "trash"})),
            response(
                "1",
                200,
                json!({"id": "elsewhere", "parentFolderId": "inbox"}),
            ),
            response("2", 404, json!({"error": {"code": "ErrorItemNotFound"}})),
            response(
                "3",
                400,
                json!({"error": {"code": "ErrorInvalidIdMalformed"}}),
            ),
            response("4", 400, json!({"error": {"code": "BadRequest"}})),
        ];

        let outcome = ids_found(&ids, responses, "trash");

        assert_eq!(outcome.value, ["in"]);
        assert_eq!(
            codes(&outcome.errors),
            [
                (Some("elsewhere"), Some(ErrorCode::MessageNotFound)),
                (Some("gone"), Some(ErrorCode::MessageNotFound)),
                (Some("malformed"), Some(ErrorCode::MessageNotFound)),
                (Some("refused"), None),
                (Some("lost"), None),
            ]
        );
        assert_eq!(outcome.errors[3].sources, ["HTTP 400", "BadRequest"]);
    }

    /// Each part of a write is counted or coded on its own, the write
    /// carrying on past a refused one.
    #[test]
    fn a_write_counts_each_part_on_its_own() {
        let ids = ["a", "b", "c", "d", "e"];
        let responses = vec![
            response("0", 200, json!({"id": "a"})),
            response("1", 403, json!({"error": {"code": "ErrorAccessDenied"}})),
            response("2", 429, json!({"error": {"code": "ApplicationThrottled"}})),
            response("3", 507, json!({"error": {"code": "ErrorQuotaExceeded"}})),
        ];

        let outcome = written(&ids, responses);

        assert_eq!(outcome.value, 1);
        assert_eq!(
            codes(&outcome.errors),
            [
                (Some("b"), Some(ErrorCode::PermissionDenied)),
                (Some("c"), Some(ErrorCode::RateLimited)),
                (Some("d"), Some(ErrorCode::QuotaExceeded)),
                (Some("e"), None),
            ]
        );
    }

    /// A quota refusal is read before the status: `ErrorQuotaExceeded` sent
    /// as 403, and a 507 with any other code.
    #[test]
    fn a_quota_refusal_is_coded_whatever_its_status() {
        let ids = ["a", "b", "c"];
        let answer = json!({"responses": [
            {
                "id": "0",
                "status": 403,
                "headers": {"Content-Type": "application/json"},
                "body": {"error": {"code": "ErrorQuotaExceeded", "message": "Full"}},
            },
            {
                "id": "1",
                "status": 507,
                "body": {"error": {"code": "ErrorStorageFull", "message": "Full"}},
            },
            {
                "id": "2",
                "status": 403,
                "body": {"error": {"code": "ErrorAccessDenied", "message": "No"}},
            },
        ]});
        let answer: MsgraphBatchResponses = serde_json::from_value(answer).unwrap();

        let outcome = written(&ids, answer.responses);

        assert_eq!(
            codes(&outcome.errors),
            [
                (Some("a"), Some(ErrorCode::QuotaExceeded)),
                (Some("b"), Some(ErrorCode::QuotaExceeded)),
                (Some("c"), Some(ErrorCode::PermissionDenied)),
            ]
        );
    }
}

#[cfg(test)]
mod count_tests {
    use io_msgraph::v1::rest::{
        batch::{MsgraphBatchRequest, MsgraphBatchResponse},
        users::mail_folders::MsgraphMailFolder,
    };
    use serde_json::{Value, json};

    use crate::{
        error::ErrorCode,
        msgraph::backend::{batch_round, count_requests, counts_from, mailbox_from},
    };

    /// A folder of `total` items, `unread` of them unread.
    fn folder(id: &str, total: u64, unread: u64) -> (String, MsgraphMailFolder) {
        let folder = MsgraphMailFolder {
            id: id.into(),
            display_name: id.into(),
            unread_item_count: Some(unread),
            total_item_count: Some(total),
            ..Default::default()
        };
        (id.to_string(), folder)
    }

    /// The answer `id` of a batch, `status` and `body`.
    fn response(id: &str, status: u16, body: Value) -> MsgraphBatchResponse {
        MsgraphBatchResponse {
            id: id.into(),
            status,
            body: Some(body),
            ..Default::default()
        }
    }

    /// `totalItemCount` counts contacts and events too (a test Deleted Items
    /// said 835 for 26 messages), so the total is counted, unread kept.
    #[test]
    fn a_folder_counts_its_messages_not_its_items() {
        let folders = vec![folder("D", 835, 5)];
        let requests = count_requests("me", &folders).unwrap();

        let [request] = requests.as_slice() else {
            panic!("{requests:?}");
        };
        let url = "/me/mailFolders/D/messages?$select=id&$top=1&$count=true";
        assert_eq!(
            (request.method.as_str(), request.url.as_str()),
            ("GET", url)
        );

        let mut mailboxes: Vec<_> = folders
            .into_iter()
            .map(|(name, folder)| mailbox_from(name, folder, None, true))
            .collect();
        let counted = json!({"@odata.count": 26, "value": [{"id": "m1"}]});
        let errors = counts_from(&mut mailboxes, &requests, vec![response("0", 200, counted)]);

        assert!(errors.is_empty(), "{errors:?}");
        assert_eq!(
            (mailboxes[0].total, mailboxes[0].unread),
            (Some(26), Some(5))
        );
    }

    /// A folder whose count Graph refuses is listed without counts beside
    /// its error; a folder holding no item is not asked.
    #[test]
    fn a_refused_count_leaves_the_folder_uncounted() {
        let folders = vec![folder("A", 12, 3), folder("B", 4, 0), folder("E", 0, 0)];
        let requests = count_requests("me", &folders).unwrap();
        let ids: Vec<&str> = requests.iter().map(|r| r.id.as_str()).collect();
        assert_eq!(ids, ["0", "1"]);

        let mut mailboxes: Vec<_> = folders
            .into_iter()
            .map(|(name, folder)| mailbox_from(name, folder, None, true))
            .collect();
        let denied = json!({"error": {"code": "ErrorAccessDenied", "message": "Denied"}});
        let responses = vec![
            response("0", 200, json!({"@odata.count": 10, "value": []})),
            response("1", 403, denied),
        ];
        let errors = counts_from(&mut mailboxes, &requests, responses);

        let counts: Vec<_> = mailboxes.iter().map(|m| (m.total, m.unread)).collect();
        assert_eq!(
            counts,
            [(Some(10), Some(3)), (None, None), (Some(0), Some(0))]
        );

        let [error] = errors.as_slice() else {
            panic!("{errors:?}");
        };
        assert_eq!(error.id.as_deref(), Some("B"));
        assert_eq!(error.code, Some(ErrorCode::MailboxUnreadable));
    }

    /// Without `--counts`, a folder is listed uncounted.
    #[test]
    fn an_uncounted_listing_asks_no_count() {
        let (name, folder) = folder("D", 0, 2);
        let mailbox = mailbox_from(name, folder, None, false);

        assert_eq!((mailbox.total, mailbox.unread), (None, None));
    }

    /// A 5xx batch part is resent only for a safe method (a write may have
    /// landed), a throttled one after its delay, none in the last round.
    #[test]
    fn a_batch_resends_a_5xx_only_to_a_safe_method() {
        let request = |id: &str, method: &str| MsgraphBatchRequest {
            id: id.into(),
            method: method.into(),
            url: format!("/me/messages/{id}"),
            ..Default::default()
        };
        let part = |id: &str, status: u16, wait: &str| {
            let mut part = response(id, status, json!({"error": {"code": "Transient"}}));
            part.headers.insert("Retry-After".into(), wait.into());
            part
        };
        let requests = [
            request("get", "GET"),
            request("copy", "POST"),
            request("delete", "DELETE"),
            request("patch", "PATCH"),
        ];
        let mut sent = Vec::new();

        let (done, again, wait) = batch_round(&requests, true, |chunk| {
            sent.push(chunk.len());
            Ok(vec![
                part("get", 504, "2"),
                part("copy", 504, "0"),
                part("delete", 503, "0"),
                part("patch", 429, "30"),
            ])
        })
        .unwrap();

        assert_eq!(sent, [4]);
        let done: Vec<_> = done.iter().map(|r| (r.id.as_str(), r.status)).collect();
        assert_eq!(done, [("copy", 504), ("delete", 503)]);
        let again: Vec<&str> = again.iter().map(|r| r.id.as_str()).collect();
        assert_eq!(again, ["get", "patch"]);
        assert_eq!(wait.as_secs(), 10);

        let (done, again, _) =
            batch_round(&requests[..1], false, |_| Ok(vec![part("get", 504, "0")])).unwrap();
        assert_eq!(done.len(), 1);
        assert!(again.is_empty());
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
    use io_msgraph::v1::{
        rest::users::mail_folders::MsgraphMailFolder,
        send::{MsgraphApiError, MsgraphSendError},
    };

    use crate::{
        error::{ErrorCode, existing_mailbox},
        msgraph::backend::{
            duplicate_at_top, holds_named, in_folder, not_in_folder, read_error, walk_step,
        },
    };

    /// Graph's answer `status` coded `code`.
    fn refused(status: u16, code: &str) -> MsgraphSendError {
        MsgraphSendError::from(MsgraphApiError {
            status,
            code: code.into(),
            message: String::from("Refused"),
            ..Default::default()
        })
    }

    /// Another folder's message is `message-not-found` though Graph ids are
    /// account-wide, as on IMAP and JMAP, the error naming the mailbox.
    #[test]
    fn a_read_of_a_message_another_folder_holds_is_not_found() {
        assert!(in_folder(Some("I"), "I"));
        assert!(!in_folder(Some("I"), "S"));
        assert!(!in_folder(None, "I"));

        let err = not_in_folder("m1", "sentitems");
        let code = pimalaya_cli::error::code_of::<ErrorCode>(&err);
        assert_eq!(code, Some(ErrorCode::MessageNotFound), "{err}");
        assert_eq!(err.to_string(), "Message `m1` not found in `sentitems`");
    }

    /// An id Graph knows no message by is `message-not-found`, another
    /// refusal kept as it is.
    #[test]
    fn a_read_of_an_unknown_id_is_not_found() {
        let err = read_error("m9", refused(404, "ErrorItemNotFound"));
        let code = pimalaya_cli::error::code_of::<ErrorCode>(&err);
        assert_eq!(code, Some(ErrorCode::MessageNotFound), "{err}");

        let err = read_error("m9", refused(500, "ErrorInternalServerError"));
        let code = pimalaya_cli::error::code_of::<ErrorCode>(&err);
        assert_ne!(code, Some(ErrorCode::MessageNotFound), "{err}");
    }

    /// A namesake at the top or under the parent is `mailbox-duplicate`, one
    /// at the top of a folder asked under a parent is not.
    #[test]
    fn a_create_of_an_existing_folder_is_a_duplicate() {
        let exists = refused(409, "ErrorFolderExists");
        assert!(duplicate_at_top(None, &exists));
        assert!(!duplicate_at_top(Some("I"), &exists));
        assert!(!duplicate_at_top(None, &refused(409, "Conflict")));

        let err = existing_mailbox("Kid", exists);
        let code = pimalaya_cli::error::code_of::<ErrorCode>(&err);
        assert_eq!(code, Some(ErrorCode::MailboxDuplicate), "{err:#}");

        let kid = MsgraphMailFolder {
            id: String::from("K"),
            display_name: String::from("Kid"),
            ..Default::default()
        };
        let folders = [kid];
        assert!(holds_named(&folders, "Kid"));
        assert!(!holds_named(&folders, "Other"));
    }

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
