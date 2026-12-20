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

    fn merge_config(
        &self,
        original: &str,
        args: &[String],
        previous: Option<&[String]>,
    ) -> Result<Option<String>> {
        let config = original.parse::<toml::Table>()?;
        let entry = mcp_entry(args, false)?;
        if let Some(current) = config
            .get("mcp_servers")
            .and_then(|servers| servers.get("orch"))
        {
            if current.as_table() == Some(&entry) {
                return Ok(None);
            }
            let old = previous.unwrap_or(args);
            let render = |legacy| -> Result<String> {
                Ok(format!(
                    "\n[mcp_servers.orch]\n{}",
                    toml::to_string(&mcp_entry(old, legacy)?)?
                ))
            };
            let mut block = render(false)?;
            if !original.contains(&block) {
                // Earlier installations predate the explicit hc executable override.
                block = render(true)?;
            }
            ensure!(original.contains(&block), "已有其他 orch 配置");
            let updated = original.replacen(
                &block,
                &format!("\n[mcp_servers.orch]\n{}", toml::to_string(&entry)?),
                1,
            );
            ensure!(
                updated.parse::<toml::Table>()?["mcp_servers"]["orch"].as_table() == Some(&entry),
                "配置迁移失败"
            );
            return Ok(Some(updated));
        }
        let text = format!(
            "{original}\n[mcp_servers.orch]\n{}",
            toml::to_string(&entry)?
        );
        text.parse::<toml::Table>()?;
        Ok(Some(text))
    }

    fn prepare(&self, spec: &AgentSpec, layout: &Layout) -> Result<LaunchPlan> {
        let mut plan = LaunchPlan::new(spec, layout);
        let mut mcp_args = spec.db_args.clone();
        mcp_args.extend(["mcp".into(), "--managed".into()]);
        // Pin managed credentials even in project mode with a user-level MCP server.
        let entry = mcp_entry(&mcp_args, false)?;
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
        let text = toml::to_string(&config)?;
        let text = self
            .merge_config(&text, &mcp_args, None)?
            .context("生成 Codex 配置失败")?;
        plan.files.insert(".codex/config.toml".into(), text);
        plan.add_skills(".agents", spec);
        if spec.profile.mode == Mode::Workspace {
            plan.args
                .extend(["--cd".into(), layout.run.display().to_string()]);
            if spec.profile.access.as_deref() == Some("workspace-write") {
                plan.args
                    .extend(["--add-dir".into(), layout.project.display().to_string()]);
            }
            plan.args.push(format!(
                "{}\n请先读取当前目录 AGENTS.md，项目位于 {}",
                spec.task,
                layout.project.display()
            ));
        } else {
            plan.args.push(spec.project_prompt());
        }
        Ok(plan)
    }
}

#[test]
fn migrate_generated_hc_environment_only() -> Result<()> {
    let args = vec!["mcp".to_owned()];
    let old = format!(
        "# user\n\n[mcp_servers.orch]\n{}",
        toml::to_string(&mcp_entry(&args, true)?)?
    );
    let updated = Codex.merge_config(&old, &args, None)?.unwrap();
    assert!(updated.starts_with("# user") && updated.contains("ORCH_HC"));
    assert!(Codex.merge_config(&updated, &args, None)?.is_none());
    assert!(
        Codex
            .merge_config(&old.replace("HC_SOCKET", "CUSTOM"), &args, None)
            .is_err()
    );
    Ok(())
}
