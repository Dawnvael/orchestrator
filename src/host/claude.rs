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

    fn merge_config(
        &self,
        original: &str,
        args: &[String],
        previous: Option<&[String]>,
    ) -> Result<Option<String>> {
        let mut config = if original.trim().is_empty() {
            json!({})
        } else {
            serde_json::from_str(original)?
        };
        let servers = config
            .as_object_mut()
            .context("MCP 配置必须是对象")?
            .entry("mcpServers")
            .or_insert(json!({}))
            .as_object_mut()
            .context("无效的 mcpServers")?;
        let entry = json!({"command":env::current_exe()?,"args":args});
        if let Some(current) = servers.get("orch") {
            if *current == entry {
                return Ok(None);
            }
            let old = previous.context("已有其他 orch 配置")?;
            ensure!(
                *current == json!({"command":env::current_exe()?,"args":old}),
                "已有其他 orch 配置"
            );
        }
        servers.insert("orch".into(), entry);
        Ok(Some(format!(
            "{}\n",
            serde_json::to_string_pretty(&config)?
        )))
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
        plan.files.insert(
            ".mcp.json".into(),
            self.merge_config("", &mcp_args, None)?
                .context("生成 Claude 配置失败")?,
        );
        plan.args.push(format!(
            "--mcp-config={}",
            layout.run.join(".mcp.json").display()
        ));
        plan.add_skills(".claude", spec);
        if spec.profile.mode == Mode::Workspace {
            plan.args.push(spec.task.clone());
            plan.args
                .extend(["--add-dir".into(), layout.project.display().to_string()]);
        } else if spec.initialized {
            plan.args.extend([
                "--append-system-prompt-file".into(),
                layout.run.join("CLAUDE.md").display().to_string(),
                spec.task.clone(),
            ]);
        } else {
            plan.args.push(spec.project_prompt());
        }
        Ok(plan)
    }
}
