//! File patterns the agent writes: a directory prefix ending in `/` or an exact relative path.
//! A file belongs to the longest pattern that matches it.

use std::collections::HashMap;

// ponytail: no globs; match through the installed `ignore` crate if prefixes prove too coarse.

/// Patterns of several owners, indexed for longest-match lookups.
#[derive(Debug, Default)]
pub struct PatternIndex {
    owner_of: HashMap<String, usize>,
}

/// The pattern a file matched and the owner that wrote it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Match<'a> {
    pub pattern: &'a str,
    pub owner: usize,
}

impl PatternIndex {
    /// Indexes each `(owner, patterns)` group. Malformed and repeated patterns are left out and
    /// described in the returned problems.
    pub fn build<'a>(
        groups: impl IntoIterator<Item = (usize, &'a [String])>,
    ) -> (PatternIndex, Vec<String>) {
        let mut index = PatternIndex::default();
        let mut problems = Vec::new();
        for (owner, patterns) in groups {
            for pattern in patterns {
                if let Err(problem) = check_syntax(pattern) {
                    problems.push(problem);
                } else if index.owner_of.contains_key(pattern) {
                    problems.push(format!("pattern `{pattern}` is given more than once"));
                } else {
                    index.owner_of.insert(pattern.clone(), owner);
                }
            }
        }
        (index, problems)
    }

    /// The longest pattern matching `path`: the exact path, else its deepest listed folder.
    pub fn matching(&self, path: &str) -> Option<Match<'_>> {
        let exact = std::iter::once(path);
        let folders = path.rmatch_indices('/').map(|(slash, _)| &path[..=slash]);
        exact.chain(folders).find_map(|candidate| {
            self.owner_of
                .get_key_value(candidate)
                .map(|(pattern, owner)| Match {
                    pattern,
                    owner: *owner,
                })
        })
    }

    pub fn patterns(&self) -> impl Iterator<Item = &str> {
        self.owner_of.keys().map(String::as_str)
    }
}

fn check_syntax(pattern: &str) -> Result<(), String> {
    let problem = if pattern.is_empty() {
        "is empty"
    } else if pattern.starts_with('/') {
        "must be relative to the project root, without a leading `/`"
    } else if pattern.contains('*') {
        "may not hold `*`; use a folder ending in `/` or an exact path"
    } else if pattern.split('/').any(|segment| segment == "..") {
        "may not hold `..`"
    } else {
        return Ok(());
    };
    Err(format!("pattern `{pattern}` {problem}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strings(patterns: &[&str]) -> Vec<String> {
        patterns.iter().map(|p| p.to_string()).collect()
    }

    #[test]
    fn the_longest_pattern_wins() {
        let outer = strings(&["src/"]);
        let inner = strings(&["src/map/", "src/map/main.rs"]);
        let (index, problems) = PatternIndex::build([(0, &outer[..]), (1, &inner[..])]);
        assert!(problems.is_empty());
        let owner = |path| index.matching(path).map(|found| found.owner);
        assert_eq!(owner("src/lib.rs"), Some(0));
        assert_eq!(owner("src/map/view.rs"), Some(1));
        assert_eq!(
            index.matching("src/map/main.rs").unwrap().pattern,
            "src/map/main.rs"
        );
        assert_eq!(owner("tests/a.rs"), None);
        assert_eq!(owner("src"), None, "a folder pattern needs the slash");
    }

    #[test]
    fn malformed_and_repeated_patterns_are_reported() {
        let first = strings(&["", "/abs/", "src/*.rs", "a/../b/", "ok/", "a..b.rs"]);
        let second = strings(&["ok/"]);
        let (index, problems) = PatternIndex::build([(0, &first[..]), (1, &second[..])]);
        assert_eq!(problems.len(), 5, "{problems:?}");
        assert_eq!(index.matching("a..b.rs").unwrap().owner, 0);
        assert_eq!(index.matching("ok/x.rs").unwrap().owner, 0);
    }
}
