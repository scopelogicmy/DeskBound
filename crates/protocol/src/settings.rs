use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "scope", rename_all = "snake_case")]
pub enum SettingsScope {
    Global,
    Project { project_path: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UpdateChannel {
    Stable,
    Nightly,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SettingsValues {
    pub role_concurrency: u8,
    pub budget_units: u64,
    pub correction_limit: u8,
    pub evidence_page_bytes: usize,
    pub update_channel: UpdateChannel,
    pub automatic_downloads: bool,
    pub automatic_safe_restart: bool,
    pub release_feed: Option<String>,
}

impl Default for SettingsValues {
    fn default() -> Self {
        Self {
            role_concurrency: 3,
            budget_units: 100,
            correction_limit: 2,
            evidence_page_bytes: 8192,
            update_channel: UpdateChannel::Stable,
            automatic_downloads: true,
            automatic_safe_restart: true,
            release_feed: None,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SettingsOverrides {
    pub role_concurrency: Option<u8>,
    pub budget_units: Option<u64>,
    pub correction_limit: Option<u8>,
    pub evidence_page_bytes: Option<usize>,
    pub update_channel: Option<UpdateChannel>,
    pub automatic_downloads: Option<bool>,
    pub automatic_safe_restart: Option<bool>,
    pub release_feed: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SettingsDocument {
    pub scope: SettingsScope,
    pub revision: String,
    pub overrides: SettingsOverrides,
    pub effective: SettingsValues,
    pub inherited_from: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum SettingsCommand {
    Read {
        scope: SettingsScope,
    },
    Save {
        scope: SettingsScope,
        expected_revision: String,
        overrides: SettingsOverrides,
    },
    Reset {
        scope: SettingsScope,
        expected_revision: String,
    },
}

impl SettingsCommand {
    pub fn is_read(&self) -> bool {
        matches!(self, Self::Read { .. })
    }
}
