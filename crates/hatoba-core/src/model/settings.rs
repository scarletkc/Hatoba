use serde::{Deserialize, Serialize};
use zeroize::Zeroize;

use super::ai::{AiEffort, effort_serde};

pub const SETTINGS_ID: &str = "settings";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThemeMode {
    Light,
    Dark,
    /// Also what an unknown future value decodes to (`serde(other)` must be last).
    #[default]
    #[serde(other)]
    System,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CursorStyle {
    Bar,
    Underline,
    /// Also what an unknown future value decodes to.
    #[default]
    #[serde(other)]
    Block,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RightClick {
    Menu,
    /// Also what an unknown future value decodes to.
    #[default]
    #[serde(other)]
    CopyPaste,
}

impl RightClick {
    /// The PuTTY habit of copying and pasting, except on macOS, where a secondary click that pastes
    /// surprises users and a context menu is expected.
    ///
    /// This is fixed when the crate is built: `hatoba-core` takes no dependency on the desktop app,
    /// and the target OS of a build is the OS the vault is opened on.
    #[must_use]
    pub const fn platform_default() -> Self {
        if cfg!(target_os = "macos") {
            Self::Menu
        } else {
            Self::CopyPaste
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Zeroize)]
#[serde(default)]
pub struct TerminalSettings {
    pub font_family: String,
    pub font_size: u16,
    #[zeroize(skip)]
    pub theme: ThemeMode,
    /// `None` until one is picked, which reads as the app's own dark scheme; the desktop app owns
    /// the ids and reads one it does not know the same way.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dark_scheme: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub light_scheme: Option<String>,
    #[zeroize(skip)]
    pub cursor_style: CursorStyle,
    pub scrollback: u32,
    /// `None` until a value is recorded, which items written by builds that kept it device-local
    /// never have, and which reads as [`RightClick::platform_default`]; read it with
    /// [`Self::right_click`].
    #[zeroize(skip)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub right_click: Option<RightClick>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub confirm_multiline_paste: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub suggest_commands: Option<bool>,
}

/// Cascadia Mono comes with Windows, and macOS has no family of that name; Menlo is on every macOS,
/// while "SF Mono" is not a family that WebKit can use. The value syncs like any other, and a
/// device that lacks the font falls back to its own monospace stack.
pub const DEFAULT_FONT_FAMILY: &str = if cfg!(target_os = "macos") {
    "Menlo"
} else {
    "Cascadia Mono"
};

impl Default for TerminalSettings {
    fn default() -> Self {
        Self {
            font_family: DEFAULT_FONT_FAMILY.to_owned(),
            font_size: 13,
            theme: ThemeMode::Dark,
            dark_scheme: None,
            light_scheme: None,
            cursor_style: CursorStyle::Block,
            scrollback: 10_000,
            right_click: None,
            confirm_multiline_paste: None,
            suggest_commands: None,
        }
    }
}

impl TerminalSettings {
    #[must_use]
    pub fn right_click(&self) -> RightClick {
        self.right_click.unwrap_or(RightClick::platform_default())
    }

    #[must_use]
    pub fn confirm_multiline_paste(&self) -> bool {
        self.confirm_multiline_paste.unwrap_or(true)
    }

    #[must_use]
    pub fn suggest_commands(&self) -> bool {
        self.suggest_commands.unwrap_or(true)
    }

    pub fn set_right_click(&mut self, value: RightClick) {
        record(&mut self.right_click, value, RightClick::platform_default());
    }

    pub fn set_confirm_multiline_paste(&mut self, value: bool) {
        record(&mut self.confirm_multiline_paste, value, true);
    }

    pub fn set_suggest_commands(&mut self, value: bool) {
        record(&mut self.suggest_commands, value, true);
    }
}

/// Stores `value` in a field that reads as `default` while unset, except that an unset field
/// stays unset when `value` is that default: the user has not chosen anything yet, and leaving
/// it open lets a device carrying over a different device-local value fill it in.
fn record<T: PartialEq>(field: &mut Option<T>, value: T, default: T) {
    if field.is_some() || value != default {
        *field = Some(value);
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, Zeroize)]
#[serde(default)]
pub struct AiModelRef {
    pub provider_id: String,
    pub model_id: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Zeroize)]
#[serde(default)]
pub struct AiSettings {
    pub default_model: Option<AiModelRef>,
    #[zeroize(skip)]
    #[serde(
        deserialize_with = "effort_serde::level",
        skip_serializing_if = "Option::is_none"
    )]
    pub default_effort: Option<AiEffort>,
    pub search_provider_id: Option<String>,
    /// While no search provider is chosen, `web_search` uses the chat provider's own search. On by
    /// default, also for settings written before it existed.
    pub native_search: bool,
    /// On by default, also for settings written before it existed.
    pub builtin_skill_enabled: bool,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub custom_instructions: String,
    /// Messages go with the attached terminal's screen unless the panel's + menu turns it off for
    /// the conversation. On by default, also for settings written before it existed.
    pub send_terminal_screen: bool,
    /// `None` (absent) until the user chooses one, and Auto is unavailable until then.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub judge_model: Option<AiModelRef>,
    /// Hatoba's own small requests, such as a conversation's title, go to it. `None` (absent) is
    /// the conversation's model.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub quick_model: Option<AiModelRef>,
    /// On by default, also for settings written before it existed.
    pub memory: bool,
    /// [`AI_TEXT_SIZE_DEFAULT`] for settings written before it existed.
    pub text_size: u32,
    /// In tokens. `None` (absent) is Auto, whose size a later version can change.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub auto_compact_limit: Option<u64>,
}

/// Below this, the system prompt, the tools and a summary would leave a conversation little room
/// before the next compaction.
pub const AUTO_COMPACT_LIMIT_MIN: u64 = 100_000;
/// Every request sends the whole context, so a model with a much larger window would make long
/// conversations expensive before it filled up.
pub const AUTO_COMPACT_LIMIT_AUTO: u64 = 400_000;

pub const AI_TEXT_SIZE_MIN: u32 = 11;
pub const AI_TEXT_SIZE_MAX: u32 = 24;
pub const AI_TEXT_SIZE_DEFAULT: u32 = 13;

/// Plain text this long fits the settings item; text whose JSON is much longer (many quotes or
/// backslashes) may not, and saving settings that do not fit [`MAX_ITEM_PLAINTEXT_BYTES`] is
/// refused.
pub const MAX_CUSTOM_INSTRUCTIONS_BYTES: usize = 32 * 1024;

impl Default for AiSettings {
    fn default() -> Self {
        Self {
            default_model: None,
            default_effort: None,
            search_provider_id: None,
            native_search: true,
            builtin_skill_enabled: true,
            custom_instructions: String::new(),
            send_terminal_screen: true,
            judge_model: None,
            quick_model: None,
            memory: true,
            text_size: AI_TEXT_SIZE_DEFAULT,
            auto_compact_limit: None,
        }
    }
}

impl AiSettings {
    #[must_use]
    pub fn auto_compact_limit(&self) -> u64 {
        self.auto_compact_limit.unwrap_or(AUTO_COMPACT_LIMIT_AUTO)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, Zeroize)]
#[serde(default)]
pub struct Settings {
    pub terminal: TerminalSettings,
    pub ai: AiSettings,
    pub updated_at: i64,
}
