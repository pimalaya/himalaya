//! # Gmail request
//!
//! The `gmail request` command, sending an arbitrary Gmail API request
//! and printing the JSON response: the escape hatch for the endpoints no
//! command covers.

use anyhow::{Context, Result, bail};
use clap::Parser;
use io_gmail::v1::send::{GMAIL_API_BASE as BASE, gmail_request, gmail_request_json};
use io_http::rfc9110::request::HttpRequest;
use pimalaya_cli::printer::Printer;
use secrecy::SecretString;
use serde_json::Value;

use crate::{
    gmail::client::GmailClient,
    raw_json::{RawJsonOutput, api_url},
};

/// Send a raw Gmail API request and print the JSON response.
///
/// The path is joined onto the Gmail `gmail/v1/` base, or a full URL on the
/// same API taken as is, any other host refused before sending. JSON
/// output: `{response}`, the raw Gmail response.
#[derive(Debug, Parser)]
pub struct GmailRequestCommand {
    /// HTTP method: get, post, put, patch, delete.
    #[arg(value_name = "METHOD", ignore_case = true)]
    #[arg(value_parser = ["get", "post", "put", "patch", "delete"])]
    pub method: String,
    /// Gmail path (joined onto `gmail/v1/`, as `users/me/labels`) or a
    /// full URL.
    #[arg(value_name = "PATH")]
    pub path: String,
    /// Raw JSON body for post, put and patch.
    #[arg(value_name = "JSON")]
    pub body: Option<String>,
}

impl GmailRequestCommand {
    /// Refuses a URL off the Gmail API, coded `request-origin`, before the
    /// session opens.
    pub fn check(&self) -> Result<()> {
        api_url(BASE, &self.path).map(drop)
    }

    /// Sends the request and prints the raw response.
    pub fn execute(self, printer: &mut impl Printer, client: &mut GmailClient) -> Result<()> {
        let request = self.request(&client.session.http_auth)?;
        let response: Value = client.send(request)?;
        printer.out(RawJsonOutput { response })
    }

    /// The request the command sends, authorized by `auth`: its path joined
    /// onto the Gmail base, its body sent as JSON by the methods taking one.
    fn request(&self, auth: &SecretString) -> Result<HttpRequest> {
        let url = api_url(BASE, &self.path)?;
        let body = || parse_body(self.body.as_deref());

        Ok(match self.method.to_ascii_uppercase().as_str() {
            method @ ("GET" | "DELETE") => gmail_request(auth, method, url)?,
            method @ ("POST" | "PUT" | "PATCH") => gmail_request_json(auth, method, url, &body()?)?,
            other => bail!("Unsupported method `{other}` (use get/post/put/patch/delete)"),
        })
    }
}

/// Parses the raw body argument, an absent body meaning JSON `null`.
fn parse_body(body: Option<&str>) -> Result<Value> {
    serde_json::from_str(body.unwrap_or("null")).context("Parse request body JSON error")
}

#[cfg(test)]
mod tests {
    use secrecy::SecretString;
    use serde_json::{Value, json};

    use crate::gmail::request::GmailRequestCommand;

    /// The path joins the `gmail/v1/` base under the method given, a body
    /// sent as given by the methods taking one.
    #[test]
    fn a_request_joins_the_gmail_base() {
        let auth = SecretString::from("Bearer token");
        let command = |method: &str, body: Option<&str>| GmailRequestCommand {
            method: method.into(),
            path: "users/me/labels".into(),
            body: body.map(Into::into),
        };

        let request = command("get", None).request(&auth).unwrap();
        assert_eq!(request.method, "GET");
        assert_eq!(request.url.path(), "/gmail/v1/users/me/labels");
        assert!(request.body.is_empty());

        let request = command("post", Some(r#"{"name":"Work"}"#))
            .request(&auth)
            .unwrap();
        assert_eq!(request.method, "POST");
        let body: Value = serde_json::from_slice(&request.body).unwrap();
        assert_eq!(body, json!({"name": "Work"}));
    }
}
