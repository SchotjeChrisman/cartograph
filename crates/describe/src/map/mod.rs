//! Mapping the project: an agent splits it into systems (pass 1), then each system into parts
//! (pass 2). This module checks what the agent answers against the real file list.

mod parts;
mod patterns;
mod prompts;
mod systems;

use std::fmt;

use crate::output::{OutputError, checked_name, checked_paragraph, checked_tags};

pub use parts::{PartPlan, SystemMap, validate_parts};
pub use prompts::{Remap, pass_one_prompt, pass_two_prompt};
pub use systems::{ExistingSystem, SystemPlan, validate_systems};

/// How many files an error lists before it only counts the rest.
const LISTED_FILES: usize = 20;

/// Everything wrong with a reply, in words the agent can act on when it retries.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReplyError {
    pub problems: Vec<String>,
}

impl fmt::Display for ReplyError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "the reply was rejected:")?;
        for problem in &self.problems {
            write!(formatter, "\n- {problem}")?;
        }
        Ok(())
    }
}

impl std::error::Error for ReplyError {}

impl From<OutputError> for ReplyError {
    fn from(error: OutputError) -> Self {
        ReplyError {
            problems: vec![error.to_string()],
        }
    }
}

/// A name, description and tags, checked by the same rules as every description.
struct Text {
    name: String,
    description: String,
    tags: Vec<String>,
}

fn checked_text(name: &str, description: &str, tags: &[String]) -> Result<Text, OutputError> {
    Ok(Text {
        name: checked_name(name)?,
        description: checked_paragraph("description", description)?,
        tags: checked_tags(tags)?,
    })
}

/// Ok when nothing was found, otherwise the problems as an error.
fn accept<T>(value: T, problems: Vec<String>) -> Result<T, ReplyError> {
    if problems.is_empty() {
        Ok(value)
    } else {
        Err(ReplyError { problems })
    }
}

/// "`what`: a, b, c and 7 more", naming at most [`LISTED_FILES`] files.
fn listed(what: &str, files: &[&str]) -> String {
    let shown = files[..files.len().min(LISTED_FILES)].join(", ");
    let hidden = files.len().saturating_sub(LISTED_FILES);
    if hidden == 0 {
        format!("{what}: {shown}")
    } else {
        format!("{what}: {shown} and {hidden} more")
    }
}
