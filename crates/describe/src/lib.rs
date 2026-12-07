//! The agent-written map: an agent CLI splits the project into systems and parts and describes
//! them; [`Mapper`] runs that and saves each system as it finishes. Index works without any of this.

mod agent;
mod backend;
mod error;
mod fake;
mod map;
mod output;
mod overrides;

pub use agent::{Agent, AgentCall, AgentCli, AgentOutcome};
pub use backend::BackendError;
pub use error::{Error, Result};
pub use fake::{FakeBackend, FakeCall};
pub use map::{
    ExistingSystem, HEARTBEAT, MAP_JOB_KIND, MAP_LEASE_SECONDS, MapStatus, Mapper, PartPlan,
    RUN_CEILING_USD, Remap, ReplyError, RunOutcome, RunReport, RunStatus, SystemMap, SystemPlan,
    map_status, pass_one_prompt, pass_two_prompt, validate_parts, validate_systems,
};
pub use output::{OutputError, parse_json};
pub use overrides::{Override, Overrides, OverridesError};
