//! Whitelist root terminal telemetry. Never expose argv, screen, labels or child records.
use anyhow::Result;
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Copy, Clone, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum State {
    Live,
    Finished,
    Removed,
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Copy, Clone, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum AgentState {
    Idle,
    Working,
    Done,
    Blocked,
    Error,
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Serialize)]
pub struct Observation {
    pub state: State,
    pub parent: Option<String>,
    pub reported: bool,
    pub turn: Option<u64>,
    pub status_ms: Option<u64>,
    pub exit_code: Option<i32>,
    pub reason: Option<String>,
    pub signal: Option<i32>,
    pub finished_ms: Option<u64>,
    pub status: Option<AgentState>,
    pub kind: Option<String>,
    pub progress: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub msg: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub foreground: Option<String>,
}

impl Observation {
    pub fn parse(info: &Value) -> Result<Self> {
        let state = if info.is_null() {
            State::Removed
        } else {
            serde_json::from_value(info["state"].clone())?
        };
        let live = state == State::Live;
        let report = &info["status"];
        let status = if live {
            super::status(info)
                .map(|word| serde_json::from_value(Value::String(word.to_owned())))
                .transpose()?
        } else {
            None
        };
        let text = |v: &Value| v.as_str().filter(|s| !s.is_empty()).map(str::to_owned);
        let kind = if status == Some(AgentState::Blocked) {
            text(&report["kind"])
                .filter(|k| matches!(k.as_str(), "permission" | "auth" | "question"))
        } else {
            None
        };
        Ok(Self {
            state,
            parent: text(&info["parent"]),
            reported: info["reported"].as_bool().unwrap_or(status.is_some()),
            turn: info["turn"].as_u64(),
            status_ms: info["status_ms"].as_u64(),
            exit_code: serde_json::from_value(info["exit_code"].clone())?,
            reason: text(&info["reason"]),
            signal: serde_json::from_value(info["signal"].clone())?,
            finished_ms: info["finished_ms"].as_u64(),
            kind,
            status,
            progress: report["progress"]
                .as_u64()
                .filter(|v| live && *v <= 100)
                .map(|n| n as u8),
            title: text(&report["title"]).filter(|_| live),
            msg: text(&report["msg"]).filter(|_| live),
            foreground: text(&info["foreground"]["name"]).filter(|_| live),
        })
    }

    pub fn restrict_to_summary(&mut self) {
        self.title = None;
        self.msg = None;
        self.foreground = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn report_and_redaction() {
        let mut report=Observation::parse(&json!({
            "state":"live","status":{"state":"blocked","kind":"permission","msg":"private","title":"secret","progress":42},
            "foreground":{"name":"worker","argv":["sensitive"]},"turn":5,"parent":"t8"
        })).unwrap();
        assert_eq!(report.status, Some(AgentState::Blocked));
        report.restrict_to_summary();
        let safe = serde_json::to_value(report).unwrap();
        assert_eq!(safe["kind"], "permission");
        assert_eq!(safe["progress"], 42);
        for key in ["title", "msg", "foreground", "argv", "labels"] {
            assert!(safe.get(key).is_none());
        }
    }

    #[test]
    fn no_guessing_from_missing_or_unrecognized_reports() {
        for (raw, expected) in [
            (json!(null), None),
            (json!("done"), Some(AgentState::Done)),
            (json!({"state":"future"}), Some(AgentState::Unknown)),
        ] {
            let report = Observation::parse(&json!({"state":"live","status":raw})).unwrap();
            assert_eq!(report.status, expected);
        }
        let finished =
            Observation::parse(&json!({"state":"finished","exit_code":7,"status":"working"}))
                .unwrap();
        assert_eq!(finished.status, None);
        assert_eq!(finished.exit_code, Some(7));
    }
}
