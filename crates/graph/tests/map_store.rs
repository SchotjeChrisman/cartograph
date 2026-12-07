mod common;

use common::*;
use graph::{
    Component, ComponentId, ContentHash, Description, Error, FileStatus, FileTags, IndexerLock,
    JobRef, PlacedFile, Reader, SystemSubtree, Writer,
};

const NOW: i64 = 1_700_000_000;
const LEASE: i64 = 300;
const RUN: JobRef = JobRef {
    kind: "map",
    key: "run-1",
    owner: "mapper",
};

fn load(dir: &graph::GraphDir, files: Vec<graph::FileFacts>) {
    let lock = IndexerLock::acquire(dir).unwrap();
    let mut writer = Writer::open(dir).unwrap();
    writer.load(&lock, files, 2, NOW).unwrap();
}

fn hash(text: &str) -> ContentHash {
    ContentHash::of_bytes(text.as_bytes())
}

fn component(id: i64, parent: Option<i64>, name: &str) -> Component {
    Component {
        id: ComponentId(id),
        parent: parent.map(ComponentId),
        level: u32::from(parent.is_some()),
        name: name.to_string(),
        member_hash: hash(name),
        stale: false,
    }
}

/// `path` placed in `leaf`, mapped from the content the test helpers load for it.
fn placed(path: &str, leaf: i64) -> PlacedFile {
    PlacedFile {
        path: path.to_string(),
        component: ComponentId(leaf),
        content_hash: Some(hash(path)),
    }
}

fn description(id: i64, summary: &str) -> Description {
    Description {
        component: ComponentId(id),
        component_hash: hash("any"),
        name: format!("part {id}"),
        summary: summary.to_string(),
        tags: vec!["tag".to_string()],
        written_at: NOW,
    }
}

fn claimed_writer(dir: &graph::GraphDir) -> Writer {
    let mut writer = Writer::open(dir).unwrap();
    writer
        .claim_job(RUN.kind, RUN.key, RUN.owner, LEASE, NOW)
        .unwrap();
    writer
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

#[test]
fn meta_values_round_trip_and_are_replaced() {
    let scratch = TestDir::new("meta");
    let dir = scratch.graph_dir();
    let mut writer = Writer::open(&dir).unwrap();
    let reader = Reader::open(&dir).unwrap();
    assert_eq!(reader.meta("map.systems").unwrap(), None);
    writer.put_meta("map.systems", "[]").unwrap();
    writer.put_meta("map.systems", r#"[{"id":1}]"#).unwrap();
    assert_eq!(
        reader.meta("map.systems").unwrap().as_deref(),
        Some(r#"[{"id":1}]"#)
    );
}

#[test]
fn only_parsed_first_party_files_are_mapped() {
    let parsed = graph::FileRow {
        id: 1,
        path: "a.rs".to_string(),
        repo: String::new(),
        language: Some("rust".to_string()),
        content_hash: None,
        size_bytes: 0,
        mtime_ns: None,
        status: FileStatus::Parsed,
        tags: FileTags::default(),
        component: None,
    };
    let with = |status, vendored, generated| graph::FileRow {
        status,
        tags: FileTags {
            vendored,
            generated,
        },
        ..parsed.clone()
    };
    assert!(parsed.is_mapped());
    assert!(!with(FileStatus::Parsed, true, false).is_mapped());
    assert!(!with(FileStatus::Parsed, false, true).is_mapped());
    assert!(!with(FileStatus::Unparsed, false, false).is_mapped());
}

#[test]
fn replacing_a_system_leaves_the_other_systems_untouched() {
    let scratch = TestDir::new("subtree-replace");
    let dir = scratch.graph_dir();
    load(
        &dir,
        ["a.rs", "b.rs", "c.rs", "d.rs"]
            .map(|path| chain_file(path, "f", 1))
            .to_vec(),
    );
    let mut writer = claimed_writer(&dir);
    let first = [component(1, None, "engine"), component(2, Some(1), "core")];
    writer
        .save_system(
            RUN,
            &SystemSubtree {
                replaces: None,
                components: &first,
                files: &[placed("a.rs", 2), placed("b.rs", 2)],
                descriptions: &[description(1, "engine"), description(2, "core")],
            },
            &[],
        )
        .unwrap();
    let other = [
        component(10, None, "storage"),
        Component {
            stale: true,
            ..component(11, Some(10), "disk")
        },
    ];
    writer
        .save_system(
            RUN,
            &SystemSubtree {
                replaces: None,
                components: &other,
                files: &[placed("c.rs", 11), placed("d.rs", 11)],
                descriptions: &[description(11, "disk")],
            },
            &[],
        )
        .unwrap();

    let remapped = [
        component(1, None, "engine"),
        component(3, Some(1), "parser"),
    ];
    writer
        .save_system(
            RUN,
            &SystemSubtree {
                replaces: Some(ComponentId(1)),
                components: &remapped,
                files: &[placed("a.rs", 3)],
                descriptions: &[description(3, "parser")],
            },
            &[("map.systems", "[1,10]")],
        )
        .unwrap();

    let reader = Reader::open(&dir).unwrap();
    assert_eq!(
        reader.component(ComponentId(10)).unwrap(),
        Some(other[0].clone())
    );
    assert_eq!(
        reader.component(ComponentId(11)).unwrap(),
        Some(other[1].clone())
    );
    assert_eq!(component_of(&reader, "c.rs"), Some(ComponentId(11)));
    assert_eq!(component_of(&reader, "d.rs"), Some(ComponentId(11)));
    assert!(reader.description(ComponentId(11)).unwrap().is_some());

    assert_eq!(reader.component(ComponentId(2)).unwrap(), None);
    assert_eq!(
        reader.description(ComponentId(2)).unwrap(),
        None,
        "removed id loses its text"
    );
    assert_eq!(
        reader.description(ComponentId(1)).unwrap().unwrap().summary,
        "engine",
        "a returning id keeps its text"
    );
    assert_eq!(component_of(&reader, "a.rs"), Some(ComponentId(3)));
    assert_eq!(
        component_of(&reader, "b.rs"),
        None,
        "a file no part claims is unplaced"
    );
    assert_eq!(
        reader.meta("map.systems").unwrap().as_deref(),
        Some("[1,10]")
    );
    assert!(!reader.component(ComponentId(3)).unwrap().unwrap().stale);
}

#[test]
fn a_file_edited_during_the_run_leaves_its_part_stale() {
    let scratch = TestDir::new("subtree-edited");
    let dir = scratch.graph_dir();
    load(
        &dir,
        vec![chain_file("a.rs", "f", 1), chain_file("b.rs", "f", 1)],
    );
    let mut writer = claimed_writer(&dir);
    let components = [
        component(1, None, "engine"),
        component(2, Some(1), "core"),
        component(3, Some(1), "edges"),
    ];
    let edited = PlacedFile {
        content_hash: Some(hash("a.rs as the agent read it")),
        ..placed("a.rs", 2)
    };
    writer
        .save_system(
            RUN,
            &SystemSubtree {
                replaces: None,
                components: &components,
                files: &[edited, placed("b.rs", 3)],
                descriptions: &[],
            },
            &[],
        )
        .unwrap();

    let reader = Reader::open(&dir).unwrap();
    let stale = |id| reader.component(ComponentId(id)).unwrap().unwrap().stale;
    assert!(stale(2) && stale(1));
    assert!(!stale(3));
}

#[test]
fn a_save_without_the_claim_changes_nothing() {
    let scratch = TestDir::new("subtree-unclaimed");
    let dir = scratch.graph_dir();
    load(&dir, vec![chain_file("a.rs", "f", 1)]);
    let mut writer = claimed_writer(&dir);
    writer
        .claim_job(RUN.kind, RUN.key, "newer-run", LEASE, NOW + LEASE)
        .unwrap();

    let result = writer.save_system(
        RUN,
        &SystemSubtree {
            replaces: None,
            components: &[component(1, None, "engine")],
            files: &[placed("a.rs", 1)],
            descriptions: &[],
        },
        &[("map.systems", "[1]")],
    );

    assert!(matches!(result, Err(Error::JobNotOwned { .. })));
    let reader = Reader::open(&dir).unwrap();
    assert_eq!(reader.component(ComponentId(1)).unwrap(), None);
    assert_eq!(component_of(&reader, "a.rs"), None);
    assert_eq!(reader.meta("map.systems").unwrap(), None);
}
