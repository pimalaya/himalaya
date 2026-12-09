//! # JMAP query
//!
//! The hidden `jmap query` command, a raw method-calls array sent as one
//! JMAP request, as it is written: the former form of `jmap request`,
//! kept for the scripts written against it.

use std::{
    fmt,
    io::{BufRead, stdin},
};

use anyhow::{Context, Result, bail};
use clap::Parser;
use io_jmap::{
    client::JmapRun,
    rfc8620::{JMAP_CORE_CAPABILITY, request::JmapRequest},
    rfc8621::JMAP_MAIL_CAPABILITY,
};
use pimalaya_cli::{printer::Printer, session::check_stdin};
use schemars::JsonSchema;
use serde::Serialize;
use serde_json::Value;

use crate::{error::ErrorCode, jmap::client::JmapClient};

/// Send a raw JMAP method-calls array and print the responses.
///
/// The argument is the request's JSON array of method call tuples, as in
/// `'[["Mailbox/query", {"filter": {"role": "inbox"}}, "c0"]]'`, read
/// from stdin when it is `-` or absent.
///
/// An `accountId` is injected into each call's arguments when it names
/// none itself.
#[derive(Debug, Parser)]
pub struct JmapQueryCommand {
    /// Extra capability URNs to declare (core and mail are always included).
    #[arg(long = "using", value_name = "URN")]
    pub using: Vec<String>,
    /// The JMAP methodCalls JSON array (or omit / pass `-` to read stdin).
    ///
    /// Options may come before or after it. Put it after `--` when a word
    /// of it opens on a hyphen.
    #[arg(name = "method-calls", value_name = "METHOD_CALLS")]
    pub method_calls: Vec<String>,
}

impl JmapQueryCommand {
    /// Sends the method calls and prints the raw response.
    pub fn execute(self, printer: &mut impl Printer, client: &mut JmapClient) -> Result<()> {
        let raw = if self.method_calls.is_empty()
            || self.method_calls.first().map(|s| s.as_str()) == Some("-")
        {
            check_stdin(ErrorCode::StdinTaken)?;

            stdin()
                .lock()
                .lines()
                .map_while(Result::ok)
                .collect::<Vec<_>>()
                .join("\n")
        } else {
            self.method_calls.join(" ")
        };

        let calls_value: Value =
            serde_json::from_str(&raw).context("METHOD_CALLS is not valid JSON")?;

        let Value::Array(calls_arr) = calls_value else {
            bail!("METHOD_CALLS must be a JSON array");
        };

        let account_id = client
            .state
            .session
            .as_ref()
            .and_then(|s| s.primary_accounts.get(JMAP_MAIL_CAPABILITY).cloned())
            .unwrap_or_default();

        let mut method_calls = Vec::with_capacity(calls_arr.len());
        for (i, call) in calls_arr.into_iter().enumerate() {
            let Value::Array(mut tuple) = call else {
                bail!("method call #{i} must be a JSON array [name, args, callId]");
            };

            if tuple.len() != 3 {
                bail!("method call #{i} must have exactly 3 elements [name, args, callId]");
            }

            let call_id = match tuple.remove(2) {
                Value::String(s) => s,
                v => bail!("method call #{i} callId must be a string, got {v}"),
            };

            let mut args = tuple.remove(1);
            let name = match tuple.remove(0) {
                Value::String(s) => s,
                v => bail!("method call #{i} name must be a string, got {v}"),
            };

            if let Value::Object(ref mut map) = args {
                map.entry("accountId")
                    .or_insert_with(|| Value::String(account_id.clone()));
            }

            method_calls.push((name, args, call_id));
        }

        let mut using = vec![
            JMAP_CORE_CAPABILITY.to_string(),
            JMAP_MAIL_CAPABILITY.to_string(),
        ];
        for extra in self.using {
            if !using.contains(&extra) {
                using.push(extra);
            }
        }

        let request = JmapRequest {
            using,
            method_calls,
            created_ids: None,
        };

        let response = client.app.jmap_raw(&mut client.state, request)?;

        let method_responses = response
            .method_responses
            .into_iter()
            .map(|(name, result, call_id)| {
                let result = serde_json::from_str(result.get())
                    .with_context(|| format!("Response to call `{call_id}` is not valid JSON"))?;
                Ok((name, result, call_id))
            })
            .collect::<Result<_>>()?;

        printer.out(JmapQueryOutput { method_responses })
    }
}

/// Wraps the raw method_responses for display.
#[derive(Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct JmapQueryOutput {
    /// The method responses, each `[name, arguments, call id]` as the
    /// server sent it.
    method_responses: Vec<(String, Value, String)>,
}

impl fmt::Display for JmapQueryOutput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match serde_json::to_string_pretty(&self.method_responses) {
            Ok(s) => writeln!(f, "{s}"),
            Err(e) => writeln!(f, "<serialization error: {e}>"),
        }
    }
}
