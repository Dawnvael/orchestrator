//! Local Web transport. A private launch link establishes the browser session.
//! Bookmarks contain only navigation coordinates, never the launch credential.
use crate::{
    query::tracking::{self, Read},
    service::navigation::{self, Destination},
    work::Id,
};
use axum::{
    Router,
    extract::{Path, State},
    http::{HeaderMap, Method, StatusCode},
    response::{Html, IntoResponse, Response},
    routing::get,
};
use serde_json::json;
use std::{path::PathBuf, sync::Arc};

struct Tracker {
    path: PathBuf,
    host: String,
    cookie: String,
    library: String,
    limit: Arc<tokio::sync::Semaphore>,
}

enum Action {
    Read(Read),
    Navigate(Id, Id, Destination),
}

fn route(method: &Method, path: &str) -> Option<Action> {
    let parts: Vec<_> = path.split('/').collect();
    if method == Method::POST {
        let ["projects", project, "goals", goal, action] = parts.as_slice() else {
            return None;
        };
        let destination = match *action {
            "focus" => Destination::Herdr,
            "open" => Destination::Workspace,
            _ => return None,
        };
        return Some(Action::Navigate(
            project.parse().ok()?,
            goal.parse().ok()?,
            destination,
        ));
    }
    let request = match parts.as_slice() {
        ["projects"] => Read::Projects,
        ["projects", p, "tree"] => Read::Tree(p.parse().ok()?),
        ["projects", p, "history", cursor] => {
            Read::Events(p.parse().ok()?, None, cursor.parse().ok()?)
        }
        ["projects", p, "goals", g] => Read::Goal(p.parse().ok()?, g.parse().ok()?),
        ["projects", p, "goals", g, "history", cursor] => {
            Read::Events(p.parse().ok()?, Some(g.parse().ok()?), cursor.parse().ok()?)
        }
        ["projects", p, "goals", g, "messages", cursor] => {
            Read::Messages(p.parse().ok()?, g.parse().ok()?, cursor.parse().ok()?)
        }
        ["projects", p, "goals", g, "runs"] => Read::Runs(p.parse().ok()?, g.parse().ok()?),
        _ => return None,
    };
    Some(Action::Read(request))
}

async fn api(
    State(tracker): State<Arc<Tracker>>,
    Path(path): Path<String>,
    method: Method,
    headers: HeaderMap,
) -> Response {
    let authorized = headers
        .get_all("cookie")
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|line| line.split(';'))
        .any(|pair| pair.trim() == tracker.cookie);
    if !authorized {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    if method == Method::POST
        && headers.get("origin").and_then(|v| v.to_str().ok())
            != Some(&format!("http://{}", tracker.host))
    {
        return StatusCode::FORBIDDEN.into_response();
    }
    let Some(action) = route(&method, &path) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    data(tracker, action, headers).await
}

async fn data(tracker: Arc<Tracker>, action: Action, headers: HeaderMap) -> Response {
    if headers.get("host").and_then(|h| h.to_str().ok()) != Some(tracker.host.as_str())
        || headers.get("x-orch-view").is_none_or(|value| value != "1")
    {
        return StatusCode::FORBIDDEN.into_response();
    }
    let Ok(permit) = tracker.limit.clone().try_acquire_owned() else {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    };
    let result = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        match action {
            Action::Read(request) => tracking::read(&tracker.path, request),
            Action::Navigate(project, goal, destination) => {
                navigation::navigate(&tracker.path, project, goal, destination)
            }
        }
    })
    .await;
    let (status, body) = match result {
        Ok(Ok(value)) => (StatusCode::OK, value),
        Ok(Err(e)) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            json!({"error":e.to_string()}),
        ),
        Err(_) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            json!({"error":"读取工作库失败"}),
        ),
    };
    (
        status,
        [
            ("content-type", "application/json"),
            ("cache-control", "no-store"),
        ],
        body.to_string(),
    )
        .into_response()
}

mod assets {
    include!(concat!(env!("OUT_DIR"), "/web_assets.rs"));
}

async fn asset(Path(name): Path<String>) -> Response {
    let Some((content_type, bytes)) = assets::asset(&name) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let cache = if name == "licenses.txt" {
        "no-cache"
    } else {
        "public, max-age=31536000, immutable"
    };
    (
        [
            ("content-type", content_type),
            ("cache-control", cache),
            ("x-content-type-options", "nosniff"),
        ],
        bytes,
    )
        .into_response()
}

async fn page(State(tracker): State<Arc<Tracker>>) -> impl IntoResponse {
    let policy = concat!(
        "default-src 'none'; style-src 'self' 'unsafe-inline'; script-src 'self'; ",
        "font-src 'self'; img-src 'self' data:; ",
        "connect-src 'self'; frame-ancestors 'none'; base-uri 'none'"
    );
    (
        [
            ("cache-control", "no-store"),
            ("referrer-policy", "no-referrer"),
            ("content-security-policy", policy),
        ],
        Html(include_str!("../web/dist/index.html").replace("__ORCH_LIBRARY__", &tracker.library)),
    )
}

async fn authorize(State(tracker): State<Arc<Tracker>>, headers: HeaderMap) -> Response {
    if headers.get("host").and_then(|v| v.to_str().ok()) != Some(tracker.host.as_str()) {
        return StatusCode::FORBIDDEN.into_response();
    }
    let cookie = format!(
        "{}; HttpOnly; SameSite=Strict; Path=/api/{}/; Max-Age=2592000",
        tracker.cookie, tracker.library
    );
    ([("set-cookie", cookie)], page(State(tracker)).await).into_response()
}

pub(crate) fn router(
    path: PathBuf,
    address: std::net::SocketAddr,
    key: &str,
    session: &str,
) -> Router {
    let prefix = format!("/{key}/");
    let library = crate::fingerprint(session)[..16].to_owned();
    let tracker = Arc::new(Tracker {
        path,
        host: address.to_string(),
        cookie: format!("orch_{library}={session}"),
        library: library.clone(),
        limit: Arc::new(tokio::sync::Semaphore::new(4)),
    });
    Router::new()
        .route("/", get(page))
        .route("/assets/{name}", get(asset))
        .route("/projects/{project}", get(page))
        .route("/projects/{project}/goals/{goal}", get(page))
        .route(&format!("/api/{library}/{{*path}}"), get(api).post(api))
        .route(&prefix, get(authorize))
        // Retain the original capability-bound snapshot for existing local clients.
        .route(
            &format!("{prefix}snapshot"),
            get(|State(t), h| data(t, Action::Read(Read::Legacy(None)), h)),
        )
        .route(
            &format!("{prefix}snapshot/{{id}}"),
            get(|State(t), Path(id): Path<Id>, h| data(t, Action::Read(Read::Legacy(Some(id))), h)),
        )
        .with_state(tracker)
}
