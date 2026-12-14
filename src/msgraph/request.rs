//! # Microsoft Graph request
//!
//! The `msgraph request` command, sending an arbitrary Microsoft Graph
//! request and printing the JSON response: the escape hatch for the
//! endpoints no command covers.

use anyhow::{Context, Result, bail};
use clap::Parser;
use io_msgraph::v1::send::{MSGRAPH_API_BASE as BASE, MsgraphRequest};
use pimalaya_cli::printer::Printer;
use secrecy::SecretString;
use serde_json::Value;

use crate::{
    msgraph::client::MsgraphClient,
    raw_json::{RawJsonOutput, api_url},
};

/// Send a raw Microsoft Graph request and print the JSON response.
///
/// The path is joined onto the Graph `v1.0/` base, or a full URL on the
/// same API taken as is, any other host refused before sending. JSON
/// output: `{response}`, the raw Graph response.
#[derive(Debug, Parser)]
pub struct MsgraphRequestCommand {
    /// HTTP method: get, post, patch, delete.
    #[arg(value_name = "METHOD", ignore_case = true)]
    #[arg(value_parser = ["get", "post", "patch", "delete"])]
    pub method: String,
    /// Graph path (joined onto `v1.0/`) or a full URL.
    #[arg(value_name = "PATH")]
    pub path: String,
    /// Raw JSON body for post and patch.
    #[arg(value_name = "JSON")]
    pub body: Option<String>,
}

impl MsgraphRequestCommand {
    /// Refuses a URL off the Graph API, coded `request-origin`, before the
    /// session opens.
    pub fn check(&self) -> Result<()> {
        api_url(BASE, &self.path).map(drop)
    }

    /// Sends the request and prints the raw response.
    pub fn execute(self, printer: &mut impl Printer, client: &mut MsgraphClient) -> Result<()> {
        let request = self.request(&client.session.http_auth)?;
        let response: Value = client.raw(request)?.response;
        printer.out(RawJsonOutput { response })
    }

    /// The request the command sends, authorized by `auth`: its path joined
    /// onto the Graph base, its body as given for the methods taking one.
    fn request(&self, auth: &SecretString) -> Result<MsgraphRequest> {
        let url = api_url(BASE, &self.path)?;
        let body = || parse_body(self.body.as_deref());

        Ok(match self.method.to_ascii_uppercase().as_str() {
            "GET" => MsgraphRequest::get(auth, url),
            "DELETE" => MsgraphRequest::delete(auth, url),
            "POST" => MsgraphRequest::post_json(auth, url, &body()?)?,
            "PATCH" => MsgraphRequest::patch_json(auth, url, &body()?)?,
            other => bail!("Unsupported method `{other}` (use get/post/patch/delete)"),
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

    use crate::msgraph::request::MsgraphRequestCommand;

    /// The path joins the `v1.0/` base and the body goes as given.
    #[test]
    fn a_request_joins_the_graph_base_its_body_as_given() {
        let command = MsgraphRequestCommand {
            method: "patch".into(),
            path: "/me/mailFolders/F1".into(),
            body: Some(r#"{"displayName":"Work"}"#.into()),
        };
        let auth = SecretString::from("Bearer token");
        let request = command.request(&auth).unwrap().request;

        assert_eq!(request.method, "PATCH");
        assert_eq!(request.url.path(), "/v1.0/me/mailFolders/F1");
        let body: Value = serde_json::from_slice(&request.body).unwrap();
        assert_eq!(body, json!({"displayName": "Work"}));
    }
}
