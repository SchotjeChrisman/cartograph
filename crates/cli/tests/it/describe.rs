use std::path::Path;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::common::{TestDir, command, indexed_project};
use crate::fake_claude::{calls, describe, failing_claude, fake_claude};

/// How long a background run may take before a test gives up on it.
const RUN_TIMEOUT: Duration = Duration::from_secs(60);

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
