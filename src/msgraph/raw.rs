//! # Microsoft Graph raw session
//!
//! The Graph session every Graph-specific subcommand receives: the
//! catalogue it runs io-msgraph's commands on ([`MsgraphRun`]) and the
//! session io-msgraph's binding built, holding the connections, the
//! credential and the mailbox owner.
//!
//! The unified API covers the operations every mail backend names, where
//! the `msgraph` command reaches for the Graph mail surface through this
//! view.
//!
//! [`MsgraphRun`]: io_msgraph::v1::client::MsgraphRun

use anyhow::Result;
use io_free::run::Run;
use io_msgraph::v1::{
    client::MsgraphSession,
    page::{MsgraphPage, msgraph_page_get},
    send::{
        MSGRAPH_API_BASE, MsgraphRequest, MsgraphSendError, MsgraphSendOutput, msgraph_send,
        path_segment, user_path,
    },
};
use serde::de::DeserializeOwned;
use serde_json::Value;
use url::Url;

use crate::app::App;

/// The Graph session a subcommand speaks on: the binding's, and the App
/// it runs on.
pub struct MsgraphRaw<'a> {
    /// The catalogue the commands run on.
    pub app: &'a mut App<'static>,
    /// The connections, the credential and the mailbox owner.
    pub session: &'a mut MsgraphSession,
}

impl MsgraphRaw<'_> {
    /// Sends a request built with [`MsgraphRequest`] and parses its JSON
    /// response into `T`.
    pub fn raw<T: DeserializeOwned>(
        &mut self,
        request: MsgraphRequest,
    ) -> Result<MsgraphSendOutput<T>, MsgraphSendError> {
        let Self { app, session } = self;
        app.run(|io| {
            session.run(io, async move |http, _, _| {
                msgraph_send(http, request).await
            })
        })
    }

    /// Gets the page of `T` an `@odata.nextLink` or an `@odata.deltaLink`
    /// names, asking for at most `max_page_size` items when given.
    pub fn page_get<T: DeserializeOwned>(
        &mut self,
        link: &str,
        max_page_size: Option<u32>,
    ) -> Result<MsgraphSendOutput<MsgraphPage<T>>, MsgraphSendError> {
        let Self { app, session } = self;
        app.run(|io| {
            session.run(io, async move |http, auth, _| {
                msgraph_page_get(http, auth, link, max_page_size).await
            })
        })
    }

    /// The resource at `segments` under the mailbox owner, each segment
    /// percent-encoded, as Graph sent it.
    pub fn raw_get(&mut self, segments: &[&str]) -> Result<Value> {
        let url = raw_get_url(&self.session.user_id, segments)?;
        let request = MsgraphRequest::get(&self.session.http_auth, url);
        Ok(self.raw(request)?.response)
    }
}

/// The URL of the resource at `segments` under the mailbox of `user`, each
/// segment percent-encoded.
fn raw_get_url(user: &str, segments: &[&str]) -> Result<Url> {
    let mut path = user_path(user)?;
    for segment in segments {
        path.push('/');
        path.push_str(&path_segment(segment)?);
    }

    Ok(Url::parse(MSGRAPH_API_BASE)?.join(&path)?)
}

#[cfg(test)]
mod tests {
    use crate::msgraph::raw::raw_get_url;

    /// A resource path joins `v1.0/<user>/`, each segment encoded.
    #[test]
    fn a_resource_url_joins_the_user_its_segments_encoded() {
        let url = raw_get_url("me", &["mailFolders", "F1"]).unwrap();
        assert_eq!(
            url.as_str(),
            "https://graph.microsoft.com/v1.0/me/mailFolders/F1"
        );

        let url = raw_get_url("me", &["messages", "a/b c"]).unwrap();
        assert_eq!(url.path(), "/v1.0/me/messages/a%2Fb%20c");

        let url = raw_get_url("me", &[]).unwrap();
        assert_eq!(url.path(), "/v1.0/me");
    }
}
