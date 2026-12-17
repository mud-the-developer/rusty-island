//! The Paseo daemon's WebSocket messages, as far as the companion needs them (protocol version 1, Paseo 0.19).
//! Every message is a JSON text frame; the daemon wraps its session messages as `{"type":"session","message":{...}}`.
//! The client says `hello` first; with a daemon password it goes in the hello's `auth`.
//! The companion asks for no event-subscription capabilities, so the daemon pushes permission requests and attention
//! events for every agent (its "legacy" delivery).

use serde_json::{Value, json};

/// An agent as the companion shows it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Agent {
    pub id: String,
    /// The agent's title, else its folder's name, else its provider ("claude").
    pub title: String,
    pub status: Status,
    pub pending: Vec<Permission>,
    pub last_error: Option<String>,
    /// "claude", "codex"...
    pub provider: String,
    pub model: String,
    /// The project (workspace group) it works in: a stable key and the name Paseo shows; empty when the message
    /// did not say (an update without its project keeps the one it had).
    pub project_key: String,
    pub project: String,
    /// The last part of its working folder: the group when there is no project.
    pub folder: String,
    /// The worktree or workspace inside the project, and the git branch, when there are.
    pub workspace: String,
    pub branch: String,
    /// When it last changed (Unix seconds).
    pub updated: Option<i64>,
    /// Archived, internal or background: not on the dashboard and never a notification.
    pub hidden: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Status {
    Initializing,
    #[default]
    Idle,
    Running,
    Error,
    Closed,
}

impl Status {
    fn of(s: &str) -> Self {
        match s {
            "initializing" => Self::Initializing,
            "running" => Self::Running,
            "error" => Self::Error,
            "closed" => Self::Closed,
            _ => Self::Idle,
        }
    }

    /// Working on something right now.
    #[must_use]
    pub fn busy(self) -> bool {
        matches!(self, Self::Initializing | Self::Running)
    }
}

/// A permission an agent waits for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Permission {
    pub id: String,
    /// The tool ("Bash", "Edit"), or the kind of request ("plan", "question").
    pub tool: String,
    /// What it wants to do ("Run npm test"); may be empty.
    pub title: String,
    pub detail: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Attention {
    Finished,
    Error,
    Permission,
}

/// A message from the daemon.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Incoming {
    /// The hello was accepted.
    ServerInfo {
        version: String,
    },
    /// The hello was refused ("password_required", "incorrect_password", "incompatible_protocol"); the daemon closes next.
    Rejected {
        reason: String,
    },
    /// The answer to the agent list request.
    Agents(Vec<Agent>),
    Upsert(Agent),
    Removed(String),
    PermissionRequest {
        agent: String,
        permission: Permission,
    },
    PermissionResolved {
        agent: String,
        request: String,
    },
    AttentionRequired {
        agent: String,
        reason: Attention,
    },
    /// Anything else (pong, timeline events of other kinds).
    Other,
}

/// Whether `text` could be anything but an `agent_stream` frame without a turn's end: those carry every token of every
/// running agent, so they are dropped before parsing.
#[must_use]
pub fn worth_parsing(text: &str) -> bool {
    !text.contains("\"agent_stream\"")
}

/// Parses one frame. Unknown or malformed frames are `Other`.
#[must_use]
pub fn parse(text: &str) -> Incoming {
    let Ok(v) = serde_json::from_str::<Value>(text) else { return Incoming::Other };
    let s = |v: &Value, k: &str| v.get(k).and_then(Value::as_str).unwrap_or_default().to_string();
    match v.get("type").and_then(Value::as_str) {
        Some("hello.rejected") => return Incoming::Rejected { reason: s(&v, "reason") },
        Some("session") => {}
        _ => return Incoming::Other,
    }
    let Some(m) = v.get("message") else { return Incoming::Other };
    let p = m.get("payload").unwrap_or(&Value::Null);
    match m.get("type").and_then(Value::as_str).unwrap_or_default() {
        "status" if p.get("status").and_then(Value::as_str) == Some("server_info") => Incoming::ServerInfo { version: s(p, "version") },
        "fetch_agents_response" => Incoming::Agents(
            p.get("entries").and_then(Value::as_array).map(|e| e.iter().filter_map(|e| agent(e.get("agent")?, e.get("project"))).collect()).unwrap_or_default(),
        ),
        "agent_update" => match p.get("kind").and_then(Value::as_str) {
            Some("upsert") => p.get("agent").and_then(|a| agent(a, p.get("project"))).map_or(Incoming::Other, Incoming::Upsert),
            Some("remove") => Incoming::Removed(s(p, "agentId")),
            _ => Incoming::Other,
        },
        "agent_permission_request" => match p.get("request").and_then(permission) {
            Some(permission) => Incoming::PermissionRequest { agent: s(p, "agentId"), permission },
            None => Incoming::Other,
        },
        "agent_permission_resolved" => Incoming::PermissionResolved { agent: s(p, "agentId"), request: s(p, "requestId") },
        "agent_attention_required" => {
            let reason = match p.get("reason").and_then(Value::as_str) {
                Some("finished") => Attention::Finished,
                Some("error") => Attention::Error,
                Some("permission") => Attention::Permission,
                _ => return Incoming::Other,
            };
            Incoming::AttentionRequired { agent: s(p, "agentId"), reason }
        }
        _ => Incoming::Other,
    }
}

fn text_of(v: Option<&Value>) -> String {
    match v {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Object(o)) => o.get("message").and_then(Value::as_str).unwrap_or_default().to_string(),
        _ => String::new(),
    }
}

/// Parses an RFC 3339 UTC time ("2026-12-07T09:12:44.123Z", or with an offset) into Unix seconds.
#[must_use]
pub fn unix_secs(t: &str) -> Option<i64> {
    let b = t.as_bytes();
    let num = |r: std::ops::Range<usize>| t.get(r)?.parse::<i64>().ok();
    if b.len() < 19 || b[4] != b'-' || b[10] != b'T' {
        return None;
    }
    let (y, mo, d, h, mi, s) = (num(0..4)?, num(5..7)?, num(8..10)?, num(11..13)?, num(14..16)?, num(17..19)?);
    // days from the civil date (Howard Hinnant's algorithm)
    let y2 = if mo <= 2 { y - 1 } else { y };
    let era = y2.div_euclid(400);
    let yoe = y2 - era * 400;
    let doy = (153 * (mo + if mo > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    let mut secs = days * 86_400 + h * 3600 + mi * 60 + s;
    // a "+09:00" style offset after the seconds (and fraction)
    let rest = &t[19..];
    let rest = rest.trim_start_matches(|c: char| c == '.' || c.is_ascii_digit());
    if let Some(sign) = rest.chars().next().filter(|c| *c == '+' || *c == '-')
        && rest.len() >= 6
    {
        let off = rest.get(1..3)?.parse::<i64>().ok()? * 3600 + rest.get(4..6)?.parse::<i64>().ok()? * 60;
        secs -= if sign == '+' { off } else { -off };
    }
    Some(secs)
}

fn agent(a: &Value, project: Option<&Value>) -> Option<Agent> {
    let id = a.get("id")?.as_str()?.to_string();
    let folder = a.get("cwd").and_then(Value::as_str).and_then(|c| c.trim_end_matches(['/', '\\']).rsplit(['/', '\\']).next()).unwrap_or_default();
    let title = [
        short_title(a.get("title").and_then(Value::as_str).unwrap_or_default()),
        folder.into(),
        a.get("provider").and_then(Value::as_str).unwrap_or_default().into(),
    ]
    .into_iter()
    .map(|t| t.trim().to_string())
    .find(|t| !t.is_empty())
    .unwrap_or_else(|| "agent".into());
    let status = Status::of(a.get("status").and_then(Value::as_str).unwrap_or_default());
    let pending = a.get("pendingPermissions").and_then(Value::as_array).map(|p| p.iter().filter_map(permission).collect()).unwrap_or_default();
    let last_error = Some(text_of(a.get("lastError"))).filter(|e| !e.is_empty());
    let str_of = |v: Option<&Value>, k: &str| v.and_then(|v| v.get(k)).and_then(Value::as_str).unwrap_or_default().trim().to_string();
    let flag = |k: &str| a.get(k).and_then(Value::as_bool).unwrap_or(false);
    let archived = a.get("archivedAt").is_some_and(|v| !v.is_null());
    let project_v = project.filter(|p| !p.is_null());
    let checkout = project_v.and_then(|p| p.get("checkout"));
    Some(Agent {
        id,
        title,
        status,
        pending,
        last_error,
        provider: str_of(Some(a), "provider"),
        model: str_of(Some(a), "model"),
        project_key: str_of(project_v, "projectKey"),
        project: str_of(project_v, "projectName"),
        folder: folder.to_string(),
        workspace: str_of(project_v, "workspaceName"),
        branch: str_of(checkout, "currentBranch"),
        updated: a.get("updatedAt").and_then(Value::as_str).and_then(unix_secs),
        hidden: archived || flag("internal") || flag("background"),
    })
}

/// A session's title for a line of text. Paseo titles a session with its first prompt, so this drops what reads as
/// noise there: leading slash commands (`/skill:name`), Markdown links and code ticks, line breaks and runs of spaces.
#[must_use]
pub fn short_title(t: &str) -> String {
    let mut out = String::with_capacity(t.len());
    let mut rest = t;
    // [text](url) -> text
    while let Some(open) = rest.find('[') {
        let after = &rest[open + 1..];
        // a link cut off by the title's length ("[text](resea") ends the title at its text
        match after.find("](").map(|close| (close, after[close + 2..].find(')').map_or(after.len() - 1, |end| close + 2 + end))) {
            Some((close, end)) => {
                out.push_str(&rest[..open]);
                out.push_str(&after[..close]);
                rest = &after[(end + 1).min(after.len())..];
            }
            None => {
                out.push_str(&rest[..=open]);
                rest = after;
            }
        }
    }
    out.push_str(rest);
    let words: Vec<&str> = out.split_whitespace().collect();
    let start = words.iter().position(|w| !w.starts_with('/') || w.len() < 2).unwrap_or(words.len());
    let s = words[start..].join(" ").replace('`', "");
    if s.is_empty() { words.join(" ") } else { s }
}

/// A model id for a line of text: `anthropic/claude-opus-5-5` -> `opus 5.5`, `openai-codex/gpt-6.2-astra` -> `gpt-6.2-astra`.
#[must_use]
pub fn short_model(m: &str) -> String {
    let m = m.rsplit('/').next().unwrap_or(m);
    let m = m.strip_prefix("claude-").unwrap_or(m);
    let parts: Vec<&str> = m.split('-').collect();
    let digits = |p: &str| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit());
    match parts.as_slice() {
        [name @ .., major, minor] if !name.is_empty() && digits(major) && digits(minor) => format!("{} {major}.{minor}", name.join("-")),
        _ => m.to_string(),
    }
}

fn permission(r: &Value) -> Option<Permission> {
    let id = r.get("id")?.as_str()?.to_string();
    let s = |k: &str| r.get(k).and_then(Value::as_str).unwrap_or_default().trim().to_string();
    let tool = Some(s("name")).filter(|n| !n.is_empty()).unwrap_or_else(|| s("kind"));
    Some(Permission { id, tool, title: s("title"), detail: s("description") })
}

/// The daemon shows a client without `all_providers` only the first providers (claude, codex, opencode), and sends every
/// agent's streamed output to one without `selective_agent_timeline`: the companion wants all sessions, no streams.
const CAPABILITIES: [&str; 2] = ["all_providers", "selective_agent_timeline"];

/// The first frame: who we are, and the daemon password when there is one.
#[must_use]
pub fn hello(client_id: &str, password: Option<&str>, version: &str) -> String {
    let mut h = json!({ "type": "hello", "clientId": client_id, "clientType": "cli", "protocolVersion": 1, "appVersion": version, "capabilities": {} });
    for c in CAPABILITIES {
        h["capabilities"][c] = json!(true);
    }
    if let Some(pw) = password {
        h["auth"] = json!({ "kind": "password", "password": pw });
    }
    h.to_string()
}

/// Lists the agents and subscribes to their updates.
#[must_use]
pub fn fetch_agents(request_id: &str) -> String {
    json!({ "type": "session", "message": { "type": "fetch_agents_request", "requestId": request_id, "subscribe": {}, "page": { "limit": 200 } } }).to_string()
}

/// Allows or denies a permission request.
#[must_use]
pub fn answer(agent: &str, request: &str, allow: bool) -> String {
    let response = if allow { json!({ "behavior": "allow" }) } else { json!({ "behavior": "deny" }) };
    json!({ "type": "session", "message": { "type": "agent_permission_response", "agentId": agent, "requestId": request, "response": response } }).to_string()
}

/// A keep-alive the daemon answers with a pong.
#[must_use]
pub fn ping() -> String {
    json!({ "type": "ping" }).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn titles_and_models_read_cleanly() {
        assert_eq!(short_title("/skill:pi-omp-workbench  이제 gpt\n구독"), "이제 gpt 구독");
        assert_eq!(short_title("같은 체크아웃 `~/repo/demo`에서 [설계 README](docs/x.md) 봐줘"), "같은 체크아웃 ~/repo/demo에서 설계 README 봐줘");
        assert_eq!(short_title("/compact"), "/compact", "a lone command stays");
        assert_eq!(short_title("a [b c"), "a [b c");
        assert_eq!(short_title("봐줘 [연구 README](resea"), "봐줘 연구 README");
        assert_eq!(short_model("anthropic/claude-opus-5-5"), "opus 5.5");
        assert_eq!(short_model("claude-sonnet-5-5"), "sonnet 5.5");
        assert_eq!(short_model("openai-codex/gpt-6.2-astra"), "gpt-6.2-astra");
        assert_eq!(short_model(""), "");
    }

    #[test]
    fn the_hello_carries_the_password_only_when_there_is_one() {
        let h: Value = serde_json::from_str(&hello("c1", Some("pw"), "0.1")).unwrap();
        assert_eq!(h["auth"]["password"], "pw");
        // without these the daemon hides newer providers' sessions and streams every agent's output to us
        assert_eq!(h["capabilities"]["all_providers"], true);
        assert_eq!(h["capabilities"]["selective_agent_timeline"], true);
        assert_eq!(h["protocolVersion"], 1);
        let h: Value = serde_json::from_str(&hello("c1", None, "0.1")).unwrap();
        assert!(h.get("auth").is_none());
    }

    #[test]
    fn a_refused_hello_says_why() {
        let m = r#"{"type":"hello.rejected","reason":"password_required","accepts":["password"],"message":"Password required"}"#;
        assert_eq!(parse(m), Incoming::Rejected { reason: "password_required".into() });
    }

    #[test]
    fn the_agent_list_reads_titles_status_and_pending_permissions() {
        let m = r#"{"type":"session","message":{"type":"fetch_agents_response","payload":{"requestId":"r1","entries":[
            {"agent":{"id":"a1","title":null,"cwd":"/home/user/repo/rusty-island/","provider":"claude","status":"running",
              "pendingPermissions":[{"id":"p1","provider":"claude","name":"Bash","kind":"tool","title":"Run npm test"}]},"project":{}},
            {"agent":{"id":"a2","title":"Fix bug","provider":"codex","status":"idle","lastError":{"message":"boom"}}}]}}}"#;
        let Incoming::Agents(a) = parse(m) else { panic!("agents") };
        assert_eq!(a[0].title, "rusty-island");
        assert_eq!(a[0].status, Status::Running);
        assert_eq!(a[0].pending[0], Permission { id: "p1".into(), tool: "Bash".into(), title: "Run npm test".into(), detail: String::new() });
        assert_eq!(a[1].title, "Fix bug");
        assert_eq!(a[1].last_error.as_deref(), Some("boom"));
    }

    #[test]
    fn updates_permissions_and_attention_are_read() {
        let up = r#"{"type":"session","message":{"type":"agent_update","payload":{"kind":"upsert","agent":{"id":"a1","title":"T","status":"idle"}}}}"#;
        assert!(matches!(parse(up), Incoming::Upsert(a) if a.status == Status::Idle));
        let rm = r#"{"type":"session","message":{"type":"agent_update","payload":{"kind":"remove","agentId":"a1"}}}"#;
        assert_eq!(parse(rm), Incoming::Removed("a1".into()));
        let pr = r#"{"type":"session","message":{"type":"agent_permission_request","payload":{"agentId":"a1","request":{"id":"p2","kind":"plan","description":"Ship it"}}}}"#;
        assert!(
            matches!(parse(pr), Incoming::PermissionRequest { agent, permission } if agent == "a1" && permission.tool == "plan" && permission.detail == "Ship it")
        );
        let at = r#"{"type":"session","message":{"type":"agent_attention_required","payload":{"agentId":"a1","reason":"error","timestamp":"x","shouldNotify":true}}}"#;
        assert_eq!(parse(at), Incoming::AttentionRequired { agent: "a1".into(), reason: Attention::Error });
        assert_eq!(parse("not json"), Incoming::Other);
        assert!(!worth_parsing(r#"{"type":"session","message":{"type":"agent_stream","payload":{}}}"#));
    }

    #[test]
    fn the_project_and_the_time_come_along() {
        let m = r#"{"type":"session","message":{"type":"fetch_agents_response","payload":{"entries":[
            {"agent":{"id":"a1","title":"T","cwd":"/r/x","provider":"claude","model":"opus","status":"idle","updatedAt":"2026-12-07T09:00:00.500Z"},
             "project":{"projectKey":"k1","projectName":"rusty-island","workspaceName":"notch","checkout":{"cwd":"/r/x","isGit":true,"currentBranch":"main"}}},
            {"agent":{"id":"a2","title":"B","cwd":"/r/y","provider":"codex","status":"idle","background":true}}]}}}"#;
        let Incoming::Agents(a) = parse(m) else { panic!("agents") };
        assert_eq!((a[0].project.as_str(), a[0].workspace.as_str(), a[0].branch.as_str(), a[0].model.as_str()), ("rusty-island", "notch", "main", "opus"));
        assert_eq!(a[0].updated, Some(1_796_634_000));
        assert!(!a[0].hidden && a[1].hidden);
        assert_eq!((a[1].project.as_str(), a[1].folder.as_str()), ("", "y"), "no project: the folder stands in later");
        assert_eq!(unix_secs("2026-12-07T18:00:00+09:00"), Some(1_796_634_000));
        assert_eq!(unix_secs("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(unix_secs("nonsense"), None);
    }

    #[test]
    fn answers_name_the_agent_and_the_request() {
        let a: Value = serde_json::from_str(&answer("a1", "p1", false)).unwrap();
        assert_eq!(a["message"]["type"], "agent_permission_response");
        assert_eq!(a["message"]["requestId"], "p1");
        assert_eq!(a["message"]["response"]["behavior"], "deny");
    }
}
