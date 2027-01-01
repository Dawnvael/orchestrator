use super::*;

#[derive(Debug, Serialize, Deserialize, rmcp::schemars::JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
#[serde(deny_unknown_fields)]
pub struct WorkItem {
    /// 可分别检查的成果，例如旧数据兼容性结论或跨平台回归结果。
    pub result: String,
    /// 能确认该结果的样例、命令或观察依据。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub check: Option<String>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Fact {
    New {
        owner: String,
        title: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        slug: Option<String>,
        check: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        strategy: Option<Strategy>,
    },
    Delegate {
        parent: Id,
        owner: String,
        title: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        slug: Option<String>,
        why: String,
        check: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        strategy: Option<Strategy>,
    },
    Pause {
        source: Id,
        reason: Option<String>,
    },
    Continue {
        source: Id,
    },
    Close {
        reason: String,
        replacement: Option<Id>,
    },
    Inherit {
        predecessor: Id,
    },
    Claim(Session),
    Resume(Session),
    Launch {
        terminal: Binding,
        role_snapshot: Option<Resource>,
    },
    // Old clients replaced the active method on every use.
    Use(Method),
    Select(Method),
    Strategy(Strategy),
    #[serde(rename = "clear_strategy")]
    ClearStrategy {
        reason: String,
    },
    Stop {
        path: String,
        reason: String,
    },
    Analysis {
        scope: String,
        work_items: Vec<WorkItem>,
        #[serde(skip_serializing_if = "Option::is_none")]
        dependencies: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        uncertainties: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        opportunities: Option<String>,
    },
    Plan {
        text: String,
    },
    Feedback {
        text: String,
    },
    Reply {
        feedback: Id,
        text: String,
    },
    Submit {
        result: String,
        evidence: String,
    },
    Accept {
        request: Id,
        reason: String,
    },
    Reject {
        request: Id,
        reason: String,
    },
}

impl Fact {
    pub fn validate_content(&self) -> Result<()> {
        fn required(fields: &[&str]) -> Result<()> {
            ensure!(fields.iter().all(|s| !s.trim().is_empty()), "内容不能为空");
            Ok(())
        }

        match self {
            Self::New {
                owner,
                title,
                slug,
                check,
                ..
            }
            | Self::Delegate {
                owner,
                title,
                slug,
                check,
                ..
            } => {
                required(&[owner, title, check])?;
                if let Some(slug) = slug {
                    required(&[slug])?;
                }
                if let Self::Delegate { why, .. } = self {
                    required(&[why])?;
                }
                Ok(())
            }
            Self::Claim(s) | Self::Resume(s) => required(&[&s.session]),
            Self::Analysis {
                scope, work_items, ..
            } => {
                required(&[scope])?;
                ensure!(!work_items.is_empty(), "请列出至少一项实际工作");
                for item in work_items {
                    required(&[&item.result])?;
                    if let Some(check) = &item.check {
                        required(&[check])?;
                    }
                }
                Ok(())
            }
            Self::Plan { text } | Self::Feedback { text } | Self::Reply { text, .. } => {
                required(&[text])
            }
            Self::Submit { result, evidence } => required(&[result, evidence]),
            Self::Accept { reason, .. }
            | Self::Reject { reason, .. }
            | Self::ClearStrategy { reason } => required(&[reason]),
            Self::Strategy(s) => required(&[&s.resource.content, &s.reason]),
            Self::Stop { path, reason } => required(&[path, reason]),
            Self::Select(m) | Self::Use(m) => {
                required(&[&m.path, &m.reason, &m.version, &m.content])?;
                for field in [&m.revision, &m.source, &m.pack_version]
                    .into_iter()
                    .flatten()
                {
                    required(&[field])?;
                }
                Ok(())
            }
            Self::Pause { .. }
            | Self::Continue { .. }
            | Self::Close { .. }
            | Self::Inherit { .. } => anyhow::bail!("控制操作需统一处理目标树"),
            Self::Launch { .. } => anyhow::bail!("启动需通过终端协调"),
        }
    }

    pub fn creates_goal(&self) -> bool {
        matches!(self, Self::New { .. } | Self::Delegate { .. })
    }

    pub fn participates(&self) -> bool {
        matches!(self, Self::Claim(_) | Self::Resume(_))
    }

    pub fn recipient(&self, target: Id, current: &Goal) -> Option<Id> {
        match self {
            Self::Submit { .. } => Some(current.parent),
            Self::Feedback { .. } | Self::Reject { .. } => Some(target),
            _ => None,
        }
    }
}
