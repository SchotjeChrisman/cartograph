//! A mapping run: pick the work, claim the run, pass 1 for uncovered files, pass 2 for each
//! system in parallel, each system saved on its own as soon as it is done.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::Duration;

use graph::{
    Claim, Component, ComponentId, Description, FileRow, GraphDir, JobOutcome, JobRef, JobState,
    Previous, Reader, SystemSubtree, UnixSeconds, Writer,
};

use super::ReplyError;
use super::parts::validate_parts;
use super::prompts::{Remap, pass_one_prompt, pass_two_prompt};
use super::systems::{ExistingSystem, SystemPlan, validate_systems};
use super::tree::{Subtree, SystemBefore, build_subtree, placeholder};
use super::work::{MapState, SYSTEMS_KEY, SystemEntry, Work, owner_index, select_work};
use crate::agent::{Agent, AgentCall};
use crate::error::Result;

/// Jobs of this kind are mapping runs, keyed `run-1`, `run-2`, …
pub const MAP_JOB_KIND: &str = "map";
/// A run that has not reported for this long is dead and may be taken over.
pub const MAP_LEASE_SECONDS: i64 = 300;
pub const HEARTBEAT: Duration = Duration::from_secs(60);
pub const RUN_CEILING_USD: f64 = 20.0;

const PASS_ONE_MODEL: &str = "claude-opus-5-5";
const PASS_TWO_MODEL: &str = "claude-sonnet-5-5";
const PASS_ONE_CAP_USD: f64 = 5.0;
const PASS_TWO_CAP_USD: f64 = 1.5;
const PARALLEL_SYSTEMS: usize = 4;
/// Below this a session cannot do useful work, so the run counts as out of budget.
const SMALLEST_SESSION_USD: f64 = 0.01;

/// Everything a run needs from outside: the agent, the graph and the clock.
pub struct Mapper<'a> {
    pub agent: &'a (dyn Agent + Sync),
    pub dir: GraphDir,
    /// Names this process in the run's claim.
    pub owner: String,
    pub clock: fn() -> UnixSeconds,
    pub heartbeat: Duration,
    pub ceiling_usd: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub enum RunOutcome {
    /// The map is current.
    NothingToDo,
    /// Another process is mapping right now.
    HeldBy {
        owner: String,
    },
    Ran(RunReport),
}

#[derive(Debug, Clone, PartialEq)]
pub struct RunReport {
    pub key: String,
    pub systems_mapped: usize,
    /// Why parts of the run failed; empty when it finished cleanly.
    pub failures: Vec<String>,
    pub cost_usd: f64,
    pub ceiling_reached: bool,
}

impl Mapper<'_> {
    pub fn run(&self) -> Result<RunOutcome> {
        let reader = Reader::open(&self.dir)?;
        let state = load_state(&reader)?;
        let work = select_work(&state);
        if work.is_empty() {
            return Ok(RunOutcome::NothingToDo);
        }
        let key = next_run_key(&reader)?;
        let mut writer = Writer::open(&self.dir)?;
        let now = (self.clock)();
        match writer.claim_job(MAP_JOB_KIND, &key, &self.owner, MAP_LEASE_SECONDS, now)? {
            Claim::HeldBy { owner } => return Ok(RunOutcome::HeldBy { owner }),
            Claim::AlreadyDone => return Ok(RunOutcome::NothingToDo),
            Claim::Acquired => {}
        }
        let run = Run {
            mapper: self,
            job: JobRef {
                kind: MAP_JOB_KIND,
                key: &key,
                owner: &self.owner,
            },
            writer: Mutex::new(writer),
            spent: Mutex::new(0.0),
            detail: Mutex::new(String::new()),
            stopped: AtomicBool::new(false),
            ceiling_reached: AtomicBool::new(false),
            failures: Mutex::default(),
            highest_id: Mutex::new(0),
        };
        let systems_mapped = run.with_heartbeat(|| run.map(state, work))?;
        run.finish(systems_mapped)
    }
}

/// The key of the next run: a new one after a finished run, else the same one, so a failed or
/// abandoned run is retried under its own key.
fn next_run_key(reader: &Reader) -> Result<String> {
    let Some(latest) = reader.latest_job(MAP_JOB_KIND)? else {
        return Ok("run-1".to_string());
    };
    if latest.state != JobState::Done {
        return Ok(latest.key);
    }
    let number: u64 = latest
        .key
        .strip_prefix("run-")
        .and_then(|number| number.parse().ok())
        .ok_or_else(|| graph::Error::CorruptValue(format!("map run key {}", latest.key)))?;
    Ok(format!("run-{}", number + 1))
}

/// Reads what a run starts from.
pub fn load_state(reader: &Reader) -> Result<MapState> {
    let entries = match reader.meta(SYSTEMS_KEY)? {
        Some(json) => serde_json::from_str(&json)
            .map_err(|error| graph::Error::CorruptValue(format!("{SYSTEMS_KEY}: {error}")))?,
        None => Vec::new(),
    };
    let components = Previous::load(reader)?.components;
    let mut system_descriptions = HashMap::new();
    for system in components
        .iter()
        .filter(|component| component.parent.is_none())
    {
        if let Some(description) = reader.description(system.id)? {
            system_descriptions.insert(system.id, description);
        }
    }
    let files = reader
        .files()?
        .into_iter()
        .filter(FileRow::is_mapped)
        .collect();
    Ok(MapState {
        entries,
        components,
        system_descriptions,
        files,
    })
}

/// Why asking the agent gave nothing usable.
enum AskError {
    /// The run's money is spent.
    Ceiling,
    Failed(String),
}

/// One claimed run in progress, shared by the pass-2 workers.
struct Run<'a> {
    mapper: &'a Mapper<'a>,
    job: JobRef<'a>,
    /// Every write goes through this one connection, saves and heartbeats alike.
    writer: Mutex<Writer>,
    spent: Mutex<f64>,
    detail: Mutex<String>,
    /// Set when the run must stop: its claim is gone or a write failed.
    stopped: AtomicBool,
    ceiling_reached: AtomicBool,
    failures: Mutex<Vec<String>>,
    /// The highest component id given out so far, by this run or before it.
    highest_id: Mutex<i64>,
}

impl Run<'_> {
    /// Runs `work` while a second thread renews the claim; stops early once the claim is lost.
    fn with_heartbeat<T>(&self, work: impl FnOnce() -> T) -> T {
        let (stop, stopped) = mpsc::channel::<()>();
        std::thread::scope(|scope| {
            scope.spawn(move || {
                while let Err(mpsc::RecvTimeoutError::Timeout) =
                    stopped.recv_timeout(self.mapper.heartbeat)
                {
                    let detail = self.detail.lock().expect("detail lock").clone();
                    if let Err(error) = self.report(&detail) {
                        // The workers stop on `stopped`; this keeps the run from ending as done.
                        let failure = format!("the heartbeat failed: {error}");
                        self.failures.lock().expect("failures lock").push(failure);
                        return;
                    }
                }
            });
            let result = work();
            drop(stop);
            result
        })
    }

    fn map(&self, state: MapState, work: Work) -> Result<usize> {
        let mut entries = work.entries.clone();
        if !work.uncovered.is_empty() {
            self.split_into_systems(&state, &mut entries, &work.uncovered)?;
        }
        if self.stopped.load(Ordering::SeqCst) {
            return Ok(0);
        }
        let reader = Reader::open(&self.mapper.dir)?;
        let mut state = load_state(&reader)?;
        state.entries = entries;
        let systems = select_work(&state).systems;
        self.map_systems(&state, &systems)
    }

    /// Pass 1: asks for systems for `uncovered`, stores the grown split and a placeholder leaf
    /// for each new system. A failure is recorded and the run goes on with the known systems.
    fn split_into_systems(
        &self,
        state: &MapState,
        entries: &mut Vec<SystemEntry>,
        uncovered: &[String],
    ) -> Result<()> {
        self.set_detail(&format!(
            "pass 1: splitting {} files into systems",
            uncovered.len()
        ))?;
        let names: HashMap<ComponentId, &str> = state
            .components
            .iter()
            .map(|component| (component.id, component.name.as_str()))
            .collect();
        let existing: Vec<ExistingSystem> = entries
            .iter()
            .map(|entry| ExistingSystem {
                name: names[&entry.component()].to_string(),
                patterns: entry.patterns.clone(),
            })
            .collect();
        let uncovered_set: HashSet<&str> = uncovered.iter().map(String::as_str).collect();
        let uncovered_rows: Vec<&FileRow> = state
            .files
            .iter()
            .filter(|file| uncovered_set.contains(file.path.as_str()))
            .collect();
        let all_paths: Vec<&str> = state.files.iter().map(|file| file.path.as_str()).collect();
        let prompt = pass_one_prompt(&uncovered_rows, &existing);
        let plans = match self.ask(&prompt, PASS_ONE_MODEL, PASS_ONE_CAP_USD, |reply| {
            validate_systems(reply, &all_paths, &existing)
        }) {
            Ok(plans) => plans,
            Err(error) => {
                self.record_failure("pass 1", error);
                return Ok(());
            }
        };
        let mut next_id = state
            .components
            .iter()
            .map(|component| component.id.0)
            .chain(entries.iter().map(|entry| entry.id))
            .max()
            .unwrap_or(0);
        let mut placeholders = Vec::new();
        for plan in plans {
            match plan.extends {
                Some(index) => entries[index].patterns.extend(plan.patterns),
                None => {
                    next_id += 1;
                    entries.push(SystemEntry {
                        id: next_id,
                        patterns: plan.patterns.clone(),
                    });
                    placeholders.push((ComponentId(next_id), plan));
                }
            }
        }
        if state.entries.is_empty() {
            self.remove_unmapped_tree(state)?;
        }
        self.save(None, &Subtree::default(), Some(entries))?;
        let owners = owner_index(entries);
        let owner_of = |id: ComponentId| entries.iter().position(|entry| entry.component() == id);
        for (id, plan) in placeholders {
            let owner = owner_of(id);
            let files: Vec<&FileRow> = state
                .files
                .iter()
                .filter(|file| owners.matching(&file.path).map(|found| found.owner) == owner)
                .collect();
            let now = (self.mapper.clock)();
            let subtree = placeholder(
                new_system(id, &plan),
                &files,
                Some(plan_description(id, &plan, now)),
            );
            self.save(None, &subtree, None)?;
        }
        Ok(())
    }

    /// Before the first split is stored, every component comes from an older build's folder
    /// clustering; the agent's systems replace that tree rather than sit beside it.
    fn remove_unmapped_tree(&self, state: &MapState) -> Result<()> {
        let roots = state
            .components
            .iter()
            .filter(|component| component.parent.is_none());
        for root in roots {
            self.save(Some(root.id), &Subtree::default(), None)?;
        }
        Ok(())
    }

    /// Pass 2 for each system, at most [`PARALLEL_SYSTEMS`] at once.
    fn map_systems(&self, state: &MapState, systems: &[ComponentId]) -> Result<usize> {
        let highest_stored = state
            .components
            .iter()
            .map(|component| component.id.0)
            .chain(state.entries.iter().map(|entry| entry.id))
            .max()
            .unwrap_or(0);
        *self.highest_id.lock().expect("id lock") = highest_stored;
        let total = systems.len();
        let queue = Mutex::new(systems.iter().copied().collect::<VecDeque<_>>());
        let mapped = Mutex::new(0usize);
        let first_error = Mutex::new(None);
        self.set_detail(&format!("pass 2: 0 of {total} systems mapped"))?;
        std::thread::scope(|scope| {
            for _ in 0..PARALLEL_SYSTEMS.min(total) {
                scope.spawn(|| {
                    while let Some(system) = self.next_system(&queue) {
                        match self.map_system(state, system) {
                            Ok(true) => {
                                let mut mapped = mapped.lock().expect("count lock");
                                *mapped += 1;
                                let detail = format!("pass 2: {mapped} of {total} systems mapped");
                                drop(mapped);
                                if let Err(error) = self.set_detail(&detail) {
                                    first_error.lock().expect("error lock").get_or_insert(error);
                                }
                            }
                            Ok(false) => {}
                            Err(error) => {
                                self.stopped.store(true, Ordering::SeqCst);
                                first_error.lock().expect("error lock").get_or_insert(error);
                            }
                        }
                    }
                });
            }
        });
        match first_error.into_inner().expect("error lock") {
            Some(error) => Err(error),
            None => Ok(mapped.into_inner().expect("count lock")),
        }
    }

    fn next_system(&self, queue: &Mutex<VecDeque<ComponentId>>) -> Option<ComponentId> {
        if self.stopped.load(Ordering::SeqCst) || self.ceiling_reached.load(Ordering::SeqCst) {
            return None;
        }
        queue.lock().expect("queue lock").pop_front()
    }

    /// Maps one system; `Ok(false)` when it failed and its old subtree stays.
    fn map_system(&self, state: &MapState, system_id: ComponentId) -> Result<bool> {
        let entries = &state.entries;
        let owners = owner_index(entries);
        let Some(owner) = entries
            .iter()
            .position(|entry| entry.component() == system_id)
        else {
            return Ok(false);
        };
        let Some(system) = state.components.iter().find(|c| c.id == system_id) else {
            return Ok(false);
        };
        let before = SystemBefore {
            system,
            subtree: subtree_of(&state.components, system_id),
            files: state
                .files
                .iter()
                .filter(|file| owners.matching(&file.path).map(|found| found.owner) == Some(owner))
                .collect(),
        };
        // A remap keeps the parts that did not change; with none kept, or nothing outside them
        // to map (only the description is out of date), the whole system is mapped again.
        let mut kept = before.kept_ids();
        let mut to_map = before.files_to_map(&kept);
        if kept.is_empty() || to_map.is_empty() {
            kept.clear();
            to_map = before.files.clone();
        }
        let part_names = |stale: bool| -> Vec<String> {
            before
                .subtree
                .iter()
                .filter(|part| part.parent == Some(system_id) && part.stale == stale)
                .map(|part| part.name.clone())
                .collect()
        };
        let remap = (!kept.is_empty()).then(|| Remap {
            kept_parts: part_names(false),
            stale_parts: part_names(true),
        });
        let kept_names = remap
            .as_ref()
            .map(|remap| remap.kept_parts.clone())
            .unwrap_or_default();
        let paths: Vec<&str> = to_map.iter().map(|file| file.path.as_str()).collect();
        let description = state
            .system_descriptions
            .get(&system_id)
            .map(|description| description.summary.as_str());
        let prompt = pass_two_prompt(
            &ExistingSystem {
                name: system.name.clone(),
                patterns: entries[owner].patterns.clone(),
            },
            description,
            &paths,
            remap.as_ref(),
        );
        let map = match self.ask(&prompt, PASS_TWO_MODEL, PASS_TWO_CAP_USD, |reply| {
            validate_parts(reply, &paths, &kept_names)
        }) {
            Ok(map) => map,
            Err(error) => {
                self.record_failure(&format!("system `{}`", system.name), error);
                return Ok(false);
            }
        };
        let mut reserved: HashSet<ComponentId> = state
            .components
            .iter()
            .map(|component| component.id)
            .chain(entries.iter().map(SystemEntry::component))
            .filter(|id| !before.subtree.iter().any(|part| part.id == *id))
            .collect();
        // Systems map in parallel from the same snapshot, so new ids come from one shared floor.
        let subtree = {
            let mut highest_used = self.highest_id.lock().expect("id lock");
            let floor = ComponentId(*highest_used);
            // The system's own old ids stay free to carry over; above them, ids come from
            // `previous` already.
            if !before.subtree.iter().any(|part| part.id == floor) {
                reserved.insert(floor);
            }
            let subtree = build_subtree(&before, &map, &kept, &reserved, (self.mapper.clock)());
            let highest_here = subtree.components.iter().map(|c| c.id.0).max().unwrap_or(0);
            *highest_used = (*highest_used).max(highest_here);
            subtree
        };
        self.save(Some(system_id), &subtree, None)?;
        Ok(true)
    }

    /// Sends `prompt`, retrying once with the problems and the reply when `validate` rejects it.
    fn ask<T>(
        &self,
        prompt: &str,
        model: &str,
        cap_usd: f64,
        validate: impl Fn(&str) -> std::result::Result<T, ReplyError>,
    ) -> std::result::Result<T, AskError> {
        let reply = self.session(prompt, model, cap_usd)?;
        let error = match validate(&reply) {
            Ok(value) => return Ok(value),
            Err(error) => error,
        };
        let retry = format!(
            "{prompt}\nYour previous reply:\n{reply}\n\n{error}\nReply again with the corrected JSON object.\n"
        );
        let reply = self.session(&retry, model, cap_usd)?;
        validate(&reply).map_err(|error| AskError::Failed(error.to_string()))
    }

    fn session(
        &self,
        prompt: &str,
        model: &str,
        cap_usd: f64,
    ) -> std::result::Result<String, AskError> {
        let remaining = self.mapper.ceiling_usd - *self.spent.lock().expect("spent lock");
        if remaining < SMALLEST_SESSION_USD {
            self.ceiling_reached.store(true, Ordering::SeqCst);
            return Err(AskError::Ceiling);
        }
        let call = AgentCall {
            model,
            max_budget_usd: remaining.min(cap_usd),
        };
        let outcome = self
            .mapper
            .agent
            .run(prompt, &call)
            .map_err(|error| AskError::Failed(error.to_string()))?;
        *self.spent.lock().expect("spent lock") += outcome.cost_usd;
        outcome.reply.map_err(AskError::Failed)
    }

    fn record_failure(&self, what: &str, error: AskError) {
        let message = match error {
            AskError::Ceiling => format!(
                "{what}: the run's ${:.2} ceiling was reached",
                self.mapper.ceiling_usd
            ),
            AskError::Failed(reason) => format!("{what}: {reason}"),
        };
        self.failures.lock().expect("failures lock").push(message);
    }

    /// Saves one system's subtree, and the split when given, while the run holds its claim.
    fn save(
        &self,
        replaces: Option<ComponentId>,
        subtree: &Subtree,
        entries: Option<&[SystemEntry]>,
    ) -> Result<()> {
        let json =
            entries.map(|entries| serde_json::to_string(entries).expect("entries serialize"));
        let meta: Vec<(&str, &str)> = json
            .iter()
            .map(|json| (SYSTEMS_KEY, json.as_str()))
            .collect();
        let result = self.writer.lock().expect("writer lock").save_system(
            self.job,
            &SystemSubtree {
                replaces,
                components: &subtree.components,
                files: &subtree.files,
                descriptions: &subtree.descriptions,
            },
            &meta,
        );
        self.stop_on_error(result.map_err(Into::into))
    }

    fn set_detail(&self, detail: &str) -> Result<()> {
        *self.detail.lock().expect("detail lock") = detail.to_string();
        self.report(detail)
    }

    fn report(&self, detail: &str) -> Result<()> {
        let now = (self.mapper.clock)();
        let result = self.writer.lock().expect("writer lock").report_job(
            self.job.kind,
            self.job.key,
            self.job.owner,
            detail,
            now,
        );
        self.stop_on_error(result.map_err(Into::into))
    }

    fn stop_on_error(&self, result: Result<()>) -> Result<()> {
        if result.is_err() {
            self.stopped.store(true, Ordering::SeqCst);
        }
        result
    }

    /// Ends the job: done when everything was mapped, failed with the reasons otherwise.
    fn finish(self, systems_mapped: usize) -> Result<RunOutcome> {
        let failures = self.failures.into_inner().expect("failures lock");
        let ceiling_reached = self.ceiling_reached.load(Ordering::SeqCst);
        let cost_usd = self.spent.into_inner().expect("spent lock");
        let outcome = if failures.is_empty() && !ceiling_reached {
            JobOutcome::Done
        } else {
            let mut reasons = failures.clone();
            if ceiling_reached {
                reasons.push(format!(
                    "the ${:.2} ceiling was reached; the next run continues",
                    self.mapper.ceiling_usd
                ));
            }
            JobOutcome::Failed(reasons.join("; "))
        };
        let now = (self.mapper.clock)();
        self.writer.into_inner().expect("writer lock").finish_job(
            self.job.kind,
            self.job.key,
            self.job.owner,
            &outcome,
            now,
        )?;
        Ok(RunOutcome::Ran(RunReport {
            key: self.job.key.to_string(),
            systems_mapped,
            failures,
            cost_usd,
            ceiling_reached,
        }))
    }
}

/// Every component below `system`, at any depth.
fn subtree_of(components: &[Component], system: ComponentId) -> Vec<&Component> {
    let mut inside = HashSet::from([system]);
    let mut found = Vec::new();
    let mut grew = true;
    while grew {
        grew = false;
        for component in components {
            if !inside.contains(&component.id)
                && component
                    .parent
                    .is_some_and(|parent| inside.contains(&parent))
            {
                inside.insert(component.id);
                found.push(component);
                grew = true;
            }
        }
    }
    found
}

fn new_system(id: ComponentId, plan: &SystemPlan) -> Component {
    Component {
        id,
        parent: None,
        level: 0,
        name: plan.name.clone(),
        member_hash: graph::member_hash(std::iter::empty()),
        stale: true,
    }
}

fn plan_description(id: ComponentId, plan: &SystemPlan, now: UnixSeconds) -> Description {
    Description {
        component: id,
        component_hash: graph::member_hash(std::iter::empty()),
        name: plan.name.clone(),
        summary: plan.description.clone(),
        tags: plan.tags.clone(),
        written_at: now,
    }
}
