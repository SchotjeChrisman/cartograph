//! Pass 2: the agent splits one system into parts, at most two levels deep, and every file of the
//! system must land in exactly one leaf part.

use std::collections::{HashMap, HashSet};

use serde::Deserialize;

use super::patterns::PatternIndex;
use super::{ReplyError, Text, accept, checked_text, listed};
use crate::output::{checked_paragraph, checked_tags, parse_json};

const MAX_PARTS_PER_NODE: usize = 50;
const MAX_DEPTH: usize = 2;

/// A system as pass 2 described and split it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SystemMap {
    pub description: String,
    pub tags: Vec<String>,
    pub parts: Vec<PartPlan>,
}

/// A part with either sub-parts or, as a leaf, its files in path order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PartPlan {
    pub name: String,
    pub description: String,
    pub tags: Vec<String>,
    pub parts: Vec<PartPlan>,
    pub files: Vec<String>,
}

#[derive(Deserialize)]
struct Reply {
    description: String,
    tags: Vec<String>,
    parts: Vec<PartReply>,
}

#[derive(Deserialize)]
struct PartReply {
    name: String,
    description: String,
    tags: Vec<String>,
    #[serde(default)]
    patterns: Vec<String>,
    #[serde(default)]
    parts: Vec<PartReply>,
    /// Takes every file of the system that no pattern claims.
    #[serde(default)]
    rest: bool,
}

/// A checked part before files are placed; leaves are numbered in reply order.
struct Draft {
    text: Text,
    children: Vec<Draft>,
    leaf: Option<usize>,
}

/// Leaf patterns collected while drafting, by leaf number.
#[derive(Default)]
struct Leaves {
    patterns: Vec<Vec<String>>,
    /// The rest leaf's number and name.
    rest: Option<(usize, String)>,
}

/// Checks a pass-2 reply for a system holding `files` (in path order). `kept_parts` names the
/// system's parts that stay on a remap; new parts directly under the system may not reuse them.
pub fn validate_parts(
    reply: &str,
    files: &[&str],
    kept_parts: &[String],
) -> Result<SystemMap, ReplyError> {
    let reply: Reply = parse_json(reply)?;
    let mut problems = Vec::new();
    let description = checked_paragraph("description", &reply.description)
        .and_then(|description| Ok((description, checked_tags(&reply.tags)?)));
    let (description, tags) = description.unwrap_or_else(|error| {
        problems.push(format!("system: {error}"));
        Default::default()
    });
    let mut leaves = Leaves::default();
    for part in &reply.parts {
        if kept_parts
            .iter()
            .any(|kept| kept.eq_ignore_ascii_case(part.name.trim()))
        {
            problems.push(format!(
                "part name `{}` belongs to a part that stays; pick another",
                part.name
            ));
        }
    }
    let drafts = draft_parts(reply.parts, 1, &mut leaves, &mut problems);
    let leaf_files = place_files(&leaves, files, &mut problems);
    let parts = drafts
        .into_iter()
        .map(|draft| finish(draft, &leaf_files))
        .collect();
    accept(
        SystemMap {
            description,
            tags,
            parts,
        },
        problems,
    )
}

fn draft_parts(
    parts: Vec<PartReply>,
    depth: usize,
    leaves: &mut Leaves,
    problems: &mut Vec<String>,
) -> Vec<Draft> {
    if parts.is_empty() || parts.len() > MAX_PARTS_PER_NODE {
        problems.push(format!(
            "give 1 to {MAX_PARTS_PER_NODE} parts per part list"
        ));
    }
    let mut sibling_names = HashSet::new();
    parts
        .into_iter()
        .filter_map(|part| {
            let text = match checked_text(&part.name, &part.description, &part.tags) {
                Ok(text) => text,
                Err(error) => {
                    problems.push(format!("part `{}`: {error}", part.name));
                    return None;
                }
            };
            if !sibling_names.insert(text.name.to_lowercase()) {
                problems.push(format!(
                    "part name `{}` is used twice among siblings",
                    text.name
                ));
            }
            Some(draft_part(part, text, depth, leaves, problems))
        })
        .collect()
}

fn draft_part(
    part: PartReply,
    text: Text,
    depth: usize,
    leaves: &mut Leaves,
    problems: &mut Vec<String>,
) -> Draft {
    let name = &text.name;
    let kinds = [!part.patterns.is_empty(), !part.parts.is_empty(), part.rest];
    if kinds.iter().filter(|given| **given).count() != 1 {
        problems.push(format!(
            "part `{name}` needs exactly one of `patterns`, `parts` or `rest`"
        ));
    }
    if part.rest && depth > 1 {
        problems.push(format!(
            "part `{name}`: only a part directly under the system may be `rest`"
        ));
    }
    if part.rest && depth == 1 && leaves.rest.is_some() {
        problems.push(format!("part `{name}`: only one part may be `rest`"));
    }
    if !part.parts.is_empty() {
        if depth == MAX_DEPTH {
            problems.push(format!(
                "part `{name}`: at most {MAX_DEPTH} levels of parts below a system"
            ));
        }
        let children = draft_parts(part.parts, depth + 1, leaves, problems);
        return Draft {
            text,
            children,
            leaf: None,
        };
    }
    let leaf = leaves.patterns.len();
    if part.rest && leaves.rest.is_none() {
        leaves.rest = Some((leaf, text.name.clone()));
    }
    leaves.patterns.push(part.patterns);
    Draft {
        text,
        children: Vec::new(),
        leaf: Some(leaf),
    }
}

/// The files of each leaf, by longest pattern match; unmatched files go to the rest leaf.
fn place_files(leaves: &Leaves, files: &[&str], problems: &mut Vec<String>) -> Vec<Vec<String>> {
    let (index, pattern_problems) = PatternIndex::build(
        leaves
            .patterns
            .iter()
            .enumerate()
            .map(|(leaf, patterns)| (leaf, &patterns[..])),
    );
    problems.extend(pattern_problems);
    let mut leaf_files = vec![Vec::new(); leaves.patterns.len()];
    let mut hits: HashMap<&str, usize> = HashMap::new();
    let mut uncovered = Vec::new();
    for file in files {
        let leaf = match index.matching(file) {
            Some(found) => {
                *hits.entry(found.pattern).or_default() += 1;
                Some(found.owner)
            }
            None => leaves.rest.as_ref().map(|(rest, _)| *rest),
        };
        match leaf {
            Some(leaf) => leaf_files[leaf].push(file.to_string()),
            None => uncovered.push(*file),
        }
    }
    if !uncovered.is_empty() {
        problems.push(listed(
            &format!("{} files are in no part", uncovered.len()),
            &uncovered,
        ));
    }
    let mut unmatched: Vec<&str> = index
        .patterns()
        .filter(|pattern| !hits.contains_key(pattern))
        .collect();
    unmatched.sort_unstable();
    for pattern in unmatched {
        problems.push(format!("pattern `{pattern}` matches no file it could hold"));
    }
    if let Some((rest, name)) = &leaves.rest
        && leaf_files[*rest].is_empty()
    {
        problems.push(format!("rest part `{name}` holds no files; drop it"));
    }
    leaf_files
}

fn finish(draft: Draft, leaf_files: &[Vec<String>]) -> PartPlan {
    PartPlan {
        name: draft.text.name,
        description: draft.text.description,
        tags: draft.text.tags,
        files: draft
            .leaf
            .map(|leaf| leaf_files[leaf].clone())
            .unwrap_or_default(),
        parts: draft
            .children
            .into_iter()
            .map(|child| finish(child, leaf_files))
            .collect(),
    }
}
