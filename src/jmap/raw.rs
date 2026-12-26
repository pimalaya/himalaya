//! # Raw JMAP calls
//!
//! `Foo/query` chained into `Foo/get`, `Foo/get` alone and a one-object
//! `Foo/set`, each answer kept as sent: protocol commands print the server's
//! payload rather than re-serialize it (pimalaya-cli output.md,
//! *Protocol commands are raw-faithful*).
//!
//! The paging and not-found rules their listings print by.

use anyhow::{Context, Result};
use io_jmap::{
    client::JmapRun,
    rfc8620::{
        JMAP_CORE_CAPABILITY,
        error::JmapMethodError,
        request::{JmapRequest, JmapResponse},
    },
    rfc8621::{
        JMAP_MAIL_CAPABILITY, email_submission::JMAP_SUBMISSION_CAPABILITY,
        vacation_response::JMAP_VACATION_RESPONSE_CAPABILITY,
    },
};
use serde::Serialize;
use serde_json::{Map, Value, json};

use crate::{
    error::{code::ErrorCode, item::ItemError},
    jmap::cli::JmapRaw,
};

/// One answer of a raw listing, as the server sent it.
#[derive(Clone, Debug, Default)]
pub struct JmapRawList {
    /// The objects of the `Foo/get` `list`.
    pub list: Vec<Value>,
    /// The ids the `Foo/get` did not find (`notFound`).
    pub not_found: Vec<String>,
    /// The other keys of both answers, the `ids` and `accountId` they
    /// repeat left out.
    pub rest: Map<String, Value>,
}

/// Runs `<object>/query` with `args`, its ids chained into `<object>/get`.
pub fn query(
    client: &mut JmapRaw<'_>,
    object: &str,
    args: Map<String, Value>,
) -> Result<JmapRawList> {
    let account = account_id(client)?;
    let calls = query_calls(object, &account, args);
    let answers = send(client, object, calls)?;
    Ok(query_list(answers))
}

/// Runs `<object>/get` on `ids`, on every object of its type when `None`.
pub fn get(client: &mut JmapRaw<'_>, object: &str, ids: Option<&[String]>) -> Result<JmapRawList> {
    get_with(client, object, ids, Map::new())
}

/// Runs `<object>/get` on `ids` with the further arguments `args`
/// (`fetchTextBodyValues`).
pub fn get_with(
    client: &mut JmapRaw<'_>,
    object: &str,
    ids: Option<&[String]>,
    args: Map<String, Value>,
) -> Result<JmapRawList> {
    let account = account_id(client)?;
    let calls = get_calls(object, &account, ids, args);
    let get = send(client, object, calls)?.into_iter().next();
    Ok(listed(get.unwrap_or_default()))
}

/// The answer of a `Foo/set` creating one object, as the server sent it.
#[derive(Clone, Debug, Default)]
pub struct JmapRawCreated {
    /// The object created, the properties the server set (`id` among
    /// them), `None` when it was not created.
    pub created: Option<Value>,
    /// Why the object was not created (`notCreated`), as the server sent
    /// it.
    pub not_created: Option<Value>,
    /// The other keys of the answer, `accountId` and the maps left out:
    /// `oldState` and `newState`.
    pub rest: Map<String, Value>,
}

/// Runs `<object>/set` creating `create` under the creation id `key`.
pub fn create(
    client: &mut JmapRaw<'_>,
    object: &str,
    key: &str,
    create: Value,
) -> Result<JmapRawCreated> {
    let account = account_id(client)?;
    let args = json!({"accountId": account, "create": {key: create}});
    let calls = vec![(format!("{object}/set"), args, String::from("s"))];

    let set = send(client, object, calls)?
        .into_iter()
        .next()
        .unwrap_or_default();

    Ok(split_set(set, key))
}

/// The item error of each id a get's server did not find, coded `code`.
pub(crate) fn not_found_errors(ids: Vec<String>, code: ErrorCode) -> Vec<ItemError> {
    let error = |id| ItemError {
        id: Some(id),
        code: Some(code),
        error: String::from("The JMAP server found no object with this id"),
        sources: Vec::new(),
    };

    ids.into_iter().map(error).collect()
}

/// Whether a page follows: below the `total`, else while the page came back
/// full; never for a page size of 0.
pub(crate) fn query_page_follows(total: Option<u64>, listed: usize, page: u64, size: u64) -> bool {
    if size == 0 {
        return false;
    }

    match total {
        Some(total) => page.max(1).saturating_mul(size) < total,
        None => listed as u64 >= size,
    }
}

/// The calls of a raw query: `<object>/query` with `args` on `account`,
/// its ids chained into `<object>/get`.
fn query_calls(
    object: &str,
    account: &str,
    mut args: Map<String, Value>,
) -> Vec<(String, Value, String)> {
    args.insert(String::from("accountId"), json!(account));

    let query = format!("{object}/query");
    let get = json!({
        "accountId": account,
        "#ids": {"resultOf": "q", "name": query, "path": "/ids"},
    });

    vec![
        (query, Value::Object(args), String::from("q")),
        (format!("{object}/get"), get, String::from("g")),
    ]
}

/// The listing of a raw query's two answers: the `Foo/get` split by
/// [`listed`], the other keys of the `Foo/query` beside its own.
fn query_list(answers: Vec<Map<String, Value>>) -> JmapRawList {
    let mut answers = answers.into_iter();
    let query = answers.next().unwrap_or_default();
    let get = answers.next().unwrap_or_default();

    let mut list = listed(get);
    for (key, value) in query {
        if key != "ids" && key != "accountId" {
            list.rest.insert(key, value);
        }
    }

    list
}

/// The call of a raw get: `<object>/get` on `ids` of `account`, `ids`
/// null when `None`, beside the further arguments `args`.
fn get_calls(
    object: &str,
    account: &str,
    ids: Option<&[String]>,
    mut args: Map<String, Value>,
) -> Vec<(String, Value, String)> {
    args.insert(String::from("accountId"), json!(account));
    args.insert(String::from("ids"), json!(ids));

    vec![(
        format!("{object}/get"),
        Value::Object(args),
        String::from("g"),
    )]
}

/// Splits the answer of a `Foo/set` creating `key`: what was created or
/// not, the rest without `accountId` and the maps of other objects.
fn split_set(mut set: Map<String, Value>, key: &str) -> JmapRawCreated {
    let mut take = |name: &str| match set.remove(name) {
        Some(Value::Object(mut map)) => map.remove(key),
        _ => None,
    };
    let created = take("created");
    let not_created = take("notCreated");

    set.remove("accountId");
    for name in ["updated", "destroyed", "notUpdated", "notDestroyed"] {
        set.remove(name);
    }

    JmapRawCreated {
        created,
        not_created,
        rest: set,
    }
}

/// Splits a `Foo/get` answer into its list, its ids not found and the
/// rest.
fn listed(mut get: Map<String, Value>) -> JmapRawList {
    let list = match get.remove("list") {
        Some(Value::Array(list)) => list,
        _ => Vec::new(),
    };
    let not_found = match get.remove("notFound") {
        Some(Value::Array(ids)) => ids
            .into_iter()
            .filter_map(|id| id.as_str().map(String::from))
            .collect(),
        _ => Vec::new(),
    };
    get.remove("accountId");

    JmapRawList {
        list,
        not_found,
        rest: get,
    }
}

/// The account the mail capability names in the session.
fn account_id(client: &JmapRaw<'_>) -> Result<String> {
    let session = client.state.session.as_ref().context("No JMAP session")?;
    let account = session.account_for(JMAP_MAIL_CAPABILITY)?;
    Ok(String::from(account))
}

/// Sends `calls` as one request and returns each answer's arguments, in
/// order; a method answering `error` fails the whole listing with it.
fn send(
    client: &mut JmapRaw<'_>,
    object: &str,
    calls: Vec<(String, Value, String)>,
) -> Result<Vec<Map<String, Value>>> {
    let request = raw_request(object, calls);
    let response = client.app.jmap_raw(client.state, request)?;
    answers(response)
}

/// The request of `calls` on `object`, using the core and mail
/// capabilities and the one `object` lives under, if any.
fn raw_request(object: &str, calls: Vec<(String, Value, String)>) -> JmapRequest {
    let mut using = vec![
        JMAP_CORE_CAPABILITY.to_string(),
        JMAP_MAIL_CAPABILITY.to_string(),
    ];
    if matches!(object, "EmailSubmission" | "Identity") {
        using.push(JMAP_SUBMISSION_CAPABILITY.to_string());
    }
    if object == "VacationResponse" {
        using.push(JMAP_VACATION_RESPONSE_CAPABILITY.to_string());
    }

    JmapRequest {
        using,
        method_calls: calls,
        created_ids: None,
    }
}

/// The arguments of each answer of `response`, in order; a method
/// answering `error` fails them all with its error.
fn answers(response: JmapResponse) -> Result<Vec<Map<String, Value>>> {
    let mut answers = Vec::new();
    for (name, args, call_id) in response.method_responses {
        if name == "error" {
            let err: JmapMethodError = serde_json::from_str(args.get())
                .with_context(|| format!("Cannot read the error of JMAP call `{call_id}`"))?;
            return Err(err.into());
        }

        let args = serde_json::from_str(args.get())
            .with_context(|| format!("Cannot read the answer to JMAP call `{call_id}`"))?;
        answers.push(args);
    }

    Ok(answers)
}

/// The arguments of a `Foo/query` asking for its `total`: `filter` and
/// `sort` when given, and the window of `limit` ids from `position`.
pub fn query_args<F: Serialize, S: Serialize>(
    filter: Option<F>,
    sort: Option<S>,
    position: u64,
    limit: u64,
) -> Result<Map<String, Value>> {
    let mut args = Map::new();
    if let Some(filter) = filter {
        args.insert(String::from("filter"), serde_json::to_value(filter)?);
    }
    if let Some(sort) = sort {
        args.insert(String::from("sort"), serde_json::to_value(sort)?);
    }
    args.insert(String::from("position"), json!(position));
    args.insert(String::from("limit"), json!(limit));
    args.insert(String::from("calculateTotal"), json!(true));
    Ok(args)
}

#[cfg(test)]
mod tests {
    use io_jmap::rfc8620::{error::JmapMethodError, request::JmapResponse};
    use serde_json::{Map, Value, json};

    use crate::{
        error::code::ErrorCode,
        jmap::raw::{
            answers, get_calls, listed, not_found_errors, query_calls, query_list,
            query_page_follows, raw_request, split_set,
        },
    };

    /// The arguments of each answer of the response `body`.
    fn answered(body: Value) -> anyhow::Result<Vec<Map<String, Value>>> {
        let response: JmapResponse = serde_json::from_value(body).unwrap();
        answers(response)
    }

    /// The method calls of `calls`, as the request carries them.
    fn sent(calls: Vec<(String, Value, String)>) -> Value {
        serde_json::to_value(raw_request("Email", calls)).unwrap()["methodCalls"].clone()
    }

    /// A query runs on the account, its ids chained into the get.
    #[test]
    fn a_query_chains_its_ids_into_the_get() {
        let mut args = Map::new();
        args.insert(String::from("limit"), json!(10));

        let calls = sent(query_calls("Email", "a1", args));
        let get = json!({"accountId": "a1", "#ids": {"resultOf": "q", "name": "Email/query", "path": "/ids"}});
        let expected = json!([
            ["Email/query", {"accountId": "a1", "limit": 10}, "q"],
            ["Email/get", get, "g"],
        ]);
        assert_eq!(calls, expected);
    }

    /// The objects print as sent beside the query's keys, `notFound` kept
    /// apart for the item errors.
    #[test]
    fn a_query_keeps_what_the_server_sent() {
        let answer = json!({"methodResponses": [
            ["Email/query", {"accountId": "a1", "queryState": "q1", "canCalculateChanges": false, "position": 0, "ids": ["e1", "e2"], "total": 5}, "q"],
            ["Email/get", {"accountId": "a1", "state": "s1", "list": [{"id": "e1", "x-vendor": 1}], "notFound": ["e2"]}, "g"],
        ], "sessionState": "s"});

        let list = query_list(answered(answer).unwrap());

        assert_eq!(list.list, [json!({"id": "e1", "x-vendor": 1})]);
        assert_eq!(list.not_found, ["e2"]);
        let rest = json!({"queryState": "q1", "canCalculateChanges": false, "position": 0, "total": 5, "state": "s1"});
        assert_eq!(Value::Object(list.rest), rest);
    }

    /// A vacation response is asked under its own capability, an identity or
    /// a submission under the submission one, an email under neither.
    #[test]
    fn a_vacation_response_get_names_its_capability() {
        let using = |object| raw_request(object, Vec::new()).using;

        let vacation = "urn:ietf:params:jmap:vacationresponse".to_string();
        let submission = "urn:ietf:params:jmap:submission".to_string();
        assert!(using("VacationResponse").contains(&vacation));
        assert!(using("Identity").contains(&submission));
        assert!(using("EmailSubmission").contains(&submission));

        let email = using("Email");
        assert!(!email.contains(&vacation) && !email.contains(&submission));
    }

    /// A get carries its further arguments beside its ids, the emails kept
    /// as sent.
    #[test]
    fn a_get_with_body_values_keeps_the_emails_as_sent() {
        let mut args = Map::new();
        args.insert(String::from("fetchTextBodyValues"), json!(true));
        let ids = [String::from("e1"), String::from("e2")];

        let calls = sent(get_calls("Email", "a1", Some(&ids), args));
        let call = json!({"accountId": "a1", "ids": ["e1", "e2"], "fetchTextBodyValues": true});
        assert_eq!(calls, json!([["Email/get", call, "g"]]));

        let email = json!({"id": "e1", "bodyValues": {}, "x-vendor": 1});
        let answer = json!({"methodResponses": [
            ["Email/get", {"accountId": "a1", "state": "s1", "list": [email], "notFound": ["e2"]}, "g"],
        ], "sessionState": "s"});
        let get = answered(answer).unwrap().remove(0);

        let list = listed(get);
        assert_eq!(list.list, [email]);
        assert_eq!(list.not_found, ["e2"]);
    }

    /// A method answering `error` fails the listing with that error.
    #[test]
    fn a_method_error_fails_the_listing() {
        let answer = json!({"methodResponses": [
            ["error", {"type": "forbidden"}, "g"],
        ], "sessionState": "s"});

        let err = answered(answer).unwrap_err();
        assert!(err.downcast_ref::<JmapMethodError>().is_some(), "{err:?}");
    }

    /// A get without ids sends `ids` null, and keeps each object as sent,
    /// the answer's other keys but `accountId` beside them.
    #[test]
    fn a_get_without_ids_asks_for_every_object() {
        let calls = sent(get_calls("Identity", "a1", None, Map::new()));
        let call = json!({"accountId": "a1", "ids": null});
        assert_eq!(calls, json!([["Identity/get", call, "g"]]));

        let identity = json!({"id": "i1", "email": "a@x.org", "x-vendor": 1});
        let answer = json!({"methodResponses": [
            ["Identity/get", {"accountId": "a1", "state": "s1", "list": [identity], "notFound": []}, "g"],
        ], "sessionState": "s"});

        let list = listed(answered(answer).unwrap().remove(0));
        assert_eq!(list.list, [identity]);
        assert_eq!(Value::Object(list.rest), json!({"state": "s1"}));
    }

    /// A create keeps the object as the server set it and the set's states,
    /// or what the server answered for the object it did not create.
    #[test]
    fn a_create_keeps_what_the_server_set() {
        let created = json!({"accountId": "a1", "oldState": "1", "newState": "2", "created": {"e1": {"id": "s1", "undoStatus": "pending", "x-vendor": 1}}});
        let refused = json!({"accountId": "a1", "newState": "2", "notCreated": {"e1": {"type": "forbiddenFrom"}}});
        let object = |value: Value| match value {
            Value::Object(map) => map,
            _ => unreachable!(),
        };

        let set = split_set(object(created), "e1");
        let expected = json!({"id": "s1", "undoStatus": "pending", "x-vendor": 1});
        assert_eq!(set.created, Some(expected));
        assert_eq!(set.not_created, None);
        let states = json!({"oldState": "1", "newState": "2"});
        assert_eq!(Value::Object(set.rest), states);

        let set = split_set(object(refused), "e1");
        assert_eq!(set.created, None);
        assert_eq!(set.not_created, Some(json!({"type": "forbiddenFrom"})));
    }

    /// The `jmap` queries page the same way: below the query's total, else
    /// after a full page, never at a page size of 0.
    #[test]
    fn a_query_page_follows_below_its_total() {
        assert!(query_page_follows(Some(3), 2, 1, 2));
        assert!(!query_page_follows(Some(2), 2, 1, 2));
        assert!(!query_page_follows(Some(4), 2, 2, 2));
        assert!(query_page_follows(None, 2, 1, 2));
        assert!(!query_page_follows(None, 1, 1, 2));
        assert!(!query_page_follows(Some(5), 0, 1, 0));
    }

    /// Each `get` command reports an id the server did not find as an item
    /// error under its own code.
    #[test]
    fn a_get_reports_each_id_not_found_under_its_code() {
        let codes = [
            ErrorCode::MessageNotFound,
            ErrorCode::MailboxNotFound,
            ErrorCode::ThreadNotFound,
            ErrorCode::IdentityNotFound,
            ErrorCode::SubmissionNotFound,
        ];

        for code in codes {
            let errors = not_found_errors(vec![String::from("bogus")], code);
            let found: Vec<_> = errors.iter().map(|e| (e.id.as_deref(), e.code)).collect();
            assert_eq!(found, [(Some("bogus"), Some(code))]);
        }
    }
}
