//! Host configuration contains a helper command, never a user or worker secret.
use super::*;
use crate::{platform, service};
use std::{env, fs, io::Write, path::Path};

pub fn url(port: u16) -> String {
    format!("http://127.0.0.1:{port}/mcp")
}

fn read_secret(home: &Path) -> Result<String> {
    let path = home.join("http/token");
    ensure!(path.symlink_metadata()?.is_file(), "无效的服务凭据文件");
    let value = fs::read_to_string(path)?;
    ensure!(
        value.len() == 32 && value.bytes().all(|b| b.is_ascii_hexdigit()),
        "服务凭据无效"
    );
    Ok(value)
}

pub(crate) fn secret(home: &Path) -> Result<String> {
    let path = home.join("http/token");
    if !path.exists() {
        let value = service::random()?;
        platform::create_private_file(&path)?.write_all(value.as_bytes())?;
    }
    read_secret(home)
}

pub fn helper(home: &Path, port: u16, managed: bool) -> Result<String> {
    fn quote(path: &Path) -> Result<String> {
        let text = platform::external_path(path).to_str().context("路径无效")?;
        #[cfg(windows)]
        {
            ensure!(
                !text.contains(['%', '!', '"']),
                "请求头助手路径包含特殊字符"
            );
            Ok(format!("\"{text}\""))
        }
        #[cfg(not(windows))]
        Ok(shlex::try_quote(text)?.into_owned())
    }
    let exe = quote(&env::current_exe()?)?;
    if managed {
        return Ok(format!("{exe} headers --managed"));
    }
    Ok(format!(
        "{exe} headers --home {} --port {port}",
        quote(home)?
    ))
}

// A terminal address only identifies a terminal within its own hc instance.
pub(super) fn herdr_endpoint() -> String {
    let socket = env::var("HC_SOCKET").unwrap_or_default();
    let session = env::var("HC_SESSION").unwrap_or_default();
    crate::fingerprint(&format!("{socket}\0{session}"))
}

pub fn headers(home: Option<PathBuf>, requested: Option<u16>, managed: bool) -> Result<()> {
    if managed {
        // Override any inherited user helper. The worker supplies its own
        // bearer token through the host's environment variable mechanism.
        println!("{{}}");
        return Ok(());
    }
    service::require_local_user()?;
    let home = home.map_or_else(project::home, Ok)?;
    ensure!(home.is_absolute(), "需要绝对工作库目录");
    let port = requested.map_or_else(service::port, Ok)?;
    service::ensure_running(&home, Some(port), 0)?;
    let mut headers =
        json!({"Authorization":format!("Bearer {}.{}",read_secret(&home)?, service::random()?)});
    if let Ok(terminal) = env::var("HC_TERMINAL_ID") {
        headers["X-Orch-Terminal"] = terminal.into();
        headers["X-Orch-Herdr"] = herdr_endpoint().into();
    }
    println!("{headers}");
    Ok(())
}

pub(super) fn managed(home: &Path, bearer: &str) -> Result<(Id, Id, Actor)> {
    let mut parts = bearer.splitn(4, '.');
    let project: Id = parts.next().context("project")?.parse()?;
    let target: Id = parts.next().context("target")?.parse()?;
    let ticket = parts.next().context("ticket")?;
    let address = parts.next().context("terminal")?;
    ensure!(project > 0 && target > 0 && ticket.len() == 32, "凭据无效");
    let goal = crate::store::scoped::binding_goal(home, project, target)?;
    let actor = Actor {
        name: goal.owner.clone(),
        ticket: Some(ticket.into()),
        address: Some(address.into()),
    };
    actor.authorize(&goal.owner, Some(&goal))?;
    Ok((project, target, actor))
}
