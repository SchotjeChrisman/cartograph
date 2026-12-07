use describe::{ExistingSystem, ReplyError, validate_parts, validate_systems};
use serde_json::{Value, json};

fn system(name: &str, patterns: &[&str]) -> Value {
    json!({"name": name, "description": format!("{name} does things."), "tags": ["t"], "patterns": patterns})
}

fn systems_reply(systems: &[Value]) -> String {
    format!(
        "Here is the split:\n```json\n{}\n```",
        json!({ "systems": systems })
    )
}

fn existing(name: &str, patterns: &[&str]) -> ExistingSystem {
    ExistingSystem {
        name: name.to_string(),
        patterns: patterns.iter().map(|p| p.to_string()).collect(),
    }
}

fn leaf(name: &str, patterns: &[&str]) -> Value {
    json!({"name": name, "description": "A part.", "tags": ["t"], "patterns": patterns})
}

fn rest(name: &str) -> Value {
    json!({"name": name, "description": "The rest.", "tags": ["t"], "rest": true})
}

fn branch(name: &str, parts: &[Value]) -> Value {
    json!({"name": name, "description": "A group.", "tags": ["t"], "parts": parts})
}

fn parts_reply(parts: &[Value]) -> String {
    json!({"description": "The system.", "tags": ["core"], "parts": parts}).to_string()
}

fn problems(result: Result<impl std::fmt::Debug, ReplyError>) -> Vec<String> {
    result.expect_err("the reply should be rejected").problems
}

fn mentions(problems: &[String], text: &str) -> bool {
    problems.iter().any(|problem| problem.contains(text))
}

#[test]
fn a_first_split_covers_every_file() {
    let files = ["cli/main.rs", "graph/lib.rs", "graph/store.rs"];
    let reply = systems_reply(&[system("CLI", &["cli/"]), system("Graph", &["graph/"])]);

    let plans = validate_systems(&reply, &files, &[]).unwrap();

    assert_eq!(plans.len(), 2);
    assert_eq!(plans[1].patterns, ["graph/"]);
    assert_eq!(plans[1].extends, None);
}

#[test]
fn a_split_that_misses_files_lists_at_most_twenty() {
    let files: Vec<String> = (0..25).map(|n| format!("loose/{n:02}.rs")).collect();
    let mut files: Vec<&str> = files.iter().map(String::as_str).collect();
    files.push("cli/main.rs");
    let reply = systems_reply(&[system("CLI", &["cli/"])]);

    let found = problems(validate_systems(&reply, &files, &[]));

    assert!(mentions(&found, "25 files are in no system"), "{found:?}");
    assert!(mentions(&found, "loose/19.rs and 5 more"), "{found:?}");
    assert!(!mentions(&found, "loose/20.rs"));
}

#[test]
fn a_remap_extends_a_system_by_name_and_may_not_take_files_from_another() {
    let files = ["src/a.rs", "src/x/old.rs", "src/x/new.rs", "web/app.js"];
    let map = [
        existing("Core", &["src/"]),
        existing("Web", &["web/app.js"]),
    ];

    let extended = systems_reply(&[system("core", &["src/x/new.rs"])]);
    let plans = validate_systems(&extended, &files, &map).unwrap();
    assert_eq!(plans[0].extends, Some(0));

    let stealing = systems_reply(&[system("Extras", &["src/x/"])]);
    let found = problems(validate_systems(&stealing, &files, &map));
    assert!(
        mentions(
            &found,
            "pattern `src/x/` would take src/x/old.rs from system `Core`"
        ),
        "{found:?}"
    );
}

#[test]
fn a_remap_needs_new_systems_only_for_uncovered_files() {
    let files = ["src/a.rs", "tools/gen.rs"];
    let map = [existing("Core", &["src/"])];
    let reply = systems_reply(&[system("Tools", &["tools/"]), system("Ghost", &["ghost/"])]);

    let found = problems(validate_systems(&reply, &files, &map));

    assert_eq!(
        found,
        ["pattern `ghost/` of system `Ghost` matches no file it could hold"]
    );
}

#[test]
fn bad_systems_are_each_reported() {
    let files = ["a/x.rs"];
    let too_many: Vec<Value> = (0..31).map(|n| system(&format!("S{n}"), &["a/"])).collect();
    assert!(mentions(
        &problems(validate_systems(&systems_reply(&too_many), &files, &[])),
        "give 1 to 30 systems"
    ));

    let reply = systems_reply(&[
        system("Same", &["a/"]),
        system("same", &["/abs/", "a/"]),
        json!({"name": "", "description": "x", "tags": ["t"], "patterns": ["b/"]}),
        system("Empty", &[]),
    ]);
    let found = problems(validate_systems(&reply, &files, &[]));
    for expected in [
        "system name `same` is used twice",
        "pattern `/abs/` must be relative",
        "pattern `a/` is given more than once",
        "system ``: invalid description: name must be one line",
        "system `Empty` has no patterns",
    ] {
        assert!(mentions(&found, expected), "{expected} in {found:?}");
    }
}

#[test]
fn replies_that_are_not_json_are_rejected_with_the_reason() {
    let found = problems(validate_systems(
        "I could not read the code.",
        &["a.rs"],
        &[],
    ));
    assert_eq!(found, ["the model reply holds no JSON object"]);
}

#[test]
fn five_thousand_files_split_by_prefixes_and_a_rest_part() {
    let files: Vec<String> = (0..5000)
        .map(|n| match n % 4 {
            0 => format!("engine/parse/f{n}.rs"),
            1 => format!("engine/run/f{n}.rs"),
            2 => format!("store/f{n}.rs"),
            _ => format!("misc/deep/er/f{n}.rs"),
        })
        .collect();
    let files: Vec<&str> = files.iter().map(String::as_str).collect();
    let reply = parts_reply(&[
        branch(
            "Engine",
            &[
                leaf("Parser", &["engine/parse/"]),
                leaf("Runner", &["engine/run/"]),
            ],
        ),
        leaf("Store", &["store/"]),
        rest("Other"),
    ]);

    let map = validate_parts(&reply, &files, &[]).unwrap();

    let engine = &map.parts[0];
    assert!(engine.files.is_empty());
    assert_eq!(engine.parts[0].files.len(), 1250);
    assert_eq!(engine.parts[1].files.len(), 1250);
    assert_eq!(map.parts[1].files.len(), 1250);
    assert_eq!(map.parts[2].files.len(), 1250);
    assert!(map.parts[2].files.iter().all(|f| f.starts_with("misc/")));
    assert_eq!(map.tags, ["core"]);
}

#[test]
fn every_file_must_land_in_a_part() {
    let files = ["a/x.rs", "b/y.rs"];
    let found = problems(validate_parts(
        &parts_reply(&[leaf("A", &["a/"])]),
        &files,
        &[],
    ));
    assert_eq!(found, ["1 files are in no part: b/y.rs"]);
}

#[test]
fn the_shape_of_the_part_tree_is_enforced() {
    let files = ["a/x.rs", "b/y.rs", "c/z.rs"];
    let reply = parts_reply(&[
        branch(
            "Deep",
            &[
                branch("Deeper", &[leaf("Deepest", &["a/"])]),
                rest("Inner rest"),
            ],
        ),
        json!({"name": "Both", "description": "x", "tags": ["t"], "patterns": ["b/"], "parts": [leaf("B", &["c/"])]}),
        json!({"name": "Neither", "description": "x", "tags": ["t"]}),
        leaf("Twin", &["missing/"]),
        leaf("twin", &["b/"]),
        rest("Rest one"),
        rest("Rest two"),
    ]);

    let found = problems(validate_parts(&reply, &files, &[]));

    for expected in [
        "part `Deeper`: at most 2 levels of parts below a system",
        "part `Inner rest`: only a part directly under the system may be `rest`",
        "part `Both` needs exactly one of `patterns`, `parts` or `rest`",
        "part `Neither` needs exactly one of `patterns`, `parts` or `rest`",
        "part name `twin` is used twice among siblings",
        "pattern `missing/` matches no file it could hold",
        "part `Rest two`: only one part may be `rest`",
    ] {
        assert!(mentions(&found, expected), "{expected} in {found:?}");
    }
}

#[test]
fn a_rest_part_with_nothing_left_over_is_rejected() {
    let reply = parts_reply(&[leaf("A", &["a/"]), rest("Rest")]);
    let found = problems(validate_parts(&reply, &["a/x.rs"], &[]));
    assert_eq!(found, ["rest part `Rest` holds no files; drop it"]);
}

#[test]
fn a_node_holds_at_most_fifty_parts() {
    let files: Vec<String> = (0..51).map(|n| format!("p{n}/f.rs")).collect();
    let files: Vec<&str> = files.iter().map(String::as_str).collect();
    let parts: Vec<Value> = (0..51)
        .map(|n| leaf(&format!("P{n}"), &[&format!("p{n}/")]))
        .collect();
    let found = problems(validate_parts(&parts_reply(&parts), &files, &[]));
    assert_eq!(found, ["give 1 to 50 parts per part list"]);
}

#[test]
fn new_parts_may_not_reuse_the_names_of_parts_that_stay() {
    let reply = parts_reply(&[leaf("parser", &["a/"])]);
    let found = problems(validate_parts(&reply, &["a/x.rs"], &["Parser".to_string()]));
    assert_eq!(
        found,
        ["part name `parser` belongs to a part that stays; pick another"]
    );
}
