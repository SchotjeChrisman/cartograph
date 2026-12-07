//! What `describe --status` and the Map buttons show: how much of the project is mapped and how
//! the latest run is doing.

use graph::{Reader, UnixSeconds};
use serde::Serialize;

use super::run::{MAP_JOB_KIND, MAP_LEASE_SECONDS, load_state};
use super::work::select_work;
use crate::error::Result;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct MapStatus {
    /// Whether any system is on the map.
    pub mapped: bool,
    pub systems: usize,
    /// Systems the next run maps again.
    pub stale_systems: usize,
    /// Mapped files that sit in no component.
    pub unplaced_files: usize,
    pub job: Option<RunStatus>,
}

/// The latest mapping run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RunStatus {
    /// `claimed`, `done` or `failed`.
    pub state: String,
    /// Claimed and still reporting; a claimed run that stopped reporting is dead.
    pub running: bool,
    /// Progress while running, the reasons after a failure.
    pub detail: Option<String>,
    pub owner: String,
    pub claimed_at: UnixSeconds,
    pub finished_at: Option<UnixSeconds>,
}

pub fn map_status(reader: &Reader, now: UnixSeconds) -> Result<MapStatus> {
    let state = load_state(reader)?;
    let work = select_work(&state);
    let job = reader.latest_job(MAP_JOB_KIND)?.map(|job| RunStatus {
        running: job.state == graph::JobState::Claimed && job.claimed_at + MAP_LEASE_SECONDS > now,
        state: job.state.as_str().to_string(),
        detail: job.detail,
        owner: job.owner,
        claimed_at: job.claimed_at,
        finished_at: job.finished_at,
    });
    Ok(MapStatus {
        mapped: !work.entries.is_empty(),
        systems: work.entries.len(),
        stale_systems: work.systems.len(),
        unplaced_files: state
            .files
            .iter()
            .filter(|file| file.component.is_none())
            .count(),
        job,
    })
}
