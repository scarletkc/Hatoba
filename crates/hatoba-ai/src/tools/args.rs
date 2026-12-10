use std::time::Duration;

use serde::Deserialize;

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct RunCommandArgs {
    pub command: String,
    #[serde(default)]
    pub workdir: Option<String>,
    #[serde(default)]
    pub timeout_seconds: Option<u64>,
}

impl RunCommandArgs {
    #[must_use]
    pub fn workdir(&self) -> Option<&str> {
        self.workdir.as_deref().filter(|d| !d.is_empty())
    }

    #[must_use]
    pub fn timeout(&self) -> Duration {
        Duration::from_secs(self.timeout_seconds.unwrap_or(120).clamp(1, 600))
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct ReadFileArgs {
    pub path: String,
    #[serde(default)]
    pub offset: Option<u64>,
    #[serde(default)]
    pub limit: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct EditFileArgs {
    pub path: String,
    pub old_string: String,
    pub new_string: String,
    #[serde(default)]
    pub replace_all: Option<bool>,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct WriteFileArgs {
    pub path: String,
    pub content: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct GrepArgs {
    pub pattern: String,
    #[serde(default)]
    pub path: Option<String>,
    #[serde(default)]
    pub glob: Option<String>,
    #[serde(default)]
    pub output_mode: Option<GrepOutput>,
    #[serde(default, alias = "-i")]
    pub ignore_case: Option<bool>,
    #[serde(default, alias = "-C")]
    pub context: Option<u64>,
    #[serde(default, alias = "-B")]
    pub before_context: Option<u64>,
    #[serde(default, alias = "-A")]
    pub after_context: Option<u64>,
    #[serde(default)]
    pub multiline: Option<bool>,
    /// Claude Code's `-n`, which the schema leaves out.
    #[serde(default, alias = "-n")]
    pub line_numbers: Option<bool>,
    #[serde(default, alias = "head_limit")]
    pub limit: Option<u64>,
    #[serde(default)]
    pub offset: Option<u64>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GrepOutput {
    #[default]
    FilesWithMatches,
    Count,
    Content,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct GlobArgs {
    pub pattern: String,
    #[serde(default)]
    pub path: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct WebSearchArgs {
    pub query: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct FetchUrlArgs {
    pub url: String,
    #[serde(default)]
    pub offset: Option<u64>,
    #[serde(default)]
    pub full_page: Option<bool>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MemoryAction {
    Save,
    Read,
    Edit,
    Delete,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MemoryScope {
    Global,
    Host,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct MemoryArgs {
    pub action: MemoryAction,
    pub scope: MemoryScope,
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub content: Option<String>,
    #[serde(default)]
    pub old_string: Option<String>,
    #[serde(default)]
    pub new_string: Option<String>,
}

impl MemoryArgs {
    /// A call with nothing but what every action takes, for callers other than a model.
    #[must_use]
    pub fn new(action: MemoryAction, scope: MemoryScope, name: impl Into<String>) -> Self {
        Self {
            action,
            scope,
            name: name.into(),
            description: None,
            content: None,
            old_string: None,
            new_string: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct ReadSkillArgs {
    pub name: String,
    #[serde(default)]
    pub path: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn memory_arguments_read_every_action_and_scope() {
        let save: MemoryArgs =
            serde_json::from_str(r#"{"action":"save","scope":"global","name":"n","content":"c"}"#)
                .unwrap();
        assert_eq!(save.action, MemoryAction::Save);
        assert_eq!(save.scope, MemoryScope::Global);
        assert_eq!(save.content.as_deref(), Some("c"));
        assert_eq!(save.description, None);
        let described: MemoryArgs = serde_json::from_str(
            r#"{"action":"save","scope":"host","name":"n","description":"d","content":"c"}"#,
        )
        .unwrap();
        assert_eq!(described.description.as_deref(), Some("d"));
        let read: MemoryArgs =
            serde_json::from_str(r#"{"action":"read","scope":"host","name":"n"}"#).unwrap();
        assert_eq!(read.action, MemoryAction::Read);
        let edit: MemoryArgs = serde_json::from_str(
            r#"{"action":"edit","scope":"host","name":"n","old_string":"a","new_string":""}"#,
        )
        .unwrap();
        assert_eq!(edit.action, MemoryAction::Edit);
        assert_eq!(
            (edit.old_string.as_deref(), edit.new_string.as_deref()),
            (Some("a"), Some(""))
        );
        assert_eq!(edit.content, None);
        let delete: MemoryArgs =
            serde_json::from_str(r#"{"action":"delete","scope":"host","name":"n"}"#).unwrap();
        assert_eq!(delete.action, MemoryAction::Delete);
        assert_eq!(delete.scope, MemoryScope::Host);
        assert_eq!(delete.content, None);
        assert_eq!((delete.old_string, delete.new_string), (None, None));
        for wrong in [
            r#"{"action":"forget","scope":"global","name":"n"}"#,
            r#"{"action":"delete","name":"n"}"#,
            r#"{"action":"delete","scope":"device","name":"n"}"#,
        ] {
            assert!(
                serde_json::from_str::<MemoryArgs>(wrong).is_err(),
                "{wrong}"
            );
        }
    }

    #[test]
    fn run_command_timeout_defaults_and_clamps() {
        let args: RunCommandArgs = serde_json::from_str(r#"{"command":"ls"}"#).unwrap();
        assert_eq!(args.timeout(), Duration::from_secs(120));
        assert_eq!(args.workdir(), None);
        for (given, expected) in [(0, 1), (1, 1), (45, 45), (600, 600), (9999, 600)] {
            let args = RunCommandArgs {
                command: "x".into(),
                workdir: None,
                timeout_seconds: Some(given),
            };
            assert_eq!(args.timeout(), Duration::from_secs(expected));
        }
        let args: RunCommandArgs =
            serde_json::from_str(r#"{"command":"ls","workdir":"/srv/app"}"#).unwrap();
        assert_eq!(args.workdir(), Some("/srv/app"));
        let args: RunCommandArgs =
            serde_json::from_str(r#"{"command":"ls","workdir":""}"#).unwrap();
        assert_eq!(args.workdir(), None);
        let fetch: FetchUrlArgs = serde_json::from_str(r#"{"url":"https://x"}"#).unwrap();
        assert_eq!(fetch.offset, None);
        let skill: ReadSkillArgs =
            serde_json::from_str(r#"{"name":"a","path":"references/b.md"}"#).unwrap();
        assert_eq!(skill.path.as_deref(), Some("references/b.md"));
        let search: WebSearchArgs = serde_json::from_str(r#"{"query":"q"}"#).unwrap();
        assert_eq!(search.query, "q");
    }
}
