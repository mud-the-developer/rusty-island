//! The desktop companion's state: what Paseo's agents are doing, folded into one mood and the speech bubble.
//! Pure: the platform feeds it the daemon's messages and the clock, and draws [`Companion::mode`].

use crate::paseo::{Agent, Attention, Incoming, Permission};

/// What the companion shows, most urgent first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Mode {
    /// No connection to the daemon.
    Offline,
    Idle,
    /// At least one agent works.
    Working,
    /// An agent waits for a permission: the bubble has Allow / Deny.
    Ask,
    /// An agent finished (for a few seconds).
    Done,
    /// An agent's turn failed (for a few seconds).
    Error,
}

/// A finished or failed turn, shown until `until_ms`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Flash {
    pub mode: Mode,
    pub agent: String,
    pub text: String,
    pub until_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Companion {
    pub connected: bool,
    pub agents: Vec<Agent>,
    pub flash: Option<Flash>,
    /// Which pending permission the bubble shows, when there are several.
    pub ask_index: usize,
    /// Why the last connection failed, for the bubble ("password_required"); empty when connected.
    pub problem: String,
    done_ms: u64,
    error_ms: u64,
}

impl Default for Companion {
    fn default() -> Self {
        Self::new(3000, 4000)
    }
}

impl Companion {
    /// `done_ms` and `error_ms`: how long a finished or failed turn is shown.
    #[must_use]
    pub fn new(done_ms: u64, error_ms: u64) -> Self {
        Self { connected: false, agents: Vec::new(), flash: None, ask_index: 0, problem: String::new(), done_ms, error_ms }
    }

    /// The connection went up (true) or down.
    pub fn set_connected(&mut self, up: bool, problem: &str) {
        self.connected = up;
        self.problem = if up { String::new() } else { problem.to_string() };
        if !up {
            self.agents.clear();
            self.flash = None;
        }
    }

    pub fn apply(&mut self, m: Incoming, now_ms: u64) {
        match m {
            Incoming::ServerInfo { .. } => self.set_connected(true, ""),
            Incoming::Rejected { reason } => self.problem = reason,
            Incoming::Agents(a) => self.agents = a,
            Incoming::Upsert(mut a) => match self.agents.iter_mut().find(|x| x.id == a.id) {
                Some(x) => {
                    if a.project_key.is_empty() {
                        // an update without its project: it is still where it was
                        (a.project_key, a.project, a.workspace, a.branch) = (x.project_key.clone(), x.project.clone(), x.workspace.clone(), x.branch.clone());
                    }
                    *x = a;
                }
                None => self.agents.push(a),
            },
            Incoming::Removed(id) => self.agents.retain(|a| a.id != id),
            Incoming::PermissionRequest { agent, permission } => {
                if let Some(a) = self.agents.iter_mut().find(|a| a.id == agent)
                    && !a.pending.iter().any(|p| p.id == permission.id)
                {
                    a.pending.push(permission);
                }
            }
            Incoming::PermissionResolved { agent, request } => self.resolved(&agent, &request),
            Incoming::AttentionRequired { agent, reason } => {
                let Some(a) = self.agents.iter().find(|a| a.id == agent && !a.hidden) else { return };
                let (mode, text, ms) = match reason {
                    Attention::Finished => (Mode::Done, String::new(), self.done_ms),
                    Attention::Error => (Mode::Error, a.last_error.clone().unwrap_or_default(), self.error_ms),
                    Attention::Permission => return, // the permission request itself shows it
                };
                self.flash = Some(Flash { mode, agent: a.title.clone(), text, until_ms: now_ms + ms });
            }
            Incoming::Other => {}
        }
        self.clamp_ask();
    }

    /// A permission was answered (here or anywhere else).
    pub fn resolved(&mut self, agent: &str, request: &str) {
        if let Some(a) = self.agents.iter_mut().find(|a| a.id == agent) {
            a.pending.retain(|p| p.id != request);
        }
        self.clamp_ask();
    }

    fn clamp_ask(&mut self) {
        let n = self.asks().len();
        if self.ask_index >= n {
            self.ask_index = n.saturating_sub(1);
        }
    }

    /// Every pending permission, with its agent.
    #[must_use]
    pub fn asks(&self) -> Vec<(&Agent, &Permission)> {
        self.agents.iter().filter(|a| !a.hidden).flat_map(|a| a.pending.iter().map(move |p| (a, p))).collect()
    }

    /// The permission the bubble shows, and how many there are.
    #[must_use]
    pub fn current_ask(&self) -> Option<(&Agent, &Permission, usize, usize)> {
        let all = self.asks();
        let n = all.len();
        all.get(self.ask_index).map(|&(a, p)| (a, p, self.ask_index, n))
    }

    /// The bubble shows the next pending permission.
    pub fn next_ask(&mut self) {
        let n = self.asks().len();
        if n > 0 {
            self.ask_index = (self.ask_index + 1) % n;
        }
    }

    /// The flash still on screen at `now_ms`.
    #[must_use]
    pub fn flash_at(&self, now_ms: u64) -> Option<&Flash> {
        self.flash.as_ref().filter(|f| now_ms < f.until_ms)
    }

    /// The click on the companion: a finished or failed turn is put away.
    pub fn dismiss(&mut self) {
        self.flash = None;
    }

    #[must_use]
    pub fn mode(&self, now_ms: u64) -> Mode {
        if !self.connected {
            Mode::Offline
        } else if !self.asks().is_empty() {
            Mode::Ask
        } else if let Some(f) = self.flash_at(now_ms) {
            f.mode
        } else if self.working() > 0 {
            Mode::Working
        } else {
            Mode::Idle
        }
    }

    /// When the mode changes by itself (a flash ends), if it will.
    #[must_use]
    pub fn deadline(&self, now_ms: u64) -> Option<u64> {
        self.flash_at(now_ms).map(|f| f.until_ms)
    }

    /// How many agents are working.
    #[must_use]
    pub fn working(&self) -> usize {
        self.agents.iter().filter(|a| !a.hidden && a.status.busy()).count()
    }

    /// The bubble shows `agent`'s first pending permission (a click on its card).
    pub fn show_ask_of(&mut self, agent: &str) {
        if let Some(i) = self.asks().iter().position(|(a, _)| a.id == agent) {
            self.ask_index = i;
        }
    }

    /// The dashboard, as Paseo's own sidebar sorts it: what needs you, what failed, what works, what changed today,
    /// then the rest. Hidden agents are left out; inside a section the most recently changed come first.
    #[must_use]
    pub fn board(&self, now: i64) -> Vec<Section<'_>> {
        let mut sections: Vec<Section> = Vec::new();
        for a in self.agents.iter().filter(|a| !a.hidden) {
            let bucket = Bucket::of(a, now);
            match sections.iter_mut().find(|s| s.bucket == bucket) {
                Some(s) => s.agents.push(a),
                None => sections.push(Section { bucket, agents: vec![a] }),
            }
        }
        for s in &mut sections {
            s.agents.sort_by_key(|a| std::cmp::Reverse(a.updated.unwrap_or(0)));
        }
        sections.sort_by_key(|s| s.bucket);
        sections
    }
}

/// A dashboard section, most urgent first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Bucket {
    /// Waits for a permission.
    NeedsInput,
    Failed,
    Running,
    /// Done or idle, changed in the last day.
    Recent,
    /// Older than a day: folded away unless asked for.
    Older,
}

impl Bucket {
    /// How long a finished session stays in [`Bucket::Recent`].
    pub const RECENT_SECS: i64 = 86_400;

    #[must_use]
    pub fn of(a: &Agent, now: i64) -> Self {
        if !a.pending.is_empty() {
            Self::NeedsInput
        } else if a.status == crate::paseo::Status::Error {
            Self::Failed
        } else if a.status.busy() {
            Self::Running
        } else if a.updated.is_some_and(|t| now - t < Self::RECENT_SECS) {
            Self::Recent
        } else {
            Self::Older
        }
    }
}

/// One section of the dashboard.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Section<'a> {
    pub bucket: Bucket,
    pub agents: Vec<&'a Agent>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::paseo::Status;

    fn agent(id: &str, status: Status) -> Agent {
        Agent { id: id.into(), title: format!("agent {id}"), status, ..Agent::default() }
    }

    fn perm(id: &str) -> Permission {
        Permission { id: id.into(), tool: "Bash".into(), title: "Run tests".into(), detail: String::new() }
    }

    fn connected() -> Companion {
        let mut c = Companion::default();
        c.apply(Incoming::ServerInfo { version: "0.19.3".into() }, 0);
        c
    }

    #[test]
    fn offline_until_the_daemon_says_hello() {
        let mut c = Companion::default();
        assert_eq!(c.mode(0), Mode::Offline);
        c.apply(Incoming::Rejected { reason: "password_required".into() }, 0);
        assert_eq!((c.mode(0), c.problem.as_str()), (Mode::Offline, "password_required"));
        c.apply(Incoming::ServerInfo { version: "0.19.3".into() }, 0);
        assert_eq!(c.mode(0), Mode::Idle);
        assert!(c.problem.is_empty());
    }

    #[test]
    fn a_running_agent_makes_it_work() {
        let mut c = connected();
        c.apply(Incoming::Agents(vec![agent("a", Status::Idle), agent("b", Status::Running)]), 0);
        assert_eq!((c.mode(0), c.working()), (Mode::Working, 1));
        c.apply(Incoming::Upsert(agent("b", Status::Idle)), 0);
        assert_eq!(c.mode(0), Mode::Idle);
    }

    #[test]
    fn a_permission_wins_over_everything_until_it_is_answered() {
        let mut c = connected();
        c.apply(Incoming::Agents(vec![agent("a", Status::Running), agent("b", Status::Running)]), 0);
        c.apply(Incoming::PermissionRequest { agent: "a".into(), permission: perm("p1") }, 0);
        c.apply(Incoming::PermissionRequest { agent: "b".into(), permission: perm("p2") }, 0);
        c.apply(Incoming::PermissionRequest { agent: "b".into(), permission: perm("p2") }, 0); // sent twice
        assert_eq!(c.mode(0), Mode::Ask);
        assert_eq!(c.current_ask().map(|x| (x.1.id.as_str(), x.2, x.3)), Some(("p1", 0, 2)));
        c.next_ask();
        assert_eq!(c.current_ask().map(|x| x.1.id.as_str()), Some("p2"));
        c.apply(Incoming::PermissionResolved { agent: "b".into(), request: "p2".into() }, 0);
        assert_eq!(c.current_ask().map(|x| (x.1.id.as_str(), x.2)), Some(("p1", 0)), "the index follows the shorter list");
        c.resolved("a", "p1");
        assert_eq!(c.mode(0), Mode::Working);
    }

    #[test]
    fn finished_and_failed_turns_flash_for_a_while() {
        let mut c = connected();
        let mut a = agent("a", Status::Idle);
        a.last_error = Some("rate limited".into());
        c.apply(Incoming::Agents(vec![a]), 0);
        c.apply(Incoming::AttentionRequired { agent: "a".into(), reason: Attention::Finished }, 1000);
        assert_eq!((c.mode(1000), c.deadline(1000)), (Mode::Done, Some(4000)));
        assert_eq!(c.mode(4000), Mode::Idle);
        c.apply(Incoming::AttentionRequired { agent: "a".into(), reason: Attention::Error }, 5000);
        assert_eq!(c.mode(5000), Mode::Error);
        assert_eq!(c.flash_at(5000).map(|f| f.text.as_str()), Some("rate limited"));
        c.dismiss();
        assert_eq!(c.mode(5000), Mode::Idle);
    }

    #[test]
    fn the_dashboard_puts_what_needs_you_first_and_folds_old_sessions() {
        let mut c = connected();
        let mk = |id: &str, key: &str, status, updated| Agent {
            id: id.into(),
            title: id.into(),
            status,
            project_key: key.into(),
            project: format!("P{key}"),
            updated: Some(updated),
            ..Agent::default()
        };
        let mut hidden = mk("h", "1", Status::Running, 9);
        hidden.hidden = true;
        let day = Bucket::RECENT_SECS;
        let now = 10 * day;
        c.apply(
            Incoming::Agents(vec![
                mk("old", "1", Status::Closed, now - 3 * day),
                mk("a", "1", Status::Idle, now - 50),
                mk("b", "1", Status::Running, now - 10),
                mk("c", "2", Status::Idle, now - 70),
                mk("e", "2", Status::Error, now - 5),
                mk("r", "3", Status::Running, now - 1),
                hidden,
            ]),
            0,
        );
        c.apply(Incoming::PermissionRequest { agent: "c".into(), permission: perm("p") }, 0);
        let board: Vec<_> = c.board(now).iter().map(|s| (s.bucket, s.agents.iter().map(|a| a.id.as_str()).collect::<Vec<_>>())).collect();
        assert_eq!(
            board,
            vec![
                (Bucket::NeedsInput, vec!["c"]),
                (Bucket::Failed, vec!["e"]),
                (Bucket::Running, vec!["r", "b"]),
                (Bucket::Recent, vec!["a"]),
                (Bucket::Older, vec!["old"]),
            ]
        );
        // an update without a project keeps it
        c.apply(Incoming::Upsert(Agent { id: "a".into(), title: "a".into(), status: Status::Running, ..Agent::default() }), 0);
        assert_eq!(c.agents.iter().find(|a| a.id == "a").map(|a| a.project.as_str()), Some("P1"));
        assert_eq!(c.working(), 3, "the hidden one does not count");
    }

    #[test]
    fn losing_the_connection_forgets_the_agents() {
        let mut c = connected();
        c.apply(Incoming::Agents(vec![agent("a", Status::Running)]), 0);
        c.set_connected(false, "closed");
        assert_eq!((c.mode(0), c.agents.len()), (Mode::Offline, 0));
    }
}
