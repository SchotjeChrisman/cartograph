use std::path::Path;

use serde_json::{Value, json};

use crate::Result;

/// Tools the strict hook guards.
const GUARDED_TOOLS: &str = "Read|Grep";
const STRICT_HOOK_COMMAND_PREFIX: &str = "cartograph hook";
const MAPPING_HOOK_COMMAND_PREFIX: &str = "cartograph ";
const MAPPING_HOOK_COMMAND_SUFFIX: &str = " describe --background --cooldown";
/// Only a fresh session maps, not a resumed or compacted one.
const SESSION_START_MATCHER: &str = "startup";

/// The PreToolUse hook that sends Read and Grep through `cartograph hook`.
pub fn with_strict_hook(settings: Value, project: &Path) -> Result<Value> {
    let command = format!(
        "{STRICT_HOOK_COMMAND_PREFIX} --root {}",
        project.to_string_lossy()
    );
    with_hook(settings, "PreToolUse", GUARDED_TOOLS, &command)
}

/// The SessionStart hook that maps the project in the background, at most once per cooldown.
pub fn with_mapping_hook(settings: Value, project: &Path) -> Result<Value> {
    let command = format!(
        "{MAPPING_HOOK_COMMAND_PREFIX}--root {}{MAPPING_HOOK_COMMAND_SUFFIX}",
        project.to_string_lossy()
    );
    with_hook(settings, "SessionStart", SESSION_START_MATCHER, &command)
}

/// `settings` with one cartograph hook for `event`: an earlier entry install wrote for that event
/// is replaced, other hooks are kept, other `cartograph` commands among them.
fn with_hook(mut settings: Value, event: &str, matcher: &str, command: &str) -> Result<Value> {
    let hooks = settings
        .as_object_mut()
        .expect("caller passes a JSON object")
        .entry("hooks")
        .or_insert_with(|| json!({}))
        .as_object_mut()
        .ok_or("`hooks` in the settings file is not an object")?;
    let entries = hooks
        .entry(event)
        .or_insert_with(|| json!([]))
        .as_array_mut()
        .ok_or_else(|| format!("`hooks.{event}` in the settings file is not an array"))?;
    entries.retain(|entry| !is_cartograph_entry(entry));
    entries.push(json!({
        "matcher": matcher,
        "hooks": [{ "type": "command", "command": command }],
    }));
    Ok(settings)
}

fn is_cartograph_entry(entry: &Value) -> bool {
    entry["hooks"].as_array().is_some_and(|hooks| {
        hooks
            .iter()
            .any(|hook| hook["command"].as_str().is_some_and(is_installed_command))
    })
}

/// A command install writes, for any project root.
fn is_installed_command(command: &str) -> bool {
    command.starts_with(STRICT_HOOK_COMMAND_PREFIX)
        || (command.starts_with(MAPPING_HOOK_COMMAND_PREFIX)
            && command.ends_with(MAPPING_HOOK_COMMAND_SUFFIX))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registers_once_and_keeps_foreign_hooks() {
        let foreign = json!({"matcher": "Bash", "hooks": [{"type": "command", "command": "lint"}]});
        let existing = json!({"hooks": {"PreToolUse": [foreign.clone()]}});
        let once = with_strict_hook(existing, Path::new("/p")).unwrap();
        let twice = with_strict_hook(once.clone(), Path::new("/p")).unwrap();
        assert_eq!(once, twice);
        let entries = twice["hooks"]["PreToolUse"].as_array().unwrap();
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0], foreign);
        assert_eq!(
            entries[1]["hooks"][0]["command"],
            "cartograph hook --root /p"
        );
    }

    #[test]
    fn the_mapping_hook_sits_beside_the_strict_hook_and_foreign_session_hooks() {
        let foreign =
            json!({"matcher": "startup", "hooks": [{"type": "command", "command": "greet"}]});
        let own_query = json!({"matcher": "resume", "hooks": [{"type": "command", "command": "cartograph status"}]});
        let moved = json!({"matcher": "startup", "hooks": [{"type": "command",
            "command": "cartograph --root /old describe --background --cooldown"}]});
        let existing =
            json!({"hooks": {"SessionStart": [foreign.clone(), own_query.clone(), moved]}});
        let strict = with_strict_hook(existing, Path::new("/p")).unwrap();
        let once = with_mapping_hook(strict, Path::new("/p")).unwrap();
        let twice = with_mapping_hook(once.clone(), Path::new("/p")).unwrap();

        assert_eq!(once, twice);
        assert_eq!(twice["hooks"]["PreToolUse"].as_array().unwrap().len(), 1);
        let session = twice["hooks"]["SessionStart"].as_array().unwrap();
        assert_eq!(session.len(), 3, "the hook of a moved project is replaced");
        assert_eq!((&session[0], &session[1]), (&foreign, &own_query));
        assert_eq!(session[2]["matcher"], "startup");
        assert_eq!(
            session[2]["hooks"][0]["command"],
            "cartograph --root /p describe --background --cooldown"
        );
    }

    #[test]
    fn a_hook_list_that_is_not_an_array_is_refused() {
        let settings = json!({"hooks": {"SessionStart": {}}});
        assert!(with_mapping_hook(settings, Path::new("/p")).is_err());
    }
}
