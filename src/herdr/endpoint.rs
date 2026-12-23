use anyhow::{Result, ensure};
use serde_json::{Value, json};
use std::env;

pub fn executable() -> Result<std::path::PathBuf> {
    if let Some(path) = env::var_os("ORCH_HC") {
        let path = std::path::PathBuf::from(path);
        ensure!(
            path.is_absolute() && path.is_file(),
            "ORCH_HC 必须指向可执行文件的绝对路径"
        );
        return Ok(path);
    }
    crate::platform::executable("hc")
}

pub(super) fn worker_env(db: &std::path::Path) -> Result<Value> {
    let mut vars =
        json!({"ORCH_HC":executable()?, "ORCH_HOME":crate::project::home()?, "ORCH_DB":db});
    for key in ["HC_SOCKET", "HC_SESSION"] {
        if let Ok(value) = env::var(key) {
            vars[key] = Value::String(value);
        }
    }
    Ok(vars)
}

pub(super) fn check_endpoint(start: bool) -> Result<()> {
    // hc connect may start a core. Skip a known missing explicit Unix socket
    // for passive queries. Other endpoint discovery belongs to hc.
    #[cfg(unix)]
    if !start && let Some(path) = std::env::var_os("HC_SOCKET").filter(|p| !p.is_empty()) {
        ensure!(
            std::path::Path::new(&path).try_exists()?,
            "HC_SOCKET 不存在"
        );
    }
    #[cfg(windows)]
    let _ = start;
    Ok(())
}
