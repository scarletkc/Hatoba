use hatoba_ai::AiError;
use hatoba_ai::entry::ToolStatus;
use hatoba_ai::mcp::deferred::{self, ProxyCall};
use hatoba_ai::provider::{ModelSpec, ProviderConfig};
use hatoba_ai::tools::{
    self, BuiltinTool, CommandStop, FetchUrlArgs, MemoryArgs, ReadSkillArgs, RunCommandArgs,
    StoppedCommand, WebSearchArgs,
};
use hatoba_ai::web::{self, NativeSearch, SearchConfig};
use hatoba_core::Vault;
use hatoba_core::model::{Item, SearchProvider};
use hatoba_core::sync::SharedVault;
use hatoba_ssh::remote_command;
use serde_json::{Map, Value};
use tokio_util::sync::CancellationToken;

use super::files::FileJob;
use super::request::resolve_model;
use super::search::SearchJob;
use super::skills::read_skill;
use super::{AiEnv, MCP_PREFIX, conn, files, lock, memory, parse, search};
use crate::http::Http;
use crate::mcp::{McpManager, OfferedTool};

pub(super) const DISCONNECTED: &str = "The session is disconnected, so the command did not run. \
     Ask the user to reconnect it.";

pub(super) enum WebSearch {
    Service(SearchConfig),
    Native(ProviderConfig, ModelSpec),
}

/// One Hatoba does not know is tried as OpenAI is ([`NativeSearch::Other`]), so the tools a
/// conversation is offered do not depend on how a search went.
pub(super) fn web_search_for(v: &Vault, provider_id: &str, model_id: &str) -> Option<WebSearch> {
    let settings = v.settings().ai;
    let chosen = settings
        .search_provider_id
        .as_deref()
        .and_then(|id| v.get(id))
        .and_then(Item::as_search_provider);
    if let Some(chosen) = chosen {
        return Some(WebSearch::Service(search_config(chosen)));
    }
    if !settings.native_search {
        return None;
    }
    let (provider, model) = resolve_model(v, provider_id, model_id).ok()?;
    NativeSearch::of(&provider)?;
    Some(WebSearch::Native(provider, model))
}

fn no_web_search(v: &Vault) -> &'static str {
    if v.settings().ai.native_search {
        "No search provider is chosen in Settings → AI, and the model that made the call is no \
         longer in its provider's model list, so web_search cannot run."
    } else {
        "No search provider is chosen in Settings → AI, so web_search cannot run."
    }
}

pub fn search_config(p: &SearchProvider) -> SearchConfig {
    SearchConfig {
        kind: crate::dto::SearchKind::from(p.kind).into(),
        base_url: p.base_url.clone(),
        api_key: p.api_key.clone(),
    }
}

pub(super) enum Job {
    Ready(ToolStatus, String),
    RunCommand(RunCommandArgs),
    File(FileJob, Option<files::Base>),
    Search(SearchJob),
    WebSearch(SearchConfig, String),
    /// [`AiManager::native_search`] runs it, since it keeps the providers that turned it away.
    NativeSearch(Box<(ProviderConfig, ModelSpec)>, String),
    FetchUrl(String, u64, bool),
    Mcp(Box<OfferedTool>, Map<String, Value>),
    /// [`AiManager::search_tools`] runs it, since it reads the conversation's MCP tools.
    SearchTools(deferred::SearchArgs),
    /// Writes to the vault: its arguments, and the host or computer of the conversation, whose
    /// host memories it changes.
    Memory(MemoryArgs, Option<memory::Place>),
}

impl Job {
    pub(super) fn error(message: impl Into<String>) -> Self {
        Self::Ready(ToolStatus::Error, message.into())
    }

    /// `version`: the app's, for the built-in skill. `caller`: the provider and model of the
    /// response that made the call, whose own search `web_search` may use.
    pub(super) fn new(
        v: &Vault,
        name: &str,
        arguments: &str,
        version: &str,
        caller: (&str, &str),
    ) -> Self {
        let Some(tool) = BuiltinTool::from_name(name) else {
            return Self::error(format!("There is no tool named \"{name}\"."));
        };
        match tool {
            BuiltinTool::ReadFile | BuiltinTool::EditFile | BuiltinTool::WriteFile => {
                match FileJob::parse(tool, arguments) {
                    Some(Ok(job)) => Self::File(job, None),
                    Some(Err(message)) => Self::error(message),
                    None => unreachable!("matched file tool variants"),
                }
            }
            BuiltinTool::Grep | BuiltinTool::Glob => match SearchJob::parse(tool, arguments) {
                Some(Ok(job)) => Self::Search(job),
                Some(Err(message)) => Self::error(message),
                None => unreachable!("matched search tool variants"),
            },
            BuiltinTool::RunCommand => match parse::<RunCommandArgs>(arguments) {
                Ok(args) if args.command.trim().is_empty() => Self::error("The command is empty."),
                Ok(args) => Self::RunCommand(args),
                Err(message) => Self::error(message),
            },
            BuiltinTool::WebSearch => match web_search_for(v, caller.0, caller.1) {
                None => Self::error(no_web_search(v)),
                Some(search) => match (parse::<WebSearchArgs>(arguments), search) {
                    (Ok(args), WebSearch::Service(config)) => Self::WebSearch(config, args.query),
                    (Ok(args), WebSearch::Native(provider, model)) => {
                        Self::NativeSearch(Box::new((provider, model)), args.query)
                    }
                    (Err(message), _) => Self::error(message),
                },
            },
            BuiltinTool::FetchUrl => match parse::<FetchUrlArgs>(arguments) {
                Ok(args) => Self::FetchUrl(
                    args.url,
                    args.offset.unwrap_or(0),
                    args.full_page.unwrap_or(false),
                ),
                Err(message) => Self::error(message),
            },
            BuiltinTool::ReadSkill => match parse::<ReadSkillArgs>(arguments) {
                Ok(args) => read_skill(v, &args, version),
                Err(message) => Self::error(message),
            },
            BuiltinTool::SearchTools => match deferred::parse_search(arguments) {
                Ok(args) => Self::SearchTools(args),
                Err(message) => Self::error(message),
            },
            BuiltinTool::Memory => match parse::<MemoryArgs>(arguments) {
                Ok(args) => Self::Memory(args, None),
                Err(message) => Self::error(message),
            },
            BuiltinTool::ReadTerminal | BuiltinTool::SendInput => Self::error(format!(
                "{} runs in the terminal and cannot run here.",
                tool.name()
            )),
            BuiltinTool::CallMcpTool => Self::error(format!("There is no tool named \"{name}\".")),
        }
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "what the tools that run in Rust need, each from its own place"
    )]
    pub(super) async fn run(
        self,
        http: &Http,
        mcp: &McpManager,
        vault: &SharedVault,
        env: &dyn AiEnv,
        session_id: Option<&str>,
        seen: files::SeenBy<'_>,
        cancel: &CancellationToken,
    ) -> (ToolStatus, String) {
        match self {
            Self::Ready(status, content) => (status, content),
            Self::Mcp(tool, arguments) => mcp.call(vault, &tool, arguments, cancel).await,
            // `tool_run` runs them: with the conversation's MCP tools, and with what the manager
            // keeps of native searches.
            Self::SearchTools(_) => (
                ToolStatus::Error,
                "search_tools cannot run here.".to_owned(),
            ),
            Self::NativeSearch(..) => (ToolStatus::Error, "web_search cannot run here.".to_owned()),
            Self::RunCommand(args) => run_command(env, session_id, &args, cancel).await,
            Self::Memory(args, place) => {
                let mut v = lock(vault);
                if cancel.is_cancelled() {
                    (ToolStatus::Cancelled, String::new())
                } else if v.is_unlocked() {
                    memory::run(&mut v, place.as_ref(), &args)
                } else {
                    (ToolStatus::Error, "The vault is locked.".to_owned())
                }
            }
            Self::File(job, base) => {
                files::run(live_session(env, session_id), job, base, seen, cancel).await
            }
            Self::Search(job) => search::run(live_session(env, session_id), job, cancel).await,
            Self::WebSearch(config, query) => {
                match web::web_search(&http.client(), &config, &query, cancel).await {
                    Ok(results) => (
                        ToolStatus::Ok,
                        tools::truncate_result(&web::format_search_results(&results)),
                    ),
                    Err(AiError::Cancelled) => (ToolStatus::Cancelled, String::new()),
                    Err(e) => (ToolStatus::Error, format!("The search failed: {e}")),
                }
            }
            // Pages through long content instead of being shortened.
            Self::FetchUrl(url, offset, full_page) => {
                match web::fetch_url(&url, offset, full_page, http.proxy().as_ref(), cancel).await {
                    Ok(page) => (ToolStatus::Ok, web::format_fetch_result(&page)),
                    Err(AiError::Cancelled) => (ToolStatus::Cancelled, String::new()),
                    Err(e) => (
                        ToolStatus::Error,
                        format!("The page could not be fetched: {e}"),
                    ),
                }
            }
        }
    }
}

pub type ResolvedCall = (OfferedTool, Map<String, Value>);

/// `Some(Err(refusal))` is the call's result when it cannot run: arguments that cannot be read,
/// a name the conversation has no tool of, a deleted server, or arguments that do not match the
/// tool's input schema. The judge (`judge_state`) and the run (`ai_tool_run`) resolve every call
/// here, and the approval card (`mcp_proxy_info`) a `call_mcp_tool` call, which is then refused
/// without asking. No request offers an MCP tool under its own name, but a model may still call
/// one by it, as the calls of a conversation from Hatoba 0.9.2 and earlier do; the card of such a
/// call only looks up its tool (`mcp_tool_info`), so it asks first and is refused when it runs.
pub fn resolve_call(
    v: &Vault,
    mcp: &McpManager,
    conversation_id: &str,
    name: &str,
    arguments: &str,
) -> Option<Result<ResolvedCall, String>> {
    let call = if name.starts_with(MCP_PREFIX) {
        parse(arguments).map(|arguments| ProxyCall {
            tool: name.to_owned(),
            arguments,
        })
    } else if name == tools::CALL_MCP_TOOL {
        deferred::parse_call(arguments)
    } else {
        return None;
    };
    Some(call.and_then(|call| resolve_mcp(v, mcp, conversation_id, call)))
}

fn resolve_mcp(
    v: &Vault,
    mcp: &McpManager,
    conversation_id: &str,
    call: ProxyCall,
) -> Result<ResolvedCall, String> {
    let Some(tool) = mcp.offered(conversation_id, &call.tool) else {
        return Err(format!(
            "The call did not run: this conversation has no MCP tool named \"{}\" now. Call {} \
             to find the tools you can call.",
            call.tool,
            tools::SEARCH_TOOLS
        ));
    };
    check_server(v, &tool)?;
    let problems = deferred::check_arguments(&tool.tool.input_schema, &call.arguments);
    if !problems.is_empty() {
        return Err(tools::truncate_result_to(
            &deferred::mismatch_result(&tool.name, &problems, &tool.tool.input_schema),
            tools::MAX_MCP_RESULT_CHARS,
        ));
    }
    Ok((tool, call.arguments))
}

/// Refuses a call whose server item was deleted elsewhere before a request stopped it here.
fn check_server(v: &Vault, tool: &OfferedTool) -> Result<(), String> {
    if crate::mcp::server_exists(v, &tool.server_id) {
        Ok(())
    } else {
        Err(crate::mcp::server_gone(&tool.server_name))
    }
}

pub(super) fn live_session(env: &dyn AiEnv, session_id: Option<&str>) -> Option<conn::Conn> {
    session_id
        .and_then(|id| env.session(id))
        .filter(|s| !s.is_closed())
}

pub fn session_server(env: &dyn AiEnv, session_id: Option<&str>) -> Option<String> {
    live_session(env, session_id).map(|s| s.server())
}

/// A stop or the timeout ends the command and the processes it started, and the result says
/// whether they ended.
async fn run_command(
    env: &dyn AiEnv,
    session_id: Option<&str>,
    args: &RunCommandArgs,
    cancel: &CancellationToken,
) -> (ToolStatus, String) {
    let Some(session) = live_session(env, session_id) else {
        return (ToolStatus::Error, DISCONNECTED.to_owned());
    };
    let limit = args.timeout();
    let stop = async {
        tokio::select! {
            () = cancel.cancelled() => {}
            () = tokio::time::sleep(limit) => {}
        }
    };
    let workdir = args.workdir();
    let ran = match &session {
        conn::Conn::Ssh(ssh) => remote_command::run(ssh, &args.command, workdir, stop)
            .await
            .map_err(|e| e.message),
        conn::Conn::Local(local) => local.tools.run_command(&args.command, workdir, stop).await,
    };
    match ran {
        Ok(run) => {
            let stdout = String::from_utf8_lossy(&run.output.stdout);
            let stderr = String::from_utf8_lossy(&run.output.stderr);
            let Some(stopped) = run.stopped else {
                return (
                    ToolStatus::Ok,
                    tools::truncate_result(&tools::format_exec_result(
                        run.output.exit_status,
                        &stdout,
                        &stderr,
                    )),
                );
            };
            let state = match stopped {
                remote_command::Stopped::NotStarted => StoppedCommand::NotStarted,
                remote_command::Stopped::Ended => StoppedCommand::Ended,
                remote_command::Stopped::MayRun => StoppedCommand::MayRun,
            };
            let (status, stop) = if cancel.is_cancelled() {
                (ToolStatus::Cancelled, CommandStop::User)
            } else {
                (ToolStatus::Error, CommandStop::Timeout(limit.as_secs()))
            };
            let content = tools::stopped_command_result(stop, state, &stdout, &stderr);
            (status, tools::truncate_result(&content))
        }
        Err(_) if session.is_closed() => (ToolStatus::Error, DISCONNECTED.to_owned()),
        Err(message) => (
            ToolStatus::Error,
            format!("The command could not run: {message}"),
        ),
    }
}

#[cfg(test)]
mod tests {
    use hatoba_core::{KdfParams, Vault, crypto};

    use super::*;

    #[test]
    fn unknown_and_frontend_tools_give_expected_errors() {
        let pw = crypto::hex_encode(&crypto::random_bytes::<16>().unwrap());
        let mut vault = Vault::open_in_memory().unwrap();
        vault
            .create_with_params(&pw, KdfParams::for_tests())
            .unwrap();
        for name in ["unknown_tool", tools::CALL_MCP_TOOL] {
            let job = Job::new(&vault, name, "{}", "0.8.6", ("", ""));
            assert!(matches!(
                job,
                Job::Ready(ToolStatus::Error, msg) if msg == format!("There is no tool named \"{name}\".")
            ));
        }
        for name in [tools::READ_TERMINAL, tools::SEND_INPUT] {
            let job = Job::new(&vault, name, "{}", "0.8.6", ("", ""));
            assert!(matches!(
                job,
                Job::Ready(ToolStatus::Error, msg)
                    if msg == format!("{name} runs in the terminal and cannot run here.")
            ));
        }
    }
}
