use super::*;
use serde_json::json;
pub struct Claude;
impl HostAdapter for Claude {
    fn id(&self) -> &'static str {
        "claude"
    }
    fn skills_root(&self) -> Option<&'static str> {
        Some(".claude")
    }
    fn config_path(&self) -> Option<&'static str> {
        Some(".mcp.json")
    }
    fn capabilities(&self) -> Capabilities {
        Capabilities {
            model: true,
            effort: true,
            workspace: true,
            access: &[],
        }
    }

    fn prepare(&self, spec: &AgentSpec, layout: &Layout) -> Result<LaunchPlan> {
        let mut plan = LaunchPlan::new(spec, layout);
        let mut mcp_args = spec.db_args.clone();
        mcp_args.extend(["mcp".into(), "--managed".into()]);
        let mut settings = json!({});
        if let Some(model) = &spec.profile.model {
            settings["model"] = json!(model);
            plan.args.extend(["--model".into(), model.clone()]);
        }
        if let Some(effort) = &spec.profile.reasoning_effort {
            ensure!(
                matches!(effort.as_str(), "low" | "medium" | "high" | "xhigh" | "max"),
                "Claude 推理强度无效"
            );
            plan.args.extend(["--effort".into(), effort.clone()]);
        }
        plan.files
            .insert("CLAUDE.md".into(), spec.instructions.clone());
        plan.files.insert(
            ".claude/settings.json".into(),
            serde_json::to_string_pretty(&settings)?,
        );
        let mcp = if let Some(port) = spec.http_port {
            json!({"mcpServers":{"orch":{
                "type":"http","url":crate::mcp::http::url(port),
                "headers":{"Authorization":"Bearer ${ORCH_MCP_TOKEN}"}
            }}})
            .to_string()
        } else {
            json!({"mcpServers":{"orch":{"command":env::current_exe()?,"args":mcp_args}}})
                .to_string()
        };
        plan.files.insert(".mcp.json".into(), mcp);
        plan.args.push(format!(
            "--mcp-config={}",
            crate::platform::external_path(&layout.run.join(".mcp.json")).display()
        ));
        plan.add_skills(".claude", spec);
        if spec.profile.mode == Mode::Workspace {
            plan.args.push(spec.task.clone());
            plan.args.extend([
                "--add-dir".into(),
                crate::platform::external_path(&layout.project)
                    .display()
                    .to_string(),
            ]);
        } else if spec.initialized {
            plan.args.extend([
                "--append-system-prompt-file".into(),
                crate::platform::external_path(&layout.run.join("CLAUDE.md"))
                    .display()
                    .to_string(),
                spec.task.clone(),
            ]);
        } else {
            plan.args.push(spec.project_prompt());
        }
        Ok(plan)
    }
}
