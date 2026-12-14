//! # ManageSieve deactivate
//!
//! The `sieve deactivate` command, an RFC 5804 `SETACTIVE` naming no
//! script, and [`sieve_script_deactivate`], the coroutine it runs.

use std::fmt;

use anyhow::Result;
use clap::Parser;
use io_free::{io::Io, run::Run};
use io_managesieve::{
    client::{ManagesieveSession, error::ManagesieveClientError},
    coroutine::ManagesieveIo,
    rfc5804::{
        listscripts::{ManagesieveScript, managesieve_script_list},
        setactive::managesieve_script_activate,
    },
};
use pimalaya_cli::{printer::Printer, sanitize};
use schemars::JsonSchema;
use serde::Serialize;

use crate::sieve::client::SieveClient;

/// Disable the currently active server-side Sieve script.
///
/// Filtering stops until a script is activated again; doing it twice is
/// not an error. Prints the script that was active, `null` when none was.
#[derive(Debug, Parser)]
pub struct SieveScriptDeactivateCommand;

impl SieveScriptDeactivateCommand {
    /// Reads which script is active, then leaves the account with none.
    pub fn execute(self, printer: &mut impl Printer, client: &mut SieveClient) -> Result<()> {
        let session = &mut client.session;
        let id = client.app.run(|io| sieve_script_deactivate(io, session))?;
        printer.out(SieveDeactivateOutput { id })
    }
}

/// Runs `LISTSCRIPTS`, then `SETACTIVE ""` deactivating every script,
/// returning the name of the script active before, if any.
///
/// Each command runs through the session's guard, so a lost connection
/// refuses the next one unwritten.
pub async fn sieve_script_deactivate<V: ManagesieveIo>(
    io: Io<V>,
    session: &mut ManagesieveSession,
) -> Result<Option<String>, ManagesieveClientError> {
    let handle = session.handle;
    let scripts = session.guard(managesieve_script_list(io, handle)).await?;
    let active = active_script(scripts);

    session
        .guard(managesieve_script_activate(io, handle, None))
        .await?;

    Ok(active)
}

/// The name of the active script among `scripts`, if any.
fn active_script(scripts: Vec<ManagesieveScript>) -> Option<String> {
    scripts
        .into_iter()
        .find(|script| script.active)
        .map(|script| script.name)
}
/// The `sieve deactivate` output.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SieveDeactivateOutput {
    /// The name of the script active before the command, `null` when none
    /// was.
    id: Option<String>,
}

impl fmt::Display for SieveDeactivateOutput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.id {
            Some(id) => {
                let id = sanitize::text(id);
                writeln!(f, "Sieve script `{id}` successfully deactivated")
            }
            None => writeln!(f, "No Sieve script was active"),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{collections::VecDeque, pin::pin};

    use io_free::{
        buffer::{Handle, ReadBuffer},
        io::Io,
        pump::{Pump, PumpState},
    };
    use io_managesieve::{
        client::{ManagesieveSession, error::ManagesieveClientError},
        coroutine::{Managesieve, ManagesieveOutput, ManagesieveYield},
    };
    use io_net::{NetAnswer, NetOutput, NetYield};

    use crate::sieve::deactivate::sieve_script_deactivate;

    /// Runs the coroutine by hand, each read answered with the next of
    /// `replies`, returning its output and the commands it wrote.
    fn deactivate(
        replies: &[&str],
    ) -> (Result<Option<String>, ManagesieveClientError>, Vec<String>) {
        let mut session = ManagesieveSession {
            handle: Handle(0),
            lost: false,
        };
        let mut replies: VecDeque<&str> = replies.iter().copied().collect();
        let mut written = Vec::new();

        let coroutine = pin!(sieve_script_deactivate(
            Io::<Managesieve>::new(),
            &mut session
        ));
        let mut pump = Pump::<Managesieve, _, _>::new(coroutine, ReadBuffer::new(4096, 65536));

        let output = loop {
            match pump.resume() {
                PumpState::Yielded {
                    request: ManagesieveYield::Net(NetYield::Write(write)),
                    answer,
                } => {
                    written.push(String::from_utf8(write.bytes).unwrap());
                    answer.reply(ManagesieveOutput::Net(NetOutput::Write(Ok(()))));
                }
                PumpState::Yielded {
                    request: ManagesieveYield::Net(NetYield::Read(read)),
                    mut answer,
                } => {
                    let reply = replies.pop_front().expect("a read past the replies");
                    let spare = answer.spare(read.handle).unwrap();
                    spare[..reply.len()].copy_from_slice(reply.as_bytes());
                    answer.filled(read.handle, reply.len());
                }
                PumpState::Yielded { .. } => panic!("a request past reads and writes"),
                PumpState::Complete(output) => break output,
            }
        };

        assert!(replies.is_empty(), "replies never read: {replies:?}");
        (output, written)
    }

    /// The scripts are listed, then every one deactivated; the script
    /// listed active is the result, `None` when none was.
    #[test]
    fn the_script_active_before_the_setactive_is_the_result() {
        let listed = "\"spare\"\r\n\"main\" ACTIVE\r\nOK\r\n";
        let (output, written) = deactivate(&[listed, "OK\r\n"]);

        assert_eq!(output.unwrap().as_deref(), Some("main"));
        assert_eq!(written, ["LISTSCRIPTS\r\n", "SETACTIVE \"\"\r\n"]);

        let (output, _) = deactivate(&["\"spare\"\r\nOK\r\n", "OK\r\n"]);
        assert_eq!(output.unwrap(), None);
    }

    /// A refused listing deactivates nothing: no `SETACTIVE` is written.
    #[test]
    fn a_refused_listing_writes_no_setactive() {
        let (output, written) = deactivate(&["NO \"listing refused\"\r\n"]);

        assert!(output.is_err());
        assert_eq!(written, ["LISTSCRIPTS\r\n"]);
    }
}
