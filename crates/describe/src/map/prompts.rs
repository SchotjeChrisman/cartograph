//! What each pass tells the agent: the task, the reply format and a bounded view of the files.
//! The agent reads the code itself with its tools, so the prompt only says where to look.

use std::collections::BTreeMap;

use graph::FileRow;

use super::systems::ExistingSystem;

/// Most folder lines a digest shows; deeper folders are folded into their parents to fit.
const DIGEST_LINES: usize = 300;
/// Pass 2 lists every file of a system up to this many, and a folder digest above it.
const FILE_LIST_LIMIT: usize = 400;

/// How to read a digest line; folded folders count their whole subtree.
const DIGEST_HEADING: &str = "Folders, each with the files directly in it; a folder with nothing listed below it \
counts every file under it";

const REPLY_RULES: &str = "Patterns: a folder ending in `/` (for example `src/store/`) or one exact file path, \
relative to the project root, with no `*`, no leading `/` and no `..`. A file belongs to the longest pattern \
that matches it, and every pattern must match at least one listed file it would hold.\n\
Text: a name of at most 60 characters on one line, a description of one paragraph of at most 1200 \
characters saying what the part is for and why it matters, and 1 to 8 short lowercase tags.\n\
Reply with only the JSON object, no other text.\n";

const PASS_ONE_TASK: &str = "You are mapping a codebase for people who have not read it. Split the files \
below into the systems a developer would name when explaining the project: group by what the code does \
and how it is wired, not by folder names. Read manifests, READMEs and entry points with Read, Glob and \
Grep, and use the cartograph tools (overview, find, explore) to see how the code is linked. Give at most \
30 systems, and put every listed file in exactly one.\n\
Reply format: {\"systems\": [{\"name\": \"...\", \"description\": \"...\", \"tags\": [\"...\"], \
\"patterns\": [\"...\"]}]}\n";

const PASS_TWO_TASK: &str = "You are mapping one system of a codebase for people who have not read it. \
Read its code with Read, Glob and Grep, and use the cartograph tools (find, explore) to see how it is \
wired. Describe the system and split its files into parts by what they do, at most two levels deep: a \
part has either `patterns` (it is a leaf holding files) or `parts` (sub-parts), never both. Give at most \
50 parts in any list, with names unique among siblings. One part directly under the system may be \
`\"rest\": true` instead of having patterns; it takes every file of the system no pattern claims. Every \
listed file must end up in exactly one leaf.\n\
Reply format: {\"description\": \"...\", \"tags\": [\"...\"], \"parts\": [{\"name\": \"...\", \
\"description\": \"...\", \"tags\": [\"...\"], \"patterns\": [\"...\"]}, {\"name\": \"...\", \
\"description\": \"...\", \"tags\": [\"...\"], \"parts\": [...]}]}\n";

/// Pass 2 of a remap: which parts of the system stay and which are mapped again.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Remap {
    /// Parts that stay as they are; new parts may not reuse their names.
    pub kept_parts: Vec<String>,
    /// Parts whose files changed; their files are among those listed.
    pub stale_parts: Vec<String>,
}

/// The pass-1 prompt. `files` are the files to place: all mapped files on a first map, only the
/// ones no pattern covers on a remap, where `existing` lists the systems already on the map.
pub fn pass_one_prompt(files: &[&FileRow], existing: &[ExistingSystem]) -> String {
    let mut prompt = format!("{PASS_ONE_TASK}{REPLY_RULES}\n");
    if !existing.is_empty() {
        prompt.push_str(
            "The project is already mapped into the systems below. Place only the files listed \
further down, which no system covers yet. To add files to an existing system, return a system with \
its exact name and only the new patterns; a new pattern may not take files another system holds.\n",
        );
        for system in existing {
            prompt.push_str(&format!(
                "- {}: {}\n",
                system.name,
                system.patterns.join(" ")
            ));
        }
        prompt.push('\n');
    }
    prompt.push_str(&format!("Files by language: {}\n", language_counts(files)));
    prompt.push_str(&format!(
        "{DIGEST_HEADING}:\n{}",
        folder_digest(files.iter().map(|file| file.path.as_str()), DIGEST_LINES)
    ));
    prompt
}

/// The pass-2 prompt for one system holding `files` (in path order); on a remap only the files
/// of its stale parts and its unplaced files are listed.
pub fn pass_two_prompt(
    system: &ExistingSystem,
    description: Option<&str>,
    files: &[&str],
    remap: Option<&Remap>,
) -> String {
    let mut prompt = format!("{PASS_TWO_TASK}{REPLY_RULES}\n");
    prompt.push_str(&format!(
        "System: {}\nPatterns: {}\n",
        system.name,
        system.patterns.join(" ")
    ));
    if let Some(description) = description {
        prompt.push_str(&format!("Described as: {description}\n"));
    }
    if let Some(remap) = remap {
        prompt.push_str(&format!(
            "\nThis system is already mapped. These parts stay as they are; do not return them or \
reuse their names: {}.\nThese parts changed and are mapped again from the files below: {}. Keep the \
names of parts whose purpose is unchanged.\n",
            list_or_none(&remap.kept_parts),
            list_or_none(&remap.stale_parts)
        ));
    }
    if files.len() <= FILE_LIST_LIMIT {
        prompt.push_str(&format!("\nFiles ({}):\n", files.len()));
        for file in files {
            prompt.push_str(file);
            prompt.push('\n');
        }
    } else {
        prompt.push_str(&format!(
            "\n{DIGEST_HEADING} ({} files; list a folder with Glob to see its files):\n{}",
            files.len(),
            folder_digest(files.iter().copied(), DIGEST_LINES)
        ));
    }
    prompt
}

fn list_or_none(names: &[String]) -> String {
    if names.is_empty() {
        "none".to_string()
    } else {
        names.join(", ")
    }
}

/// "rust 120, typescript 30", most files first.
fn language_counts(files: &[&FileRow]) -> String {
    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    for file in files {
        *counts
            .entry(file.language.as_deref().unwrap_or("other"))
            .or_default() += 1;
    }
    let mut counts: Vec<_> = counts.into_iter().collect();
    counts.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
    let parts: Vec<String> = counts
        .iter()
        .map(|(language, count)| format!("{language} {count}"))
        .collect();
    parts.join(", ")
}

/// One line per folder with the files under it, in path order. Folders are cut to the deepest
/// level that fits in `max_lines`; if even top-level folders do not fit, the rest are counted in
/// a last "… N more folders omitted" line.
fn folder_digest<'a>(paths: impl Iterator<Item = &'a str>, max_lines: usize) -> String {
    let folders: Vec<&str> = paths
        .map(|path| path.rfind('/').map_or("", |slash| &path[..=slash]))
        .collect();
    let deepest = folders
        .iter()
        .map(|folder| folder.matches('/').count())
        .max()
        .unwrap_or(0);
    let mut counts = folded_counts(&folders, 1);
    for depth in (1..=deepest).rev() {
        let candidate = folded_counts(&folders, depth);
        if candidate.len() <= max_lines {
            counts = candidate;
            break;
        }
    }
    let mut lines: Vec<String> = counts
        .iter()
        .take(max_lines)
        .map(|(folder, count)| {
            let shown = if folder.is_empty() { "(root)" } else { folder };
            format!("{shown} {count}\n")
        })
        .collect();
    if counts.len() > max_lines {
        lines.push(format!(
            "… {} more folders omitted\n",
            counts.len() - max_lines
        ));
    }
    lines.concat()
}

/// File counts per folder, each folder cut to its first `depth` segments.
fn folded_counts<'a>(folders: &[&'a str], depth: usize) -> BTreeMap<&'a str, usize> {
    let mut counts = BTreeMap::new();
    for folder in folders {
        let cut = folder
            .match_indices('/')
            .nth(depth - 1)
            .map_or(*folder, |(slash, _)| &folder[..=slash]);
        *counts.entry(cut).or_default() += 1;
    }
    counts
}

#[cfg(test)]
mod tests {
    use super::*;
    use graph::{FileStatus, FileTags};

    fn file(path: &str, language: &str) -> FileRow {
        FileRow {
            id: 0,
            path: path.to_string(),
            repo: String::new(),
            language: Some(language.to_string()),
            content_hash: None,
            size_bytes: 0,
            mtime_ns: None,
            status: FileStatus::Parsed,
            tags: FileTags::default(),
            component: None,
        }
    }

    #[test]
    fn a_digest_that_fits_shows_every_folder() {
        let digest = folder_digest(
            ["main.rs", "src/a.rs", "src/b.rs", "src/map/c.rs"].into_iter(),
            10,
        );
        assert_eq!(digest, "(root) 1\nsrc/ 2\nsrc/map/ 1\n");
    }

    #[test]
    fn deep_folders_fold_into_their_parents_to_fit() {
        let paths: Vec<String> = (0..50).map(|n| format!("lib/m{n}/deep/f.rs")).collect();
        let digest = folder_digest(paths.iter().map(String::as_str), 10);
        assert_eq!(digest, "lib/ 50\n");
    }

    #[test]
    fn too_many_top_level_folders_are_cut_and_counted() {
        let paths: Vec<String> = (0..15).map(|n| format!("t{n:02}/f.rs")).collect();
        let digest = folder_digest(paths.iter().map(String::as_str), 10);
        assert_eq!(digest.lines().count(), 11);
        assert!(digest.ends_with("… 5 more folders omitted\n"), "{digest}");
    }

    #[test]
    fn pass_one_counts_languages_and_names_existing_systems_on_a_remap() {
        let files = [
            file("src/a.rs", "rust"),
            file("web/b.ts", "typescript"),
            file("src/c.rs", "rust"),
        ];
        let files: Vec<&FileRow> = files.iter().collect();
        let first = pass_one_prompt(&files, &[]);
        assert!(first.contains("Files by language: rust 2, typescript 1\n"));
        assert!(first.contains("src/ 2\nweb/ 1\n"));
        assert!(!first.contains("already mapped"));

        let existing = [ExistingSystem {
            name: "Core".to_string(),
            patterns: vec!["src/".to_string(), "lib.rs".to_string()],
        }];
        let remap = pass_one_prompt(&files[1..2], &existing);
        assert!(remap.contains("already mapped"));
        assert!(remap.contains("- Core: src/ lib.rs\n"));
        assert!(remap.contains("Files by language: typescript 1\n"));
    }

    #[test]
    fn pass_two_lists_files_when_they_fit_and_names_kept_and_stale_parts() {
        let system = ExistingSystem {
            name: "Core".to_string(),
            patterns: vec!["src/".to_string()],
        };
        let small = pass_two_prompt(
            &system,
            Some("Does the work."),
            &["src/a.rs", "src/b.rs"],
            None,
        );
        assert!(small.contains("System: Core\nPatterns: src/\nDescribed as: Does the work.\n"));
        assert!(small.contains("Files (2):\nsrc/a.rs\nsrc/b.rs\n"));

        let many: Vec<String> = (0..=FILE_LIST_LIMIT)
            .map(|n| format!("src/f{n}.rs"))
            .collect();
        let many: Vec<&str> = many.iter().map(String::as_str).collect();
        let remap = Remap {
            kept_parts: vec!["Parser".to_string()],
            stale_parts: vec!["Runner".to_string()],
        };
        let large = pass_two_prompt(&system, None, &many, Some(&remap));
        assert!(large.contains("src/ 401\n"));
        assert!(!large.contains("src/f0.rs"));
        assert!(large.contains("reuse their names: Parser."));
        assert!(large.contains("mapped again from the files below: Runner."));
    }
}
