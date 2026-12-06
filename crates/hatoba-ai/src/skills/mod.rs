//! Hatoba never runs a file from a skill; nothing here executes, extracts to disk or follows a
//! link.
//!
//! Imports come from untrusted folders and archives, so they are bounded: at most [`MAX_FILES`]
//! files and [`MAX_TOTAL_BYTES`] in total (declared and actually read), at most [`MAX_FILE_BYTES`]
//! read per file however large it claims to be, a bounded folder walk, and a bounded archive. An
//! import returns every problem it found as a [`SkillImport`] instead of stopping at the first;
//! only a source that cannot be read at all is a [`SkillError`].
//!
//! Skill text reaches the model as instructions, so nothing here logs a path or a file's content.

mod archive;
mod builtin;
mod folder;
mod frontmatter;
mod import;

#[cfg(test)]
mod tests;

use serde_json::{Map, Value};

use self::import::{normalize_path, trimmed_description_issue};

pub use self::archive::{read_zip, write_zip};
pub use self::builtin::{BUILTIN_NAME, VERSION_PLACEHOLDER, builtin_description, builtin_skill};
pub use self::folder::read_folder;
pub use self::frontmatter::{parse_skill_md, render_skill_md};

/// For `SKILL.md` the limit applies to the file as imported, and to the body once it is a
/// [`SkillPackage`].
pub const MAX_FILE_BYTES: usize = 32 * 1024;
pub const MAX_DESCRIPTION_CHARS: usize = 1024;
pub const MAX_FILES: usize = 200;
/// Bytes in one skill, all files together (the zip bomb guard).
pub const MAX_TOTAL_BYTES: usize = 5 * 1024 * 1024;

const SKILL_MD: &str = "SKILL.md";

#[must_use]
pub fn valid_name(name: &str) -> bool {
    (1..=64).contains(&name.len())
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SkillFileData {
    pub path: String,
    pub content: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SkillPackage {
    pub name: String,
    pub description: String,
    /// It never changes behavior: `allowed-tools` does not touch approvals.
    pub frontmatter: Map<String, Value>,
    /// `SKILL.md` without its frontmatter, exactly as written (line endings included).
    pub body: String,
    pub files: Vec<SkillFileData>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SkipReason {
    NotText,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SkippedFile {
    pub path: String,
    pub reason: SkipReason,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SkillIssue {
    MissingSkillMd,
    InvalidFrontmatter(String),
    InvalidName(String),
    MissingDescription,
    DescriptionTooLong(usize),
    /// `size` is the declared size or the bytes actually read, whichever is larger. A file that is
    /// not text is skipped at any size.
    FileTooLarge {
        path: String,
        size: u64,
    },
    UnsafePath(String),
    /// A folder walk stops shortly after the limit, so the number found can be lower than the real
    /// number.
    TooManyFiles(usize),
    TooLarge(u64),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SkillImport {
    /// Otherwise present even when `issues` is not empty, with whatever could be read, so the
    /// caller can show it; a name or description that failed its check is kept as found. With
    /// `TooManyFiles` or `TooLarge`, only `SKILL.md` was read.
    pub package: Option<SkillPackage>,
    pub skipped: Vec<SkippedFile>,
    pub issues: Vec<SkillIssue>,
}

impl SkillImport {
    #[must_use]
    pub fn is_importable(&self) -> bool {
        self.issues.is_empty() && self.package.is_some()
    }
}

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum SkillError {
    #[error("I/O error: {0}")]
    Io(String),
    #[error("zip error: {0}")]
    Zip(String),
}

#[must_use]
pub fn validate(pkg: &SkillPackage) -> Vec<SkillIssue> {
    let mut issues = Vec::new();
    if !valid_name(&pkg.name) {
        issues.push(SkillIssue::InvalidName(pkg.name.clone()));
    }
    issues.extend(trimmed_description_issue(&pkg.description));
    if pkg.body.len() > MAX_FILE_BYTES {
        issues.push(SkillIssue::FileTooLarge {
            path: SKILL_MD.to_owned(),
            size: pkg.body.len() as u64,
        });
    }
    let mut seen = std::collections::HashSet::new();
    for file in &pkg.files {
        let usable = file.path != SKILL_MD
            && normalize_path(&file.path).as_deref() == Some(file.path.as_str())
            && seen.insert(file.path.as_str());
        if !usable {
            issues.push(SkillIssue::UnsafePath(file.path.clone()));
        }
        if file.content.len() > MAX_FILE_BYTES {
            issues.push(SkillIssue::FileTooLarge {
                path: file.path.clone(),
                size: file.content.len() as u64,
            });
        }
    }
    if pkg.files.len() + 1 > MAX_FILES {
        issues.push(SkillIssue::TooManyFiles(pkg.files.len() + 1));
    }
    let total = pkg.body.len() as u64
        + pkg
            .files
            .iter()
            .map(|f| f.content.len() as u64)
            .sum::<u64>();
    if total > MAX_TOTAL_BYTES as u64 {
        issues.push(SkillIssue::TooLarge(total));
    }
    issues
}
