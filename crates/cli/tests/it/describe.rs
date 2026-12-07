use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::Output;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::common::{TestDir, command, indexed_project};

const PASS_ONE: &str = "into the systems a developer would name";
/// How long a background run may take before a test gives up on it.
const RUN_TIMEOUT: Duration = Duration::from_secs(60);

/// A `claude` that answers like `claude -p --output-format json`: pass 1 splits the Rust fixture
/// into App and Core, pass 2 gives each one part. Every call is logged to `calls.log`.
fn fake_claude(test: &str) -> TestDir {
    let bin = TestDir::executable(&format!("fake-claude-{test}"));
    let result = |reply: Value| {
        json!({"type": "result", "subtype": "success", "is_error": false,
               "result": reply.to_string(), "total_cost_usd": 0.01})
        .to_string()
    };
    let system = |name: &str, pattern: &str| json!({"name": name, "description": format!("{name} code."), "tags": ["t"], "patterns": [pattern]});
    let one_part = |pattern: &str| {
        result(json!({"description": "Mapped.", "tags": ["t"], "parts": [
            {"name": "All of it", "description": "Everything.", "tags": ["t"], "patterns": [pattern]}
        ]}))
    };
    bin.write(
        "pass1.json",
        &result(json!({"systems": [
            system("App", "crates/app/"),
            system("Core", "crates/core_lib/"),
        ]})),
    );
    bin.write("app.json", &one_part("crates/app/"));
    bin.write("core.json", &one_part("crates/core_lib/"));
    write_script(
        &bin,
        &format!(
            "prompt=$(cat)\n\
             here=$(dirname \"$0\")\n\
             echo call >> \"$here/calls.log\"\n\
             case \"$prompt\" in\n\
             *\"{PASS_ONE}\"*) cat \"$here/pass1.json\" ;;\n\
             *\"System: App\"*) cat \"$here/app.json\" ;;\n\
             *\"System: Core\"*) cat \"$here/core.json\" ;;\n\
             *) echo '{{\"subtype\":\"error_during_execution\",\"is_error\":true,\"result\":null}}' ;;\n\
             esac\n"
        ),
    );
    bin
}

/// A `claude` whose every session ends without a reply.
fn failing_claude(test: &str) -> TestDir {
    let bin = TestDir::executable(&format!("failing-claude-{test}"));
    write_script(
        &bin,
        "cat > /dev/null\n\
         echo call >> \"$(dirname \"$0\")/calls.log\"\n\
         echo '{\"subtype\":\"error_during_execution\",\"is_error\":true,\"result\":null,\"total_cost_usd\":0.02}'\n",
    );
    bin
}

fn write_script(bin: &TestDir, body: &str) {
    bin.write("claude", &format!("#!/bin/sh\n{body}"));
    let path = bin.path().join("claude");
    let mut permissions = std::fs::metadata(&path).unwrap().permissions();
    permissions.set_mode(0o755);
    std::fs::set_permissions(&path, permissions).unwrap();
}

fn calls(bin: &TestDir) -> usize {
    std::fs::read_to_string(bin.path().join("calls.log")).map_or(0, |log| log.lines().count())
}

fn describe(bin: &TestDir, dir: &Path, args: &[&str]) -> Output {
    let path = format!(
        "{}:{}",
        bin.path().display(),
        std::env::var("PATH").unwrap()
    );
    command(dir)
        .env("PATH", path)
        .arg("describe")
        .args(args)
        .output()
        .unwrap()
}

fn status(bin: &TestDir, dir: &Path) -> Value {
    let output = describe(bin, dir, &["--status", "--json"]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).unwrap()
}

/// Waits until a run has started and finished.
fn wait_for_run(bin: &TestDir, dir: &Path) -> Value {
    let started = Instant::now();
    loop {
        let status = status(bin, dir);
        if status["job"].is_object() && status["job"]["running"] == false {
            return status;
        }
        assert!(started.elapsed() < RUN_TIMEOUT, "no finished run: {status}");
        std::thread::sleep(Duration::from_millis(100));
    }
}

#[test]
fn describe_maps_the_project_and_overview_shows_the_systems() {
    let project = indexed_project("describe-map");
    let dir = project.path();
    let bin = fake_claude("map");

    let output = describe(&bin, dir, &[]);

    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let text = String::from_utf8_lossy(&output.stdout);
    assert!(text.contains("run-1: mapped 2 systems"), "{text}");
    assert_eq!(calls(&bin), 3);
    let overview = crate::common::ok(dir, &["overview"]);
    assert!(
        overview.contains("App") && overview.contains("Core"),
        "{overview}"
    );
    let again = describe(&bin, dir, &[]);
    assert!(String::from_utf8_lossy(&again.stdout).contains("the map is current"));
}

#[test]
fn background_returns_at_once_with_nothing_on_stdout_and_two_starts_give_one_run() {
    let project = indexed_project("describe-background");
    let dir = project.path();
    let bin = fake_claude("background");

    let first = describe(&bin, dir, &["--background"]);
    let second = describe(&bin, dir, &["--background"]);

    for output in [&first, &second] {
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(output.stdout.is_empty(), "stdout becomes session context");
    }
    let finished = wait_for_run(&bin, dir);
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(finished["job"]["state"], "done");
    assert_eq!(calls(&bin), 3, "one pass 1 and one pass 2 per system, once");
    let status = status(&bin, dir);
    assert_eq!(
        (
            &status["mapped"],
            &status["systems"],
            &status["stale_systems"],
            &status["unplaced_files"]
        ),
        (&json!(true), &json!(2), &json!(0), &json!(0))
    );
    assert!(
        std::fs::read_to_string(dir.join(".cartograph/describe.log")).is_ok(),
        "the detached run logs to the graph folder"
    );
}

#[test]
fn status_before_any_run_says_not_mapped() {
    let project = indexed_project("describe-status");
    let output = command(project.path())
        .args(["describe", "--status"])
        .output()
        .unwrap();
    assert!(output.status.success());
    assert_eq!(
        String::from_utf8_lossy(&output.stdout).trim(),
        "not mapped yet; run `cartograph describe`"
    );
    let overview = crate::common::ok(project.path(), &["overview"]);
    assert!(
        overview.contains("not mapped yet; run `cartograph describe`"),
        "{overview}"
    );
}

#[test]
fn a_failed_run_holds_off_hook_runs_for_the_cooldown_but_not_the_button() {
    let project = indexed_project("describe-cooldown");
    let dir = project.path();
    let bin = failing_claude("cooldown");

    let failed = describe(&bin, dir, &[]);
    assert!(!failed.status.success());
    assert!(String::from_utf8_lossy(&failed.stderr).contains("failed: pass 1"));
    let after_failure = calls(&bin);
    assert_eq!(status(&bin, dir)["job"]["state"], "failed");

    let hook = describe(&bin, dir, &["--background", "--cooldown"]);
    assert!(hook.status.success() && hook.stdout.is_empty());
    std::thread::sleep(Duration::from_millis(1500));
    assert_eq!(
        calls(&bin),
        after_failure,
        "the hook waits out the cooldown"
    );

    let button = describe(&bin, dir, &["--background"]);
    assert!(button.status.success());
    let started = Instant::now();
    while calls(&bin) == after_failure {
        assert!(
            started.elapsed() < RUN_TIMEOUT,
            "the button run never called the agent"
        );
        std::thread::sleep(Duration::from_millis(100));
    }
    wait_for_run(&bin, dir);
}

#[test]
fn background_without_a_graph_is_a_note_not_a_failure() {
    let empty = TestDir::new("describe-no-graph");
    let output = command(empty.path())
        .args(["describe", "--background", "--cooldown"])
        .output()
        .unwrap();
    assert!(output.status.success());
    assert!(output.stdout.is_empty());
    assert!(String::from_utf8_lossy(&output.stderr).contains("no graph here"));
}
