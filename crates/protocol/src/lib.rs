use serde::{Deserialize, Serialize};

pub const PROTOCOL_VERSION: u32 = 1;
pub const MAXIMUM_AGENTS_PER_ROLE: usize = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentRole {
    Planner,
    Builder,
    Reviewer,
    Tester,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum SimulationEvent {
    TextDelta {
        agent_id: String,
        message_id: String,
        text: String,
    },
    ToolStarted {
        agent_id: String,
        call_id: String,
        operation: String,
    },
    ToolFinished {
        agent_id: String,
        call_id: String,
        exit_code: i32,
    },
    Completed {
        passed: bool,
    },
}

pub mod application;
