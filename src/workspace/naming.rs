//! Directory hints are human-readable. Database IDs alone establish identity.
fn segment(text: &str, max_bytes: usize, fallback: &str) -> String {
    let mut result = String::new();
    let mut separator = false;
    for ch in text.chars() {
        if !ch.is_alphanumeric() {
            separator = !result.is_empty();
            continue;
        }
        if result.len() + usize::from(separator) + ch.len_utf8() > max_bytes {
            break;
        }
        if separator {
            result.push('-');
            separator = false;
        }
        result.push(ch);
    }
    if result.is_empty() {
        fallback.to_owned()
    } else {
        result
    }
}

pub fn directory(goal: i64, role: &str, title: &str, sequence: i64) -> String {
    let role = segment(role.rsplit('/').next().unwrap_or_default(), 32, "agent");
    let title = segment(title, 72, "goal");
    format!("g{goal:03}-{role}-{title}-e{sequence:02}")
}

#[test]
fn semantic_names_are_bounded_and_path_safe() {
    assert_eq!(
        directory(3, "basic/engineer", "../同步 协议///实现", 1),
        "g003-engineer-同步-协议-实现-e01"
    );
    assert_eq!(directory(1000, "..", "...", 123), "g1000-agent-goal-e123");
    assert!(directory(1, "工程师", &"数据".repeat(200), 1).len() < 110);
}
