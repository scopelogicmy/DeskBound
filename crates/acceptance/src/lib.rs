mod scenario;
mod scripted_agent;
mod tool_runner;

pub use scenario::{ScenarioReport, run_scenario};

type Failure = Box<dyn std::error::Error + Send + Sync>;
type ScenarioResult<T> = Result<T, Failure>;

pub mod connected;
