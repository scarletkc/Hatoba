use std::fmt;

use serde::{Deserialize, Serialize};
use specta::Type;

use super::{AiAutoVerdict, AiEffort, AiPermissionMode, LocalShellKind, QuickTarget};
use crate::error::AiErrorCause;

#[derive(Debug, Clone, Serialize, Type, PartialEq, Eq)]
pub struct AiConversationView {
    pub id: String,
    pub title: String,
    /// The host the conversation last worked on.
    pub host_id: Option<String>,
    /// The quick-connect target it last worked on while `host_id` is `None`, as the
    /// conversation records it: the address in lowercase and without brackets.
    pub quick_target: Option<QuickTarget>,
    /// With neither, the name of the server a fork's copies came from, when the fork could not
    /// tell which it is; its next message on a tab of a host or target notes the move from it.
    pub origin: Option<String>,
    /// With neither a host nor a target, the computer whose local terminal tab it last worked
    /// on, by its name (`AppInfo.device_name` on that computer).
    pub local: Option<String>,
    pub pinned: bool,
    /// `entry_id` where the context sent to the model starts.
    pub context_start: Option<String>,
    /// `None` is Default.
    pub effort: Option<AiEffort>,
    pub created_at: i64,
    pub updated_at: i64,
    /// The newest entry or conversation change, for sorting history.
    pub last_activity: i64,
}

#[derive(Debug, Clone, Copy, Serialize, Type, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AiFinish {
    Stop,
    ToolCalls,
    Length,
    Refused,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, Type, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AiToolStatus {
    Ok,
    Error,
    Rejected,
    Cancelled,
}

#[derive(Debug, Clone, Serialize, Type, PartialEq, Eq)]
pub struct AiToolCall {
    pub id: String,
    pub name: String,
    /// JSON text.
    pub arguments: String,
}

#[derive(Debug, Clone, Copy, Serialize, Type, PartialEq, Eq)]
pub struct AiUsage {
    /// Cached ones included.
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub estimated: bool,
    /// Input tokens the provider's prompt cache served.
    pub cache_read_tokens: u64,
    pub cache_write_tokens: u64,
}

#[derive(Debug, Clone, Serialize, Type, PartialEq)]
pub struct AiToolRun {
    pub entry: AiEntryView,
    /// Keeping the snapshot of this call's change dropped older ones over the size limit, of
    /// this or another conversation, so the panel reads the file changes of its other
    /// conversations again.
    pub dropped_file_changes: bool,
}

/// Without the provider's raw message (§13.7).
#[derive(Debug, Clone, Serialize, Type, PartialEq)]
#[serde(tag = "role", rename_all = "snake_case")]
pub enum AiEntryView {
    User {
        entry_id: String,
        created_at: i64,
        text: String,
    },
    Assistant {
        entry_id: String,
        created_at: i64,
        provider_id: String,
        model_id: String,
        text: String,
        reasoning: Option<String>,
        tool_calls: Vec<AiToolCall>,
        finish: AiFinish,
        usage: Option<AiUsage>,
        /// The user stopped it while it streamed, or its request failed, which has the finish
        /// `length`. A stopped one has neither text nor calls when none had arrived.
        interrupted: bool,
    },
    Tool {
        entry_id: String,
        created_at: i64,
        tool_call_id: String,
        status: AiToolStatus,
        content: String,
        /// What the judge of Auto mode decided about the call, when Auto decided it.
        auto: Option<AiAutoVerdict>,
    },
    Summary {
        entry_id: String,
        created_at: i64,
        text: String,
    },
}

#[derive(Debug, Clone, Serialize, Type)]
pub struct AiConversationDetail {
    pub conversation: AiConversationView,
    pub entries: Vec<AiEntryView>,
    /// A turn or a compaction of this conversation is running (its events go to the channel that
    /// started it).
    pub running: bool,
    /// The changes of its `edit_file` and `write_file` calls that this device can revert, or
    /// has reverted.
    pub file_changes: Vec<AiFileChange>,
}

/// A change an `edit_file` or `write_file` call made, kept on this device so the user can revert
/// it.
#[derive(Clone, Serialize, Type, PartialEq, Eq)]
pub struct AiFileChange {
    /// The entry id of the response that made the call.
    pub response_id: String,
    pub tool_call_id: String,
    /// The server the call wrote on, as `user@host:port`.
    pub server: String,
    /// The file's path as the call resolved it.
    pub path: String,
    /// The call created the file, so a revert deletes it.
    pub created: bool,
    pub state: AiFileChangeState,
}

#[derive(Debug, Clone, Copy, Serialize, Type, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AiFileChangeState {
    Written,
    /// The write failed after it may have begun, or its end was never recorded: the file may be
    /// cut short. It can be reverted like a written one.
    Unfinished,
    Reverted,
    /// The 32 MB limit dropped what the file held before, so the change can no longer be
    /// reverted.
    Dropped,
}

impl fmt::Debug for AiFileChange {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AiFileChange")
            .field("response_id", &self.response_id)
            .field("tool_call_id", &self.tool_call_id)
            .field("created", &self.created)
            .field("state", &self.state)
            .finish_non_exhaustive()
    }
}

/// Why a revert did not happen, for the panel to say in the user's language.
#[derive(Debug, Clone, Copy, Serialize, Type, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AiRevertFailure {
    Disconnected,
    /// The tab is connected to another server than the one the call wrote on; `detail` names it.
    OtherServer,
    /// The user the tab is logged in as cannot write or delete the file.
    PermissionDenied,
    /// The file changed since the call wrote it into something that is not a text file Hatoba
    /// can read (a directory, a binary file, a file over 1 MB): there is no diff to show.
    NotText,
    /// A symbolic link is in the place of the file the call created, so neither the link nor its
    /// target was deleted.
    SymbolicLink,
    /// Reading the file did not finish within 30 seconds; nothing was written.
    TimedOut,
    /// Writing or deleting failed after it may have begun, a timeout included: the file may be
    /// cut short, or deleted. `detail` says why, when there was an error.
    Unfinished,
    /// Anything else; `detail` says what.
    Failed,
}

#[derive(Clone, Serialize, Type, PartialEq, Eq)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum AiFileRevert {
    /// The file holds what it held before the call again, or no longer exists when the call
    /// created it. `wrote`: the revert wrote or deleted it; otherwise it was so already, as after
    /// a revert whose result was lost.
    Reverted { wrote: bool },
    /// The file holds neither what the call wrote nor what it held before, so nothing was
    /// written: the diff from `current` to `before` is what Restore anyway would do. The texts
    /// show CRLF line breaks as `\n`.
    Changed {
        path: String,
        /// What the file holds now; `None` when it does not exist.
        current: Option<String>,
        /// What it held before the call; `None` when the call created it, so Restore anyway
        /// deletes it.
        before: Option<String>,
        /// A later call of this conversation wrote the file too, so reverting the later changes
        /// first, newest first, may bring it back to what this call wrote.
        later: bool,
    },
    Failed {
        reason: AiRevertFailure,
        detail: Option<String>,
    },
}

impl fmt::Debug for AiFileRevert {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Reverted { wrote } => f.debug_struct("Reverted").field("wrote", wrote).finish(),
            Self::Changed { current, later, .. } => f
                .debug_struct("Changed")
                .field("exists", &current.is_some())
                .field("later", later)
                .finish_non_exhaustive(),
            Self::Failed { reason, .. } => f
                .debug_struct("Failed")
                .field("reason", reason)
                .finish_non_exhaustive(),
        }
    }
}

/// The frontend owns the tab, so it says what the turn may act on.
#[derive(Debug, Clone, Deserialize, Type, PartialEq, Eq)]
pub struct AiTurnContext {
    pub provider_id: String,
    pub model_id: String,
    /// Requests send the highest level the model offers that is not above it, and the
    /// conversation keeps it for its next message.
    pub effort: Option<AiEffort>,
    /// The tab's host; the next message moves the conversation to it.
    pub host_id: Option<String>,
    /// The tab's quick-connect target when it has no saved host: the next message moves the
    /// conversation off its saved host, and the request names the target instead.
    pub target: Option<QuickTarget>,
    /// A local terminal tab's computer and shell, or on the home tab the computer a
    /// conversation recorded, while there is neither a host nor a target. The next message moves
    /// the conversation to that computer.
    pub local: Option<AiLocalTab>,
    /// A terminal tab is attached, connected or not.
    pub tab: bool,
    /// Set on a Telnet or serial tab, where of the terminal tools only `read_terminal` and
    /// `send_input` work.
    #[serde(default)]
    pub device: Option<AiDeviceLink>,
    /// The tab's session while it is connected. The `environment` note says when an attached tab
    /// has none, and names an SSH session's server by its identification string.
    pub session_id: Option<String>,
    /// MCP servers switched off for this conversation.
    pub disabled_mcp_servers: Vec<String>,
    /// The frontend applies it to each call; a message sent in another mode than the model was
    /// last told of starts with a `permission_mode` note (§13.5).
    pub permission_mode: AiPermissionMode,
    /// The attached terminal's screen as the panel read it for this message, while the tab is
    /// connected and **Send Terminal Screen** is on for the conversation. Only a stored message
    /// (and an idle side question) shows it, in a `terminal_state` note.
    pub screen: Option<AiScreen>,
}

impl AiTurnContext {
    /// Whether the terminal tools have a terminal to work in.
    #[must_use]
    pub fn connected(&self) -> bool {
        self.tab && self.session_id.is_some()
    }
}

/// How the tab reaches a device that has no shell for the tools to run in.
#[derive(Debug, Clone, Copy, Deserialize, Type, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AiDeviceLink {
    Telnet,
    Serial,
}

impl From<AiDeviceLink> for hatoba_ai::tools::DeviceLink {
    fn from(link: AiDeviceLink) -> Self {
        match link {
            AiDeviceLink::Telnet => Self::Telnet,
            AiDeviceLink::Serial => Self::Serial,
        }
    }
}

#[derive(Debug, Clone, Deserialize, Type, PartialEq, Eq)]
pub struct AiLocalTab {
    /// The computer's name: this one's (`AppInfo.device_name`) for a local tab, or the one a home
    /// tab conversation recorded.
    pub device: String,
    /// The tab's shell, for a local tab: its name as the shell picker shows it in English, and
    /// its kind, which decides how the tools run and what the model is told of them.
    pub shell: Option<String>,
    pub kind: Option<LocalShellKind>,
}

/// Its `Debug` leaves the text out, like every log.
#[derive(Clone, Deserialize, Type, PartialEq, Eq)]
pub struct AiScreen {
    /// The screen's last lines, or the whole screen while `alternate`.
    pub text: String,
    /// A full-screen program (vim, less, …) uses the alternate screen.
    pub alternate: bool,
}

impl fmt::Debug for AiScreen {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AiScreen")
            .field(
                "text",
                &format_args!("<{} chars>", self.text.chars().count()),
            )
            .field("alternate", &self.alternate)
            .finish()
    }
}

#[derive(Clone, Deserialize, Type)]
pub struct AiSendInput {
    /// `None` starts a new conversation, stored with this first message.
    pub conversation_id: Option<String>,
    pub text: String,
    pub context: AiTurnContext,
}

impl fmt::Debug for AiSendInput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AiSendInput")
            .field("conversation_id", &self.conversation_id)
            .field(
                "text",
                &format_args!("<{} chars>", self.text.chars().count()),
            )
            .field("context", &self.context)
            .finish()
    }
}

#[derive(Debug, Clone, Serialize, Type)]
pub struct AiSendStarted {
    pub conversation: AiConversationView,
    pub user_entry: AiEntryView,
}

#[derive(Debug, Clone, Copy, Serialize, Type, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AiTurnEndReason {
    Completed,
    Length,
    Refused,
    /// The response had neither text nor tool calls, such as a reply of reasoning only.
    Empty,
    Stopped,
    Error,
}

/// A request to the provider failed for a passing reason and goes again after `wait_ms`.
#[derive(Debug, Clone, Serialize, Type, PartialEq, Eq)]
pub struct AiRetry {
    pub cause: AiErrorCause,
    pub status: Option<u16>,
    /// The provider's own message, or how the connection failed.
    pub message: String,
    pub wait_ms: u32,
    /// Which attempt of `attempts` comes next; `None` while there is no connection to the
    /// provider, which is tried until there is one.
    pub attempt: Option<u32>,
    pub attempts: u32,
}

#[derive(Debug, Clone, Serialize, Type, PartialEq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum AiTurnEvent {
    /// The turn of a new conversation is registered under this id, which the conversation is
    /// stored under with its message. Sent before the message waits for the MCP servers, so a
    /// stop can name the turn before `ai_send` returns.
    Opened {
        conversation_id: String,
    },
    RequestStarted,
    /// Of a request of the turn, or of the compaction before it. Nothing of a response came yet.
    Retrying {
        retry: AiRetry,
    },
    Text {
        delta: String,
    },
    Reasoning {
        delta: String,
    },
    /// The model started thinking, also when no reasoning text comes with it.
    Thinking,
    ToolCall {
        id: String,
        name: String,
        arguments: String,
    },
    Usage {
        input_tokens: u64,
        output_tokens: u64,
        estimated: bool,
        cache_read_tokens: u64,
        cache_write_tokens: u64,
    },
    /// An entry was stored: the assistant response, a tool result, or a cancelled result.
    Entry {
        entry: AiEntryView,
    },
    /// The reply a retry asked for takes the place of this entry and those after it: the part of
    /// the reply that broke off.
    Removed {
        entry_id: String,
    },
    /// With `tool_calls`, Rust waits for every call's result.
    Done {
        finish: AiFinish,
    },
    /// The tool of an `ai_tool_run` call finished, and closed its exec channel if it had one;
    /// its result is stored once every earlier call of the response has one. The panel counts
    /// the channel as free from now on.
    ToolRan {
        tool_call_id: String,
    },
    Error {
        status: Option<u16>,
        message: String,
        cause: AiErrorCause,
    },
    /// The provider refused the thinking level, so the request was sent again without it and
    /// the model answers at its default depth.
    EffortIgnored,
    TurnEnded {
        reason: AiTurnEndReason,
    },
}

#[derive(Clone, Deserialize, Type)]
pub struct AiSideQuestionInput {
    pub conversation_id: String,
    /// The panel's number for the question, which `ai_side_stop` names, so that a stop meant for
    /// it never stops a newer one.
    pub question_id: u32,
    /// The question, after the attachment blocks the input area adds (§13.3).
    pub text: String,
    /// What the next message would be sent with; a running turn's own context wins.
    pub context: AiTurnContext,
    /// The call whose approval card waits, so its result in the request says so.
    pub approval_call_id: Option<String>,
}

impl fmt::Debug for AiSideQuestionInput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AiSideQuestionInput")
            .field("conversation_id", &self.conversation_id)
            .field("question_id", &self.question_id)
            .field(
                "text",
                &format_args!("<{} chars>", self.text.chars().count()),
            )
            .field("context", &self.context)
            .field("approval_call_id", &self.approval_call_id)
            .finish()
    }
}

#[derive(Debug, Clone, Serialize, Type, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum AiSideEvent {
    Reasoning {
        delta: String,
    },
    Text {
        delta: String,
    },
    Retrying {
        retry: AiRetry,
    },
    /// The answer called tools, so it was dropped and the question went again without tools:
    /// what streamed before is discarded.
    Restarted,
}

/// The answer to a side question, which nothing stores.
#[derive(Debug, Clone, Serialize, Type)]
pub struct AiSideAnswer {
    pub text: String,
    pub finish: AiFinish,
}

/// A result the frontend produced: `read_terminal`, `send_input`, or a rejection.
#[derive(Clone, Deserialize, Type)]
pub struct AiToolResultInput {
    pub status: AiToolStatus,
    pub content: String,
    /// The arguments the user changed the call to, so the result tells the model.
    pub edited_arguments: Option<String>,
    /// Auto decided the call (it ran on the judge's verdict, or its approval card showed one),
    /// so the result keeps the verdict.
    #[serde(default)]
    pub judged: bool,
}

impl fmt::Debug for AiToolResultInput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AiToolResultInput")
            .field("status", &self.status)
            .field(
                "content",
                &format_args!("<{} chars>", self.content.chars().count()),
            )
            .field("edited", &self.edited_arguments.is_some())
            .field("judged", &self.judged)
            .finish()
    }
}

/// The texts show CRLF line breaks as `\n`; `crlf` says the write keeps them as CRLF.
#[derive(Clone, Serialize, Type, PartialEq, Eq)]
pub struct AiFilePreview {
    /// The path the call names.
    pub path: String,
    /// The file as Hatoba read it, or `None` when it does not exist (the call creates it) or
    /// `error` is set.
    pub before: Option<String>,
    /// The file after the call, or `None` when `error` is set.
    pub after: Option<String>,
    /// Why the call cannot apply: the error result running it would give the model.
    pub error: Option<String>,
    /// Most of the file's line breaks are CRLF, and the write keeps them.
    pub crlf: bool,
}

impl fmt::Debug for AiFilePreview {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let size = |t: &Option<String>| t.as_ref().map(|t| t.chars().count());
        f.debug_struct("AiFilePreview")
            .field("before_chars", &size(&self.before))
            .field("after_chars", &size(&self.after))
            .field("error", &self.error.is_some())
            .field("crlf", &self.crlf)
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Clone, Serialize, Type, PartialEq, Eq)]
pub struct AiSearchHit {
    pub conversation_id: String,
    /// The first matching entry, or `None` when only the title matched.
    pub entry_id: Option<String>,
    /// Text around the first match.
    pub snippet: String,
}
