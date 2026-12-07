//! `cartograph describe`: an agent maps the project into systems and parts. `--background`
//! starts that detached for hooks and Map buttons; `--status` reports on it.

use std::fs::OpenOptions;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Child, Command, Stdio};

use describe::{
    AgentCli, HEARTBEAT, MapStatus, Mapper, RUN_CEILING_USD, RunOutcome, RunReport, map_status,
};
use graph::{GraphDir, Reader, UnixSeconds};
use index::{IndexOptions, index_directory};

use crate::Result;
use crate::args::{AgentChoice, DescribeArgs};

/// Where a background run writes what it would have printed.
const LOG_FILE: &str = "describe.log";
/// How long a hook-started run waits after the last finished run, failed ones included.
const COOLDOWN_SECONDS: UnixSeconds = 6 * 60 * 60;

pub fn run(root: &Path, args: &DescribeArgs, as_json: bool) -> Result<String> {
    let dir = GraphDir::of_root(root);
    if args.status {
        return status(&dir, as_json);
    }
    if args.background {
        // This process exits at once, so the child is left to init to reap.
        start_in_background(root, &dir, args.backend, args.cooldown)?;
        return Ok(String::new());
    }
    map(root, &dir, args.backend)
}

fn map(root: &Path, dir: &GraphDir, backend: AgentChoice) -> Result<String> {
    index_directory(root, &IndexOptions::default())?;
    let cartograph = std::env::current_exe()?;
    let agent = match backend {
        AgentChoice::Claude => AgentCli::claude(root, &cartograph),
        AgentChoice::Codex => AgentCli::codex(root, &cartograph),
    };
    let mapper = Mapper {
        agent: &agent,
        dir: dir.clone(),
        owner: format!("cli-{}", std::process::id()),
        clock: graph::now,
        heartbeat: HEARTBEAT,
        ceiling_usd: RUN_CEILING_USD,
    };
    match mapper.run()? {
        RunOutcome::NothingToDo => Ok("the map is current".to_string()),
        RunOutcome::HeldBy { owner } => Ok(format!("another run is mapping ({owner})")),
        RunOutcome::Ran(report) if report.failures.is_empty() && !report.ceiling_reached => {
            Ok(report_line(&report))
        }
        RunOutcome::Ran(report) => {
            let mut lines = vec![report_line(&report)];
            lines.extend(
                report
                    .failures
                    .iter()
                    .map(|failure| format!("failed: {failure}")),
            );
            if report.ceiling_reached {
                lines.push(format!(
                    "stopped at the ${RUN_CEILING_USD:.2} ceiling; run `cartograph describe` again to continue"
                ));
            }
            Err(lines.join("\n").into())
        }
    }
}

fn report_line(report: &RunReport) -> String {
    format!(
        "{}: mapped {} systems for ${:.2}",
        report.key, report.systems_mapped, report.cost_usd
    )
}

/// Starts `describe` as its own detached process and returns at once, with the child when one
/// was started. Prints nothing, since a SessionStart hook's output becomes the session's context.
/// With `cooldown`, a run that finished within the last 6 hours holds the start off.
pub fn start_in_background(
    root: &Path,
    dir: &GraphDir,
    backend: AgentChoice,
    cooldown: bool,
) -> Result<Option<Child>> {
    // A hook runs in every session, indexed project or not; without a graph there is nothing to
    // map, which is worth a note but not a failed hook.
    let reader = match Reader::open(dir) {
        Ok(reader) => reader,
        Err(graph::Error::NotIndexed(_)) => {
            eprintln!("cartograph: no graph here; run `cartograph index` to map this project");
            return Ok(None);
        }
        Err(error) => return Err(error.into()),
    };
    let status = map_status(&reader, graph::now())?;
    if status.job.as_ref().is_some_and(|job| job.running) {
        return Ok(None);
    }
    if cooldown && in_cooldown(&status, graph::now()) {
        return Ok(None);
    }
    let log = OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.path().join(LOG_FILE))?;
    let child = Command::new(std::env::current_exe()?)
        .arg("--root")
        .arg(root)
        .args(["describe", "--backend", backend.name()])
        .stdin(Stdio::null())
        .stdout(log.try_clone()?)
        .stderr(log)
        .process_group(0)
        .spawn()?;
    Ok(Some(child))
}

fn in_cooldown(status: &MapStatus, now: UnixSeconds) -> bool {
    status
        .job
        .as_ref()
        .and_then(|job| job.finished_at)
        .is_some_and(|finished_at| finished_at + COOLDOWN_SECONDS > now)
}

fn status(dir: &GraphDir, as_json: bool) -> Result<String> {
    let status = map_status(&Reader::open(dir)?, graph::now())?;
    if as_json {
        return Ok(serde_json::to_string(&status)?);
    }
    let mut line = if status.mapped {
        format!(
            "mapped: {} systems, {} to map again, {} unplaced files",
            status.systems, status.stale_systems, status.unplaced_files
        )
    } else {
        "not mapped yet; run `cartograph describe`".to_string()
    };
    if let Some(job) = &status.job {
        let state = if job.running {
            "running"
        } else {
            job.state.as_str()
        };
        line.push_str(&format!("\nlatest run: {state}"));
        if let Some(detail) = &job.detail {
            line.push_str(&format!(": {detail}"));
        }
    }
    Ok(line)
}
