//! Own only the exact server definition recorded by install. Configuration
//! files can contain unrelated credentials, so never print their contents.
use super::{Plan, check_directory, read};
use crate::{host, platform};
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::{
    env,
    path::{Path, PathBuf},
};

fn location(name: &str, user: &Path) -> Result<PathBuf> {
    let path = match name {
        "codex" => env::var_os("CODEX_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| user.join(".codex"))
            .join("config.toml"),
        "claude" => env::var_os("CLAUDE_CONFIG_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| user.to_owned())
            .join(".claude.json"),
        _ => bail!("不支持的宿主 {name}"),
    };
    ensure!(path.is_absolute(), "宿主配置路径必须为绝对路径");
    check_directory(path.parent().context("缺少宿主配置目录")?)?;
    Ok(path)
}

fn entry(name: &str) -> Result<Value> {
    use crate::mcp::http;
    let port = crate::service::port()?;
    let url = http::url(port);
    let helper = http::helper(&crate::project::home()?, port, false)?;
    if name == "codex" {
        return Ok(json!({"url":url,"http_headers_helper":helper}));
    }
    Ok(json!({"type":"http","url":url,"headersHelper":helper}))
}

fn current(name: &str, text: &str) -> Result<Option<Value>> {
    if name == "codex" {
        let doc = text
            .parse::<toml::Table>()
            .map_err(|_| anyhow::anyhow!("Codex 配置 TOML 无效"))?;
        return doc
            .get("mcp_servers")
            .and_then(|s| s.get("orch"))
            .map(serde_json::to_value)
            .transpose()
            .map_err(Into::into);
    }
    let doc = claude_config(text)?;
    Ok(doc.get("mcpServers").and_then(|s| s.get("orch")).cloned())
}

fn claude_config(text: &str) -> Result<Value> {
    if text.trim().is_empty() {
        return Ok(json!({}));
    }
    let doc: Value = serde_json::from_str(text).context("Claude 用户配置无效")?;
    ensure!(
        doc.is_object() && doc.get("mcpServers").is_none_or(Value::is_object),
        "Claude MCP 配置必须是对象"
    );
    Ok(doc)
}

fn codex_block(value: &Value) -> Result<String> {
    Ok(format!("\n[mcp_servers.orch]\n{}", toml::to_string(value)?))
}

fn update(name: &str, text: &str, old: Option<&Value>, next: Option<&Value>) -> Result<String> {
    let result = if name == "codex" {
        let mut doc = text.to_owned();
        if let Some(old) = old {
            let block = codex_block(old)?;
            ensure!(doc.contains(&block), "Codex 的 orch 配置区块已编辑，请核对");
            doc = doc.replacen(&block, "", 1);
        }
        if let Some(next) = next {
            doc.push_str(&codex_block(next)?);
        }
        doc
    } else {
        let mut doc = claude_config(text)?;
        if let Some(entry) = next {
            doc["mcpServers"]["orch"] = entry.clone();
        } else if let Some(servers) = doc.get_mut("mcpServers").and_then(Value::as_object_mut) {
            servers.remove("orch");
        }
        format!("{}\n", serde_json::to_string_pretty(&doc)?)
    };
    ensure!(
        current(name, &result)?.as_ref() == next,
        "无法安全更新 {name} MCP 配置"
    );
    Ok(result)
}

impl Plan {
    pub(super) fn registration(
        &mut self,
        name: &str,
        user: &Path,
        home: &Path,
        remove: bool,
    ) -> Result<()> {
        let path = location(name, user)?;
        let receipt = home.join(format!(".{name}-mcp.json"));
        let saved = read(&receipt)?;
        let owned: Option<Value> = saved
            .as_deref()
            .map(serde_json::from_str)
            .transpose()?
            .flatten();
        let original = read(&path)?;
        let text = original.as_deref().unwrap_or_default();
        let actual = current(name, text)?;
        let desired = if remove { None } else { Some(entry(name)?) };
        if actual.is_some() && actual != owned {
            if remove {
                eprintln!("保留非托管 MCP 入口 {}", path.display());
                return Ok(());
            }
            bail!("{} 已有其他 orch MCP 配置，请核对", path.display());
        }
        if actual != desired {
            let new = update(name, text, actual.as_ref(), desired.as_ref())?;
            self.write(&path, original, &new)?;
        }
        if owned != desired {
            self.write(&receipt, saved, &serde_json::to_string(&desired)?)?;
        }
        if self.preview && !remove && actual == desired {
            println!("{name} 用户级 MCP · {}", path.display());
        }
        Ok(())
    }
}

pub fn installed(name: &str) -> Result<bool> {
    let path = location(name, &platform::home_dir()?)?;
    Ok(current(name, &read(&path)?.unwrap_or_default())? == Some(entry(name)?))
}

/// Only remove a generated project entry when its arguments and executable
/// still point to this exact project and the user-level replacement is ready.
pub fn migrate(name: &str, text: &str, candidates: &[Vec<String>]) -> Result<Option<String>> {
    let Some(actual) = current(name, text)? else {
        return Ok(None);
    };
    ensure!(installed(name)?, "请先完成 {name} 用户级 MCP 安装");
    // Old Windows registrations may use a drive path instead of its extended form.
    // Compare only known path arguments lexically. Keep the original for exact removal.
    let mut comparable = actual.clone();
    if let Some(command) = actual["command"].as_str()
        && platform::same_path(Path::new(command), &env::current_exe()?)
    {
        comparable["command"] = json!(env::current_exe()?);
    }
    let mut matches = false;
    for args in candidates {
        if let Some(saved) = actual["args"][1].as_str()
            && args.first().is_some_and(|arg| arg == "--db")
            && platform::same_path(Path::new(saved), Path::new(&args[1]))
        {
            comparable["args"][1] = json!(args[1]);
        }
        if name == "codex" {
            matches = serde_json::to_value(host::codex::mcp_entry(args, false)?)? == comparable
                || serde_json::to_value(host::codex::mcp_entry(args, true)?)? == comparable;
        } else {
            matches = json!({"command":env::current_exe()?, "args":args}) == comparable;
        }
        if matches {
            break;
        }
    }
    ensure!(matches, "已有其他 orch 配置，保留项目入口");
    Ok(Some(update(name, text, Some(&actual), None)?))
}

pub fn diagnose_project(name: &str) -> Result<()> {
    let relative = host::adapter(name)?.config_path().context("未知宿主")?;
    let global = location(name, &platform::home_dir()?)?;
    for root in env::current_dir()?.ancestors() {
        let path = root.join(relative);
        if path == global
            || (path.is_file()
                && path.canonicalize()? == global.canonicalize().unwrap_or_else(|_| global.clone()))
        {
            continue;
        }
        if let Some(text) = read(&path)?
            && current(name, &text)?.is_some()
        {
            println!(
                "项目 MCP 同名入口 {}，核对来源后可在项目根目录执行 orch init --host {name} --migrate-mcp",
                path.display()
            );
            break;
        }
    }
    Ok(())
}
