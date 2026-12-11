use serde::{Deserialize, Serialize};

pub const PROTOCOL_VERSION: u32 = 1;
pub const DATABASE_SCHEMA_VERSION: u32 = 6;
pub const MAXIMUM_AGENTS_PER_ROLE: usize = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentRole {
    Chief,
    Gatekeeper,
    Scout,
    Spec,
    Planner,
    Builder,
    Breaker,
    Operator,
    Reviewer,
    Tester,
}

impl AgentRole {
    pub fn capacity_role(self) -> Self {
        match self {
            Self::Planner => Self::Spec,
            Self::Reviewer | Self::Tester => Self::Breaker,
            role => role,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Chief => "Chief of Staff",
            Self::Gatekeeper => "Gatekeeper",
            Self::Scout => "Scout",
            Self::Spec => "Spec",
            Self::Planner => "Planner",
            Self::Builder => "Builder",
            Self::Breaker => "Breaker",
            Self::Operator => "Operator",
            Self::Reviewer => "Reviewer",
            Self::Tester => "Tester",
        }
    }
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
pub mod settings;
pub mod workflow;

const QA_GATE_DEMO:bool=true;
