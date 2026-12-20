//! Persisted reference to a terminal, independent of its current liveness.
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Binding {
    pub core: String,
    pub address: String,
    pub created_ms: i64,
    pub host: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ticket: Option<String>,
}

impl Binding {
    pub fn identity(&self) -> (&str, &str, i64) {
        (&self.core, &self.address, self.created_ms)
    }
}
