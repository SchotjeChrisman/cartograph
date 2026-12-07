//! Pass 1: the agent splits the project, or on a remap the files no system covers, into systems.

use std::collections::{HashMap, HashSet};

use serde::Deserialize;

use super::patterns::PatternIndex;
use super::{ReplyError, Text, accept, checked_text, listed};
use crate::output::parse_json;

const MAX_SYSTEMS: usize = 30;

/// A system already on the map, as pass 1 of a remap sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExistingSystem {
    pub name: String,
    pub patterns: Vec<String>,
}

/// A system as pass 1 decided it, checked against the files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SystemPlan {
    pub name: String,
    pub description: String,
    pub tags: Vec<String>,
    pub patterns: Vec<String>,
    /// The index of the existing system whose name this one repeats; its patterns grow by these.
    pub extends: Option<usize>,
}

#[derive(Deserialize)]
struct Reply {
    systems: Vec<SystemReply>,
}

#[derive(Deserialize)]
struct SystemReply {
    name: String,
    description: String,
    tags: Vec<String>,
    patterns: Vec<String>,
}

/// Checks a pass-1 reply. `files` are all mapped files; those no existing pattern covers must
/// each end up in a system, and no new pattern may take a file another system already holds.
pub fn validate_systems(
    reply: &str,
    files: &[&str],
    existing: &[ExistingSystem],
) -> Result<Vec<SystemPlan>, ReplyError> {
    let reply: Reply = parse_json(reply)?;
    let mut problems = Vec::new();
    if reply.systems.is_empty() || reply.systems.len() > MAX_SYSTEMS {
        problems.push(format!("give 1 to {MAX_SYSTEMS} systems"));
    }
    let plans = plan_systems(reply.systems, existing, &mut problems);
    check_coverage(&plans, files, existing, &mut problems);
    accept(plans, problems)
}

fn plan_systems(
    systems: Vec<SystemReply>,
    existing: &[ExistingSystem],
    problems: &mut Vec<String>,
) -> Vec<SystemPlan> {
    let existing_by_name: HashMap<String, usize> = existing
        .iter()
        .enumerate()
        .map(|(index, system)| (system.name.to_lowercase(), index))
        .collect();
    let mut seen = HashSet::new();
    let mut plans = Vec::new();
    for system in systems {
        let Text {
            name,
            description,
            tags,
        } = match checked_text(&system.name, &system.description, &system.tags) {
            Ok(text) => text,
            Err(error) => {
                problems.push(format!("system `{}`: {error}", system.name));
                continue;
            }
        };
        if !seen.insert(name.to_lowercase()) {
            problems.push(format!("system name `{name}` is used twice"));
        }
        if system.patterns.is_empty() {
            problems.push(format!("system `{name}` has no patterns"));
        }
        plans.push(SystemPlan {
            extends: existing_by_name.get(&name.to_lowercase()).copied(),
            name,
            description,
            tags,
            patterns: system.patterns,
        });
    }
    plans
}

/// Owners are existing systems by index, then planned systems after them, unless a plan
/// extends an existing system, whose owner it then shares.
fn check_coverage(
    plans: &[SystemPlan],
    files: &[&str],
    existing: &[ExistingSystem],
    problems: &mut Vec<String>,
) {
    let old_groups = existing
        .iter()
        .enumerate()
        .map(|(index, system)| (index, &system.patterns[..]));
    let new_groups = plans.iter().enumerate().map(|(index, plan)| {
        let owner = plan.extends.unwrap_or(existing.len() + index);
        (owner, &plan.patterns[..])
    });
    let (before, _) = PatternIndex::build(old_groups.clone());
    let (after, pattern_problems) = PatternIndex::build(old_groups.chain(new_groups));
    problems.extend(pattern_problems);

    let owner_name = |owner: usize| match existing.get(owner) {
        Some(system) => system.name.as_str(),
        None => plans[owner - existing.len()].name.as_str(),
    };
    let mut hits: HashMap<&str, usize> = HashMap::new();
    let mut uncovered = Vec::new();
    for file in files {
        let now = after.matching(file);
        if let Some(found) = now {
            *hits.entry(found.pattern).or_default() += 1;
        }
        match (before.matching(file), now) {
            (None, None) => uncovered.push(*file),
            (Some(old), Some(new)) if old.owner != new.owner => problems.push(format!(
                "pattern `{}` would take {file} from system `{}`",
                new.pattern,
                owner_name(old.owner)
            )),
            _ => {}
        }
    }
    if !uncovered.is_empty() {
        problems.push(listed(
            &format!("{} files are in no system", uncovered.len()),
            &uncovered,
        ));
    }
    for plan in plans {
        for pattern in &plan.patterns {
            if !hits.contains_key(pattern.as_str()) {
                problems.push(format!(
                    "pattern `{pattern}` of system `{}` matches no file it could hold",
                    plan.name
                ));
            }
        }
    }
}
