use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use describe::{
    Agent, AgentCall, AgentOutcome, BackendError, FakeBackend, MAP_JOB_KIND, Mapper, Overrides,
    RunOutcome, RunReport, map_status,
};
use graph::{
    Claim, Component, ComponentId, ContentHash, FileFacts, FileRecord, FileStatus, FileTags,
    GraphDir, IndexerLock, JobState, Reader, Writer,
};
use serde_json::{Value, json};

const NOW: i64 = 1_700_000_000;
const PASS_ONE: &str = "into the systems a developer would name";
const PROJECT: [&str; 4] = [
    "engine/parse.rs",
    "engine/run.rs",
    "store/cache.rs",
    "store/db.rs",
];

struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Self {
        let path = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
            .join(format!("map-run-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        Scratch(path)
    }

    fn dir(&self) -> GraphDir {
        GraphDir::of_root(&self.0)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn now() -> i64 {
    NOW
}

fn facts(path: &str, content: &str) -> FileFacts {
    FileFacts {
        file: FileRecord {
            path: path.to_string(),
            repo: String::new(),
            language: Some("rust".to_string()),
            content_hash: Some(ContentHash::of_bytes(content.as_bytes())),
            size_bytes: content.len() as u64,
            mtime_ns: None,
            status: FileStatus::Parsed,
            status_detail: None,
            tags: FileTags::default(),
        },
        nodes: Vec::new(),
        edges: Vec::new(),
    }
}

/// Loads `files` with their own path as content, or `content` when given.
fn load(dir: &GraphDir, files: &[&str], content: Option<&str>) {
    let lock = IndexerLock::acquire(dir).unwrap();
    let mut writer = Writer::open(dir).unwrap();
    let facts: Vec<FileFacts> = files
        .iter()
        .map(|path| facts(path, content.unwrap_or(path)))
        .collect();
    writer.load(&lock, facts, 10, NOW).unwrap();
}

fn project(name: &str) -> (Scratch, GraphDir) {
    let scratch = Scratch::new(name);
    let dir = scratch.dir();
    load(&dir, &PROJECT, None);
    (scratch, dir)
}

fn mapper<'a>(agent: &'a (dyn Agent + Sync), dir: &GraphDir, ceiling_usd: f64) -> Mapper<'a> {
    Mapper {
        agent,
        dir: dir.clone(),
        owner: "test-run".to_string(),
        clock: now,
        heartbeat: Duration::from_millis(5),
        ceiling_usd,
    }
}

fn ran(outcome: RunOutcome) -> RunReport {
    match outcome {
        RunOutcome::Ran(report) => report,
        other => panic!("expected a run, got {other:?}"),
    }
}

fn system(name: &str, patterns: &[&str]) -> Value {
    json!({"name": name, "description": format!("{name} system."), "tags": ["t"], "patterns": patterns})
}

fn systems(list: &[Value]) -> String {
    json!({ "systems": list }).to_string()
}

fn leaf(name: &str, patterns: &[&str]) -> Value {
    json!({"name": name, "description": format!("{name} part."), "tags": ["t"], "patterns": patterns})
}

fn parts(list: &[Value]) -> String {
    json!({"description": "Mapped system.", "tags": ["core"], "parts": list}).to_string()
}

fn engine_and_store() -> String {
    systems(&[system("Engine", &["engine/"]), system("Store", &["store/"])])
}

fn engine_parts() -> String {
    parts(&[
        leaf("Parser", &["engine/parse.rs"]),
        leaf("Runner", &["engine/run.rs"]),
    ])
}

fn store_parts() -> String {
    parts(&[
        leaf("Cache", &["store/cache.rs"]),
        leaf("Db", &["store/db.rs"]),
    ])
}

fn first_map_agent() -> FakeBackend {
    let (one, engine, store) = (engine_and_store(), engine_parts(), store_parts());
    FakeBackend::answering(&[
        (PASS_ONE, one.as_str()),
        ("System: Engine\n", engine.as_str()),
        ("System: Store\n", store.as_str()),
    ])
}

fn map_once(dir: &GraphDir) {
    let agent = first_map_agent();
    let report = ran(mapper(&agent, dir, 20.0).run().unwrap());
    assert!(report.failures.is_empty(), "{:?}", report.failures);
}

fn by_name(reader: &Reader, name: &str) -> Component {
    let mut pending = reader.components(None).unwrap();
    while let Some(component) = pending.pop() {
        if component.name == name {
            return component;
        }
        pending.extend(reader.components(Some(component.id)).unwrap());
    }
    panic!("no component named {name}");
}

fn component_of(reader: &Reader, path: &str) -> Option<ComponentId> {
    reader
        .files()
        .unwrap()
        .into_iter()
        .find(|file| file.path == path)
        .unwrap()
        .component
}

fn job_state(reader: &Reader) -> (JobState, Option<String>) {
    let job = reader.latest_job(MAP_JOB_KIND).unwrap().unwrap();
    (job.state, job.detail)
}

#[test]
fn a_first_map_splits_the_project_and_maps_every_system() {
    let (_scratch, dir) = project("first");
    let agent = first_map_agent();

    let report = ran(mapper(&agent, &dir, 20.0).run().unwrap());

    assert_eq!((report.systems_mapped, report.failures.len()), (2, 0));
    let reader = Reader::open(&dir).unwrap();
    let names: Vec<String> = reader
        .components(None)
        .unwrap()
        .into_iter()
        .map(|c| c.name)
        .collect();
    assert_eq!(names, ["Engine", "Store"]);
    let runner = by_name(&reader, "Runner");
    assert_eq!(component_of(&reader, "engine/run.rs"), Some(runner.id));
    assert!(!runner.stale && !by_name(&reader, "Engine").stale);
    assert_eq!(
        reader.description(runner.id).unwrap().unwrap().summary,
        "Runner part."
    );
    assert_eq!(job_state(&reader).0, JobState::Done);

    let calls = agent.calls();
    assert_eq!(calls[0].model, "claude-opus-5-5");
    assert_eq!(calls[0].max_budget_usd, 5.0);
    assert!(
        calls[1..]
            .iter()
            .all(|call| call.model == "claude-sonnet-5-5" && call.max_budget_usd == 1.5)
    );

    let status = map_status(&reader, NOW).unwrap();
    assert_eq!(
        (
            status.mapped,
            status.systems,
            status.stale_systems,
            status.unplaced_files
        ),
        (true, 2, 0, 0)
    );
    assert!(!status.job.unwrap().running);
    assert_eq!(
        mapper(&agent, &dir, 20.0).run().unwrap(),
        RunOutcome::NothingToDo
    );
}

#[test]
fn a_first_map_replaces_the_tree_an_older_build_clustered() {
    let (_scratch, dir) = project("legacy");
    let folder_tree = |id, parent: Option<i64>, name: &str| Component {
        id: ComponentId(id),
        parent: parent.map(ComponentId),
        level: u32::from(parent.is_some()),
        name: name.to_string(),
        member_hash: ContentHash::of_bytes(name.as_bytes()),
        stale: false,
    };
    Writer::open(&dir)
        .unwrap()
        .replace_components(
            &[
                folder_tree(1, None, "crates"),
                folder_tree(2, Some(1), "crates #2"),
            ],
            &PROJECT.map(|path| (path.to_string(), ComponentId(2))),
        )
        .unwrap();

    ran(mapper(&first_map_agent(), &dir, 20.0).run().unwrap());

    let reader = Reader::open(&dir).unwrap();
    let names: Vec<String> = reader
        .components(None)
        .unwrap()
        .into_iter()
        .map(|c| c.name)
        .collect();
    assert_eq!(names, ["Engine", "Store"]);
    assert!(reader.component(ComponentId(2)).unwrap().is_none());
    assert_eq!(
        component_of(&reader, "store/db.rs"),
        Some(by_name(&reader, "Db").id)
    );
}

#[test]
fn a_remap_sends_only_stale_parts_and_unplaced_files_and_keeps_ids_and_texts() {
    let (_scratch, dir) = project("remap");
    map_once(&dir);
    let before = Reader::open(&dir).unwrap();
    let (parser, runner) = (by_name(&before, "Parser"), by_name(&before, "Runner"));
    let parser_text = before.description(parser.id).unwrap().unwrap();
    load(&dir, &["engine/run.rs"], Some("edited"));
    load(&dir, &["store/new.rs"], None);

    let engine = parts(&[leaf("Runner", &["engine/run.rs"])]);
    let store = parts(&[leaf("Fresh", &["store/new.rs"])]);
    let agent = FakeBackend::answering(&[
        ("System: Engine\n", engine.as_str()),
        ("System: Store\n", store.as_str()),
    ]);
    let report = ran(mapper(&agent, &dir, 20.0).run().unwrap());

    assert_eq!((report.systems_mapped, report.failures.len()), (2, 0));
    let prompts = agent.prompts();
    assert!(!prompts.iter().any(|prompt| prompt.contains(PASS_ONE)));
    let engine_prompt = prompts
        .iter()
        .find(|p| p.contains("System: Engine\n"))
        .unwrap();
    assert!(
        engine_prompt.contains("Files (1):\nengine/run.rs\n"),
        "{engine_prompt}"
    );
    assert!(engine_prompt.contains("reuse their names: Parser."));
    assert!(engine_prompt.contains("mapped again from the files below: Runner."));
    let store_prompt = prompts
        .iter()
        .find(|p| p.contains("System: Store\n"))
        .unwrap();
    assert!(
        store_prompt.contains("Files (1):\nstore/new.rs\n"),
        "{store_prompt}"
    );

    let after = Reader::open(&dir).unwrap();
    assert_eq!(
        by_name(&after, "Runner").id,
        runner.id,
        "ids carry over by file overlap"
    );
    assert_eq!(by_name(&after, "Parser").id, parser.id);
    assert_eq!(after.description(parser.id).unwrap().unwrap(), parser_text);
    assert_eq!(
        component_of(&after, "store/db.rs"),
        Some(by_name(&after, "Db").id)
    );
    assert_eq!(
        component_of(&after, "store/new.rs"),
        Some(by_name(&after, "Fresh").id)
    );
    assert!(!by_name(&after, "Engine").stale && !by_name(&after, "Runner").stale);

    let overrides =
        Overrides::parse(&format!("[\"#{}\"]\nname = \"Run loop\"\n", runner.id.0)).unwrap();
    let shown = overrides.apply("Runner", after.description(runner.id).unwrap().unwrap());
    assert_eq!(
        shown.name, "Run loop",
        "an override by id survives the remap"
    );
}

#[test]
fn files_no_system_covers_go_back_through_pass_one() {
    let (_scratch, dir) = project("uncovered");
    map_once(&dir);
    load(&dir, &["tools/gen.rs"], None);

    let one = systems(&[system("Tools", &["tools/"])]);
    let tools = parts(&[leaf("Generator", &["tools/gen.rs"])]);
    let agent = FakeBackend::answering(&[
        (PASS_ONE, one.as_str()),
        ("System: Tools\n", tools.as_str()),
    ]);
    let report = ran(mapper(&agent, &dir, 20.0).run().unwrap());

    assert_eq!((report.systems_mapped, report.failures.len()), (1, 0));
    let pass_one = &agent.prompts()[0];
    assert!(pass_one.contains("already mapped"));
    assert!(pass_one.contains("- Engine: engine/\n"));
    assert!(pass_one.contains("tools/ 1\n") && !pass_one.contains("store/ "));
    let reader = Reader::open(&dir).unwrap();
    assert_eq!(
        component_of(&reader, "tools/gen.rs"),
        Some(by_name(&reader, "Generator").id)
    );
    assert_eq!(reader.components(None).unwrap().len(), 3);
}

#[test]
fn a_failing_system_leaves_the_others_saved_and_the_run_failed() {
    let (_scratch, dir) = project("failing");
    let (one, engine) = (engine_and_store(), engine_parts());
    let agent = FakeBackend::answering(&[
        (PASS_ONE, one.as_str()),
        ("System: Engine\n", engine.as_str()),
        ("System: Store\n", "I could not finish."),
    ]);

    let report = ran(mapper(&agent, &dir, 20.0).run().unwrap());

    assert_eq!(report.systems_mapped, 1);
    assert!(
        report.failures[0].starts_with("system `Store`"),
        "{:?}",
        report.failures
    );
    let reader = Reader::open(&dir).unwrap();
    assert!(!by_name(&reader, "Engine").stale);
    let store = by_name(&reader, "Store");
    assert!(store.stale, "a failed first map stays one stale leaf");
    assert_eq!(component_of(&reader, "store/db.rs"), Some(store.id));
    let (state, detail) = job_state(&reader);
    assert_eq!(state, JobState::Failed);
    assert!(detail.unwrap().contains("system `Store`"));
    assert_eq!(map_status(&reader, NOW).unwrap().stale_systems, 1);
}

#[test]
fn a_run_while_another_holds_the_claim_does_nothing() {
    let (_scratch, dir) = project("held");
    let mut writer = Writer::open(&dir).unwrap();
    assert_eq!(
        writer
            .claim_job(MAP_JOB_KIND, "run-1", "other", 300, NOW)
            .unwrap(),
        Claim::Acquired
    );
    let agent = first_map_agent();

    assert_eq!(
        mapper(&agent, &dir, 20.0).run().unwrap(),
        RunOutcome::HeldBy {
            owner: "other".to_string()
        }
    );
    assert!(agent.calls().is_empty());
}

/// Edits `engine/run.rs` while the Engine system is being mapped.
struct EditingAgent {
    inner: FakeBackend,
    dir: GraphDir,
    edited: AtomicBool,
}

impl Agent for EditingAgent {
    fn run(&self, prompt: &str, call: &AgentCall) -> Result<AgentOutcome, BackendError> {
        if prompt.contains("System: Engine\n") && !self.edited.swap(true, Ordering::SeqCst) {
            load(&self.dir, &["engine/run.rs"], Some("edited during the run"));
        }
        self.inner.run(prompt, call)
    }
}

#[test]
fn a_file_edited_during_the_run_leaves_its_part_stale() {
    let (_scratch, dir) = project("edited");
    let agent = EditingAgent {
        inner: first_map_agent(),
        dir: dir.clone(),
        edited: AtomicBool::new(false),
    };

    ran(mapper(&agent, &dir, 20.0).run().unwrap());

    let reader = Reader::open(&dir).unwrap();
    assert!(by_name(&reader, "Runner").stale);
    assert!(by_name(&reader, "Engine").stale);
    assert!(!by_name(&reader, "Parser").stale);
    assert!(!by_name(&reader, "Store").stale);
}

#[test]
fn the_ceiling_stops_a_run_and_the_next_run_continues() {
    let (_scratch, dir) = project("ceiling");
    let costly = first_map_agent().costing(6.0);

    let report = ran(mapper(&costly, &dir, 5.0).run().unwrap());

    assert!(report.ceiling_reached);
    assert_eq!((report.systems_mapped, report.cost_usd), (0, 6.0));
    let reader = Reader::open(&dir).unwrap();
    assert_eq!(reader.components(None).unwrap().len(), 2, "pass 1 was kept");
    let (state, detail) = job_state(&reader);
    assert_eq!(state, JobState::Failed);
    assert!(detail.unwrap().contains("ceiling"));

    let agent = first_map_agent();
    let report = ran(mapper(&agent, &dir, 20.0).run().unwrap());
    assert_eq!((report.systems_mapped, report.failures.len()), (2, 0));
    assert!(
        !agent
            .prompts()
            .iter()
            .any(|prompt| prompt.contains(PASS_ONE))
    );
    assert_eq!(
        report.key, "run-1",
        "a failed run is retried under its own key"
    );
    let reader = Reader::open(&dir).unwrap();
    assert_eq!(map_status(&reader, NOW).unwrap().stale_systems, 0);
}

#[test]
fn a_part_holding_the_highest_id_keeps_it_on_a_remap() {
    let scratch = Scratch::new("highest-id");
    let dir = scratch.dir();
    load(&dir, &PROJECT[..2], None);
    let (one, engine) = (systems(&[system("Engine", &["engine/"])]), engine_parts());
    let agent = FakeBackend::answering(&[
        (PASS_ONE, one.as_str()),
        ("System: Engine\n", engine.as_str()),
    ]);
    ran(mapper(&agent, &dir, 20.0).run().unwrap());
    let runner = by_name(&Reader::open(&dir).unwrap(), "Runner");
    let parser = by_name(&Reader::open(&dir).unwrap(), "Parser");
    assert!(
        runner.id.0.max(parser.id.0) > 1,
        "the parts hold the highest ids"
    );

    load(&dir, &["engine/run.rs", "engine/parse.rs"], Some("edited"));
    let agent = FakeBackend::answering(&[("System: Engine\n", engine.as_str())]);
    ran(mapper(&agent, &dir, 20.0).run().unwrap());

    let reader = Reader::open(&dir).unwrap();
    assert_eq!(by_name(&reader, "Runner").id, runner.id);
    assert_eq!(by_name(&reader, "Parser").id, parser.id);
}
