//! A fake `claude` on PATH, so `cartograph describe` maps the Rust fixture without a model.

use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::Output;

use serde_json::{Value, json};

use crate::common::{TestDir, command, indexed_project};

const PASS_ONE: &str = "into the systems a developer would name";

/// A `claude` that answers like `claude -p --output-format json`: pass 1 splits the Rust fixture
/// into App and Core, pass 2 gives each one part. Every call is logged to `calls.log`.
pub fn fake_claude(test: &str) -> TestDir {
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
pub fn failing_claude(test: &str) -> TestDir {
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

pub fn calls(bin: &TestDir) -> usize {
    std::fs::read_to_string(bin.path().join("calls.log")).map_or(0, |log| log.lines().count())
}

pub fn describe(bin: &TestDir, dir: &Path, args: &[&str]) -> Output {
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

/// `indexed_project`, mapped into the systems App and Core with one part each.
pub fn mapped_project(name: &str) -> TestDir {
    let project = indexed_project(name);
    let bin = fake_claude(name);
    let output = describe(&bin, project.path(), &[]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    project
}
