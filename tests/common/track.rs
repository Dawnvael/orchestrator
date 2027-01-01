//! Only the trusted local operator can launch the read-only tracking UI.
use super::{Project, failure, output};
use serde_json::{Value, json};
use std::{
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    time::Duration,
};

fn free_port() -> u16 {
    TcpListener::bind(("127.0.0.1", 0))
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

struct Tracker<'a> {
    project: &'a Project,
    host: String,
    prefix: String,
    project_id: String,
}

impl<'a> Tracker<'a> {
    fn start(project: &'a Project) -> Self {
        Self::launch(project, project.orch(&["track", "--no-open"]))
    }

    fn launch(project: &'a Project, mut command: std::process::Command) -> Self {
        let url = output(command.env("ORCH_PORT", free_port().to_string()));
        let (base, id) = url.trim().split_once("?project=").unwrap();
        let (host, path) = base
            .strip_prefix("http://")
            .unwrap()
            .split_once('/')
            .unwrap();
        assert!(host.starts_with("127.0.0.1:"));
        Self {
            project,
            host: host.to_owned(),
            prefix: format!("/{path}"),
            project_id: id.to_owned(),
        }
    }

    fn browser(&self) -> (String, String) {
        let access = self.http("GET", &self.prefix, "", 200);
        let cookie = access
            .lines()
            .find_map(|l| l.strip_prefix("set-cookie: "))
            .unwrap();
        assert!(cookie.contains("HttpOnly") && cookie.contains("SameSite=Strict"));
        let api = cookie
            .split("Path=")
            .nth(1)
            .unwrap()
            .split(';')
            .next()
            .unwrap();
        let headers = format!(
            "X-Orch-View: 1\r\nCookie: {}\r\n",
            cookie.split(';').next().unwrap()
        );
        (api.to_owned(), headers)
    }

    fn request(&self, path: &str, expected: u16, header: bool) -> String {
        let flag = if header { "X-Orch-View: 1\r\n" } else { "" };
        let reply = self.http("GET", &format!("{}{}", self.prefix, path), flag, expected);
        reply.split_once("\r\n\r\n").unwrap().1.to_owned()
    }

    fn http(&self, method: &str, path: &str, headers: &str, expected: u16) -> String {
        let mut socket = TcpStream::connect(&self.host).unwrap();
        socket
            .set_read_timeout(Some(Duration::from_secs(10)))
            .unwrap();
        write!(
            socket,
            "{method} {path} HTTP/1.1\r\nHost: {}\r\n{headers}Connection: close\r\nContent-Length: 0\r\n\r\n",
            self.host
        ).unwrap();
        let mut reply = String::new();
        socket.read_to_string(&mut reply).unwrap();
        assert!(
            reply.starts_with(&format!("HTTP/1.1 {expected} ")),
            "{}",
            reply.lines().next().unwrap()
        );
        reply
    }
}

impl Drop for Tracker<'_> {
    fn drop(&mut self) {
        let _ = self.project.orch(&["serve", "stop"]).output();
    }
}

#[test]
fn tracking_embeds_the_production_app_and_serves_only_built_assets() {
    let p = Project::new();
    let tracker = Tracker::start(&p);
    let page = tracker.http("GET", "/projects/1/goals/1", "", 200);
    assert!(page.contains("script-src 'self'"));
    assert!(!page.contains("__ORCH_LIBRARY__"));
    let mut types = std::collections::BTreeSet::new();
    for link in page
        .split('"')
        .filter(|value| value.starts_with("/assets/"))
    {
        let mime = if link.ends_with(".css") {
            "text/css"
        } else {
            "text/javascript"
        };
        types.insert(mime);
        let response = tracker.http("GET", link, "", 200);
        assert!(response.contains(&format!("content-type: {mime}")));
        assert!(response.contains("immutable"));
        assert!(!response.contains("Atlas Studio"));
        assert!(!response.contains(&tracker.prefix));
    }
    assert_eq!(types.len(), 2);
    tracker.http("GET", "/assets/missing.js", "", 404);
    tracker.http("GET", "/mocks/server.ts", "", 404);
}

#[test]
fn tracking_refresh_is_scoped_read_only_and_omits_credentials() {
    let p = Project::new();
    p.fails(&["--as", "A", "track"], "需要用户身份");
    let tracker = Tracker::start(&p);
    assert!(tracker.request("", 200, false).contains("目标追踪"));
    tracker.request("snapshot", 403, false);
    let read =
        |path: &str| serde_json::from_str::<Value>(&tracker.request(path, 200, true)).unwrap();
    assert_eq!(read("snapshot")["goals"], json!([]));
    p.run(&["--as", "user", "new", "A", "root", "check"]);
    p.run(&["--as", "A", "claim", "1", "manual"]);
    p.run(&["--as", "A", "delegate", "1", "B", "child", "review", "test"]);
    p.run(&["--as", "B", "claim", "2", "manual"]);
    p.run(&["--as", "B", "submit", "2", "done", "proof"]);
    std::fs::create_dir(p.path().join("other")).unwrap();
    p.run(&["project", "add", "other"]);
    p.run(&[
        "--project",
        "2",
        "--as",
        "user",
        "new",
        "A",
        "other-project-goal",
        "other",
    ]);
    let db = rusqlite::Connection::open(p.database()).unwrap();
    db.execute_batch(
        r#"
        DELETE FROM scoped_goal_view_v1 WHERE project_id=1 AND target=2;
        INSERT INTO scoped_launches(project_id,target,ticket,host,role,actor)
          VALUES(1,1,'secret-ticket','console','review','A');
    "#,
    )
    .unwrap();
    let snapshot = read(&format!("snapshot/{}", tracker.project_id));
    assert_eq!(snapshot["project"], 1);
    assert_eq!(snapshot["goals"][0]["activity"]["launching"], true);
    let child = &snapshot["goals"][1];
    assert_eq!(child["parent"], 1);
    assert_eq!(child["state"], "review");
    assert_eq!(child["evidence"], "proof");
    assert_eq!(child["activity"]["events"][0]["action"], "submit");
    assert!(!snapshot.to_string().contains("secret-ticket"));
    assert!(!snapshot.to_string().contains("other-project-goal"));
    assert_eq!(
        read("snapshot/2")["goals"][0]["title"],
        "other-project-goal"
    );
    let count: i64 = db
        .query_row(
            "SELECT count(*) FROM scoped_goal_view_v1 WHERE project_id=1",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(count, 1);
}

#[test]
fn shared_backend_resolves_projects_per_tab_and_rotates_access_on_restart() {
    let p = Project::new();
    let tracker = Tracker::start(&p);
    let base = format!("http://{}{}", tracker.host, tracker.prefix);
    let root = p.path().join("nested");
    std::fs::create_dir(&root).unwrap();
    p.run(&["project", "add", "nested"]);
    let nested = output(p.orch(&["track", "--no-open"]).current_dir(&root));
    assert_eq!(nested.trim(), format!("{base}?project=2"));
    let explicit = p.run(&["--project", "nested", "track", "--no-open"]);
    assert_eq!(nested, explicit);
    assert_eq!(nested, p.run(&["track", "--project", "2", "--no-open"]));
    assert_eq!(
        p.run(&["track", "--no-open"]).trim(),
        format!("{base}?project=1")
    );
    p.fails(
        &["--project", "missing", "track", "--no-open"],
        "项目不存在",
    );
    for args in [
        &["track", "--no-open"],
        &["serve", "status"],
        &["serve", "stop"],
        &["serve", "restart"],
    ] {
        failure(p.orch(args).env("ORCH_MANAGED", "1"), "托管进程");
    }
    let status = p.run(&["serve", "status"]);
    assert!(status.contains(&tracker.host));
    assert!(!status.contains(&tracker.prefix));
    let occupied = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let unavailable = occupied.local_addr().unwrap().port().to_string();
    p.fails(
        &["track", "--no-open", "--port", &unavailable],
        "Web 正在使用",
    );
    p.fails(
        &["serve", "restart", "--web-port", &unavailable],
        "无法监听本机追踪端口",
    );
    assert_eq!(status, p.run(&["serve", "status"]));
    let web_port = tracker.host.split_once(':').unwrap().1;
    let restarted = p.run(&["serve", "restart", "--web-port", web_port]);
    assert_eq!(status.lines().next(), restarted.lines().next());
    tracker.request("", 404, false);
    let new_url = p.run(&["track", "--no-open", "--port", web_port]);
    assert!(new_url.contains(&tracker.host));
    assert!(!new_url.contains(&tracker.prefix));
    p.run(&["serve", "stop"]);
    assert!(p.run(&["serve", "status"]).contains("离线"));
    assert!(TcpStream::connect(&tracker.host).is_err());
}

#[test]
#[cfg(any(target_os = "macos", target_os = "linux"))]
fn background_service_does_not_keep_host_descriptors_alive() {
    use std::os::{
        fd::AsRawFd,
        unix::{net::UnixStream, process::CommandExt},
    };

    let p = Project::new();
    let (mut reader, writer) = UnixStream::pair().unwrap();
    let fd = writer.as_raw_fd();
    let mut helper = p.orch(&["track", "--no-open"]);
    // SAFETY: fcntl is async-signal-safe. Clear close-on-exec only in the helper
    // to simulate an inherited host pipe without affecting other tests.
    unsafe {
        helper.pre_exec(move || {
            if libc::fcntl(fd, libc::F_SETFD, 0) < 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let _tracker = Tracker::launch(&p, helper);
    drop(writer);
    // A concurrent fork can briefly hold a copy until exec. The persistent
    // backend must release the pipe while it is still running.
    reader.set_nonblocking(true).unwrap();
    let deadline = std::time::Instant::now() + Duration::from_secs(2);
    loop {
        match reader.read(&mut [0]) {
            Ok(0) => break,
            Err(err)
                if err.kind() == std::io::ErrorKind::WouldBlock
                    && std::time::Instant::now() < deadline =>
            {
                std::thread::sleep(Duration::from_millis(10))
            }
            result => panic!("inherited descriptor still open: {result:?}"),
        }
    }
}

#[test]
fn simultaneous_headers_and_track_launch_one_backend() {
    let p = Project::new();
    let port = free_port().to_string();
    let call = |args: &[&str]| output(p.orch(args).env("ORCH_PORT", &port));
    let (headers, first, second) = std::thread::scope(|scope| {
        let headers = scope.spawn(|| call(&["headers"]));
        let first = scope.spawn(|| call(&["track", "--no-open"]));
        let second = call(&["track", "--no-open"]);
        (headers.join().unwrap(), first.join().unwrap(), second)
    });
    let tracker = Tracker::start(&p);
    assert_eq!(first, second);
    assert!(first.contains(&tracker.host));
    let auth: Value = serde_json::from_str(&headers).unwrap();
    let bearer = auth["Authorization"].as_str().unwrap();
    let mut socket = TcpStream::connect(format!("127.0.0.1:{port}")).unwrap();
    socket
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    write!(socket, "POST /_orch/stop HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: {bearer}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").unwrap();
    let mut response = String::new();
    socket.read_to_string(&mut response).unwrap();
    assert!(response.starts_with("HTTP/1.1 403 "));
    tracker.request("snapshot/1", 200, true);
}

#[test]
#[cfg(unix)]
#[ignore = "requires hc"]
fn tracking_shows_terminal_exit_without_completing_goal() {
    let super::Core(ref project) = super::Core(Project::new());
    project.run(&["--as", "user", "new", "A", "track", "proof"]);
    project.run(&["--as", "user", "launch", "1", "console"]);
    project.until(&["read", "1"], "G1 >");
    project.script("herdr-app", r#"echo "$@" > "$XDG_STATE_HOME/focused""#);
    let tracker = Tracker::launch(project, project.with_scripts(&["track", "--no-open"]));
    let address = project.worker_address("1");
    let url = output(
        project
            .orch(&["track", "--no-open"])
            .env("HC_TERMINAL_ID", &address),
    );
    assert!(url.ends_with("?project=1&goal=1\n"));
    let (api, headers) = tracker.browser();
    let nav_headers = format!("{headers}Origin: http://{}\r\n", tracker.host);
    let focus = format!("{api}projects/1/goals/1/focus");
    tracker.http("POST", &focus, &nav_headers, 200);
    assert_eq!(
        std::fs::read_to_string(project.path().join("focused"))
            .unwrap()
            .trim(),
        format!("do agent.focus --terminal {address}")
    );
    let snapshot =
        || serde_json::from_str::<Value>(&tracker.request("snapshot", 200, true)).unwrap();
    let active = snapshot();
    let goal = &active["goals"][0];
    assert_eq!(goal["state"], "active");
    assert_eq!(goal["telemetry"]["state"], "live");
    assert_eq!(goal["activity"]["runs"][0]["host"], "console");
    assert!(!active.to_string().contains("ticket"));
    project.hc(&["kill", &project.worker_address("1")]);
    project.until(&["live"], "已退出");
    let exited = snapshot();
    assert_eq!(exited["goals"][0]["telemetry"]["state"], "finished");
    assert_eq!(exited["goals"][0]["state"], "active");
    tracker.http("POST", &focus, &nav_headers, 500);
    let mut user = super::mcp::Client::start(project.orch(&["mcp", "--interactive"]));
    let selected = user.call("get_goal", json!({"target":1,"include":["runtime"]}));
    assert_eq!(selected["continuation"]["action"], "launch_agent");
    assert_eq!(selected["continuation"]["restart"], true);
    let new = user.call("launch_agent", json!({"target":1,"restart":true}));
    assert_ne!(new["terminal"], address);
    project.until(&["read", "1"], "G1 >");
    user.denied("launch_agent", json!({"target":1,"restart":true}));
}

#[test]
fn authorized_bookmarks_load_small_trees_and_scoped_history() {
    let p = Project::new();
    p.run(&["--as", "user", "new", "A", "launch", "private proof"]);
    p.run(&["--as", "A", "claim", "1", "main"]);
    let db = rusqlite::Connection::open(p.database()).unwrap();
    for n in 1..=33 {
        db.execute(
            "INSERT INTO scoped_deliveries(project_id,id,target,message) VALUES(1,?,1,?)",
            rusqlite::params![n, format!("private message {n}")],
        )
        .unwrap();
        db.execute("INSERT INTO scoped_events(project_id,id,target,actor,action,body) VALUES(1,?,1,'A','plan',?)",
            rusqlite::params![n+2,json!({"text":format!("private plan {n}")}).to_string()]).unwrap();
    }
    let tracker = Tracker::start(&p);
    let (api, headers) = tracker.browser();
    let endpoint = |suffix: &str| format!("{api}projects/1/{suffix}");
    let fetch = |suffix: &str| {
        let reply = tracker.http("GET", &endpoint(suffix), &headers, 200);
        serde_json::from_str::<Value>(reply.split_once("\r\n\r\n").unwrap().1).unwrap()
    };
    tracker.http("GET", &endpoint("tree"), "X-Orch-View: 1\r\n", 401);
    tracker.http("POST", &endpoint("goals/1/open"), &headers, 403);
    let tree = fetch("tree");
    assert_eq!(tree["goals"][0]["phase"], "active");
    assert!(!tree.to_string().contains("private"));
    assert_eq!(fetch("goals/1")["plan"], "private plan 33");
    for part in ["messages", "history"] {
        let first = fetch(&format!("goals/1/{part}/0"));
        let rows = first["items"].as_array().unwrap();
        assert_eq!(rows.len(), 30);
        let cursor = first["before"].as_i64().unwrap();
        let second = fetch(&format!("goals/1/{part}/{cursor}"));
        assert!(second["items"][0]["id"].as_i64().unwrap() < cursor);
        assert!(second["before"].is_null());
    }
    let link = p.run(&["track", "--target", "1", "--no-open"]);
    assert!(link.ends_with("?project=1&goal=1\n"));
    p.run(&["serve", "restart"]);
    tracker.http("GET", "/projects/1/goals/1", "", 200);
    assert_eq!(fetch("tree"), tree);
}
