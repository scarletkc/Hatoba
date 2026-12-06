use std::future::Future;

use crate::error::SshError;
use crate::session::{ExecOutput, SshSession};

pub trait Exec: Sync {
    /// The exit status is `None` when the command was ended by a signal.
    fn exec_output(
        &self,
        command: &str,
        stdin: Option<Vec<u8>>,
    ) -> impl Future<Output = Result<ExecOutput, SshError>> + Send;
}

impl Exec for SshSession {
    fn exec_output(
        &self,
        command: &str,
        stdin: Option<Vec<u8>>,
    ) -> impl Future<Output = Result<ExecOutput, SshError>> + Send {
        SshSession::exec_output(self, command, stdin)
    }
}
