use super::*;
const FORWARD: [&str; 7] = [
    "ORCH_TICKET",
    "ORCH_ACTOR",
    "ORCH_TARGET",
    "HC_TERMINAL_ID",
    "HC_SOCKET",
    "ORCH_HC",
    "HC_SESSION",
];

pub(crate) fn mcp_entry(args: &[String], legacy: bool) -> Result<toml::Table> {
    let mut entry = toml::Table::new();
    entry.insert(
        "command".into(),
        toml::Value::try_from(env::current_exe()?)?,
    );
    entry.insert("args".into(), toml::Value::try_from(args)?);
    let mut forward = FORWARD.to_vec();
    if legacy {
        forward.retain(|key| *key != "ORCH_HC");
    }
    if args
        .iter()
        .any(|a| matches!(a.as_str(), "--managed" | "--interactive"))
    {
        forward.extend([
            "ORCH_MANAGED",
            "ORCH_HOME",
            "ORCH_PROJECT_ID",
            "ORCH_DB",
            "ORCH_RUN",
        ]);
    } else if args.iter().any(|a| a == "--project") {
        forward.extend(["ORCH_PROJECT_ID", "ORCH_DB"]);
    }
    entry.insert("env_vars".into(), toml::Value::try_from(forward)?);
    Ok(entry)
}

pub struct Codex;

impl HostAdapter for Codex {
    fn id(&self) -> &'static str {
        "codex"
    }
    fn skills_root(&self) -> Option<&'static str> {
        Some(".agents")
    }
    fn config_path(&self) -> Option<&'static str> {
        Some(".codex/config.toml")
    }
    fn capabilities(&self) -> Capabilities {
        Capabilities {
            model: true,
            effort: true,
            workspace: true,
            access: &["read-only", "workspace-write"],
        }
    }

    fn prepare(&self, spec: &AgentSpec, layout: &Layout) -> Result<LaunchPlan> {
        let mut plan = LaunchPlan::new(spec, layout);
        let mut mcp_args = spec.db_args.clone();
        mcp_args.extend(["mcp".into(), "--managed".into()]);
        // Pin managed credentials even in project mode with a user-level MCP server.
        let entry = if let Some(port) = spec.http_port {
            use crate::mcp::http;
            let mut entry = toml::Table::new();
            entry.insert("url".into(), http::url(port).into());
            entry.insert("bearer_token_env_var".into(), "ORCH_MCP_TOKEN".into());
            entry.insert(
                "http_headers_helper".into(),
                http::helper(&crate::project::home()?, port, true)?.into(),
            );
            entry
        } else {
            mcp_entry(&mcp_args, false)?
        };
        for (key, value) in &entry {
            plan.args
                .extend(["-c".into(), format!("mcp_servers.orch.{key}={value}")]);
        }
        let mut config = toml::Table::new();
        plan.files
            .insert("AGENTS.md".into(), spec.instructions.clone());
        plan.args.push("--no-daemon".into());
        if let Some(model) = &spec.profile.model {
            config.insert("model".into(), model.clone().into());
            plan.args.extend(["--model".into(), model.clone()]);
        }
        if let Some(effort) = &spec.profile.reasoning_effort {
            ensure!(
                matches!(
                    effort.as_str(),
                    "none" | "minimal" | "low" | "medium" | "high" | "xhigh"
                ),
                "Codex 推理强度无效"
            );
            config.insert("model_reasoning_effort".into(), effort.clone().into());
            plan.args
                .extend(["-c".into(), format!("model_reasoning_effort=\"{effort}\"")]);
        }
        if let Some(access) = &spec.profile.access {
            plan.args.extend(["--sandbox".into(), access.clone()]);
        }
        let mut servers = toml::Table::new();
        servers.insert("orch".into(), entry.into());
        config.insert("mcp_servers".into(), servers.into());
        let text = toml::to_string(&config)?;
        plan.files.insert(".codex/config.toml".into(), text);
        plan.add_skills(".agents", spec);
        if spec.profile.mode == Mode::Workspace {
            plan.args.extend([
                "--cd".into(),
                crate::platform::external_path(&layout.run)
                    .display()
                    .to_string(),
            ]);
            if spec.profile.access.as_deref() == Some("workspace-write") {
                plan.args.extend([
                    "--add-dir".into(),
                    crate::platform::external_path(&layout.project)
                        .display()
                        .to_string(),
                ]);
            }
            plan.args.push(format!(
                "{}\n请先读取当前目录 AGENTS.md，项目位于 {}",
                spec.task,
                crate::platform::external_path(&layout.project).display()
            ));
        } else {
            plan.args.push(spec.project_prompt());
        }
        Ok(plan)
    }
}
