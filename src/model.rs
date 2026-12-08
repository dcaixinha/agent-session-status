use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Provider {
    OpenCode,
    Claude,
    Codex,
}

impl Provider {
    pub fn label(self) -> &'static str {
        match self {
            Self::OpenCode => "OC",
            Self::Claude => "Claude",
            Self::Codex => "Codex",
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Self::OpenCode => "opencode",
            Self::Claude => "claude",
            Self::Codex => "codex",
        }
    }
}

impl fmt::Display for Provider {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.key())
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    Idle,
    Working,
    Waiting,
}

impl Status {
    pub fn priority(self) -> u8 {
        match self {
            Self::Idle => 0,
            Self::Working => 1,
            Self::Waiting => 2,
        }
    }
}

impl fmt::Display for Status {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Idle => f.write_str("idle"),
            Self::Working => f.write_str("working"),
            Self::Waiting => f.write_str("waiting"),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum SessionKind {
    #[default]
    Main,
    Agent,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct Session {
    pub provider: Provider,
    pub id: String,
    #[serde(default = "local_source")]
    pub source: String,
    #[serde(default = "local_source")]
    pub source_instance_id: String,
    #[serde(default)]
    pub source_label: Option<String>,
    #[serde(default)]
    pub expires_at: Option<u64>,
    pub root_id: String,
    pub cwd: String,
    pub kind: SessionKind,
    pub status: Status,
    #[serde(default)]
    pub pending: BTreeSet<String>,
    pub pid: Option<u32>,
    pub process_start: Option<u64>,
    pub updated_at: u64,
    /// For imported sessions: a local URL where the session's server can be
    /// reached, so a local client connected to it can show the session.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub endpoint: Option<String>,
}

impl Session {
    pub fn effective_status(&self) -> Status {
        if self.pending.is_empty() {
            self.status
        } else {
            Status::Waiting
        }
    }

    pub fn is_remote(&self) -> bool {
        self.expires_at.is_some() || self.source != "local" || self.source_instance_id != "local"
    }
}

/// Checks a server URL shared by snapshots and clients, and normalizes it so
/// the two can be compared: `http(s)://` only, no whitespace, no trailing `/`.
pub fn normalize_endpoint(value: &str) -> Result<String, String> {
    let trimmed = value.trim().trim_end_matches('/');
    let has_host = ["http://", "https://"]
        .iter()
        .any(|scheme| trimmed.len() > scheme.len() && trimmed.starts_with(scheme));
    if !has_host
        || trimmed.len() > 2048
        || trimmed.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return Err(format!("invalid server URL {value:?}"));
    }
    Ok(trimmed.to_owned())
}

/// A local client process (such as an OpenCode 2 TUI) showing sessions that
/// run in another process. Its PID locates and focuses those sessions.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct Client {
    pub provider: Provider,
    pub pid: u32,
    pub process_start: u64,
    #[serde(default)]
    pub active: Option<String>,
    #[serde(default)]
    pub sessions: BTreeSet<String>,
    pub updated_at: u64,
    /// The server the client is connected to, when it is not the default one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub server: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
pub struct State {
    #[serde(default)]
    pub sessions: BTreeMap<String, Session>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub clients: BTreeMap<String, Client>,
}

impl State {
    /// The client best placed to show a session: one with it in front, then
    /// the most recently updated one showing it, then the same for its root.
    /// Imported sessions are matched by endpoint instead: their IDs belong to
    /// the producer, while a client knows which server it is connected to.
    pub fn viewer(&self, session: &Session) -> Option<&Client> {
        if session.is_remote() {
            let endpoint = session.endpoint.as_deref()?;
            return self
                .clients
                .values()
                .filter(|client| client.provider == session.provider)
                .filter(|client| client.server.as_deref() == Some(endpoint))
                .max_by_key(|client| (client.updated_at, client.pid));
        }
        [session.id.as_str(), session.root_id.as_str()]
            .into_iter()
            .find_map(|id| {
                self.clients
                    .values()
                    .filter(|client| client.provider == session.provider)
                    .filter(|client| client.sessions.contains(id))
                    .max_by_key(|client| {
                        (
                            client.active.as_deref() == Some(id),
                            client.updated_at,
                            client.pid,
                        )
                    })
            })
    }

    /// Whether a session appears in bar output: main sessions while open and
    /// subagents while active. A local OpenCode session lives in a shared
    /// server that outlives its terminals, so it counts as open only while a
    /// client shows it, or while it is working or waiting.
    pub fn is_visible(&self, session: &Session) -> bool {
        if session.effective_status() != Status::Idle {
            return true;
        }
        session.kind == SessionKind::Main
            && (session.provider != Provider::OpenCode
                || session.is_remote()
                || self.viewer(session).is_some())
    }

    /// The process whose window shows a session: its viewing client when
    /// known, otherwise the session's own process.
    pub fn display_pid(&self, session: &Session) -> Option<u32> {
        self.viewer(session)
            .map(|client| client.pid)
            .or(session.pid)
    }
}

pub fn session_key(provider: Provider, id: &str) -> String {
    format!("{}:{id}", provider.key())
}

pub fn client_key(provider: Provider, pid: u32) -> String {
    format!("{}:{pid}", provider.key())
}

pub fn remote_session_key(source: &str, instance_id: &str, provider: Provider, id: &str) -> String {
    format!(
        "remote:{}:{source}:{}:{instance_id}:{}:{}:{id}",
        source.len(),
        instance_id.len(),
        provider.key(),
        id.len()
    )
}

fn local_source() -> String {
    "local".to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_sessions_deserialize_with_local_source_defaults() {
        let state: State = serde_json::from_str(
            r#"{"sessions":{"claude:one":{"provider":"claude","id":"one","root_id":"one","cwd":"/tmp","kind":"main","status":"idle","pid":null,"process_start":null,"updated_at":1}}}"#,
        )
        .unwrap();
        let session = &state.sessions["claude:one"];

        assert_eq!(session.source, "local");
        assert_eq!(session.source_instance_id, "local");
        assert_eq!(session.source_label, None);
        assert_eq!(session.expires_at, None);
    }

    fn session(id: &str, root: &str, pid: Option<u32>) -> Session {
        Session {
            provider: Provider::OpenCode,
            id: id.into(),
            source: "local".into(),
            source_instance_id: "local".into(),
            source_label: None,
            expires_at: None,
            root_id: root.into(),
            cwd: "/tmp".into(),
            kind: SessionKind::Main,
            status: Status::Idle,
            pending: BTreeSet::new(),
            pid,
            process_start: None,
            updated_at: 1,
            endpoint: None,
        }
    }

    fn client(pid: u32, active: Option<&str>, sessions: &[&str], updated_at: u64) -> Client {
        Client {
            provider: Provider::OpenCode,
            pid,
            process_start: 1,
            active: active.map(Into::into),
            sessions: sessions.iter().map(|id| (*id).to_owned()).collect(),
            updated_at,
            server: None,
        }
    }

    #[test]
    fn viewer_prefers_front_tab_then_recency_then_root() {
        let mut state = State::default();
        let main = session("main", "main", Some(9));
        let child = session("child", "main", Some(9));
        let other = session("other", "other", Some(9));
        assert_eq!(state.display_pid(&main), Some(9));

        state
            .clients
            .insert("opencode:1".into(), client(1, Some("main"), &["main"], 1));
        state
            .clients
            .insert("opencode:2".into(), client(2, Some("x"), &["main", "x"], 5));
        assert_eq!(state.display_pid(&main), Some(1));
        assert_eq!(state.display_pid(&child), Some(1));
        assert_eq!(state.display_pid(&other), Some(9));

        state.clients.get_mut("opencode:1").unwrap().active = None;
        assert_eq!(state.display_pid(&main), Some(2));

        let mut claude = main.clone();
        claude.provider = Provider::Claude;
        assert_eq!(state.display_pid(&claude), Some(9));
    }

    #[test]
    fn endpoints_are_validated_and_normalized_for_comparison() {
        assert_eq!(
            normalize_endpoint(" http://127.0.0.1:24589/ ").unwrap(),
            "http://127.0.0.1:24589"
        );
        assert_eq!(
            normalize_endpoint("https://host/path").unwrap(),
            "https://host/path"
        );
        for invalid in [
            "",
            "http://",
            "127.0.0.1:24589",
            "ftp://host",
            "http://a b",
            "http://a\nb",
        ] {
            assert!(normalize_endpoint(invalid).is_err(), "{invalid:?}");
        }
    }

    #[test]
    fn remote_sessions_are_viewed_by_clients_of_their_endpoint() {
        let mut remote = session("opencode", "opencode", None);
        remote.source = "bos".into();
        remote.source_instance_id = "vm".into();
        remote.expires_at = Some(100);
        let mut state = State::default();
        let mut on_vm = client(1, Some("ses_x"), &["ses_x"], 1);
        on_vm.server = Some("http://127.0.0.1:24589".into());
        let mut newer_on_vm = client(2, None, &["ses_y"], 5);
        newer_on_vm.server = Some("http://127.0.0.1:24589".into());
        state.clients.insert("opencode:1".into(), on_vm);
        state.clients.insert(
            "opencode:3".into(),
            client(3, Some("opencode"), &["opencode"], 9),
        );
        assert_eq!(state.display_pid(&remote), None);

        remote.endpoint = Some("http://127.0.0.1:24589".into());
        assert_eq!(state.display_pid(&remote), Some(1));
        state.clients.insert("opencode:2".into(), newer_on_vm);
        assert_eq!(state.display_pid(&remote), Some(2));

        remote.endpoint = Some("http://127.0.0.1:24888".into());
        assert_eq!(state.display_pid(&remote), None);
    }

    #[test]
    fn idle_local_opencode_sessions_are_visible_only_while_a_client_shows_them() {
        let mut state = State::default();
        let closed = session("closed", "closed", Some(9));
        assert!(!state.is_visible(&closed));

        let mut working = closed.clone();
        working.status = Status::Working;
        assert!(state.is_visible(&working));
        let mut waiting = closed.clone();
        waiting.pending.insert("question:1".into());
        assert!(state.is_visible(&waiting));

        let mut claude = closed.clone();
        claude.provider = Provider::Claude;
        assert!(state.is_visible(&claude));
        let mut remote = closed.clone();
        remote.source = "relay".into();
        remote.expires_at = Some(100);
        assert!(state.is_visible(&remote));
        let mut idle_agent = claude.clone();
        idle_agent.kind = SessionKind::Agent;
        assert!(!state.is_visible(&idle_agent));

        state.clients.insert(
            "opencode:1".into(),
            client(1, Some("closed"), &["closed"], 1),
        );
        assert!(state.is_visible(&closed));
    }

    #[test]
    fn state_without_clients_keeps_its_serialized_shape() {
        let state = State::default();
        assert_eq!(serde_json::to_string(&state).unwrap(), r#"{"sessions":{}}"#);
    }

    #[test]
    fn remote_keys_isolate_delimiter_collisions_and_sources() {
        let first = remote_session_key("a:b", "c", Provider::Claude, "same");
        let delimiter_collision = remote_session_key("a", "b:c", Provider::Claude, "same");
        let other_source = remote_session_key("other", "c", Provider::Claude, "same");
        let other_provider = remote_session_key("a:b", "c", Provider::Codex, "same");

        assert_ne!(first, delimiter_collision);
        assert_ne!(first, other_source);
        assert_ne!(first, other_provider);
    }
}
