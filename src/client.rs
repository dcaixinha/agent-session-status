use std::collections::BTreeSet;

use anyhow::{Result, bail};
use serde::Deserialize;

use crate::model::{Client, Provider, State, client_key, normalize_endpoint};

const MAX_SESSIONS: usize = 512;

/// What a client process (such as an OpenCode 2 TUI) currently shows.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ClientReport {
    #[serde(default)]
    pub active: Option<String>,
    #[serde(default)]
    pub sessions: Vec<String>,
    /// The server the client is connected to, when not the default one.
    #[serde(default)]
    pub server: Option<String>,
}

impl ClientReport {
    fn validate(&self) -> Result<()> {
        if self.sessions.len() > MAX_SESSIONS {
            bail!("a client can report at most {MAX_SESSIONS} sessions");
        }
        if self
            .active
            .iter()
            .chain(&self.sessions)
            .any(|id| id.trim().is_empty())
        {
            bail!("client session IDs must be nonblank");
        }
        Ok(())
    }
}

/// Records the client identified by `pid` and its process start, or removes it
/// when it reports neither sessions nor a server (its exit report). Returns the
/// recorded client.
pub fn apply_client(
    state: &mut State,
    provider: Provider,
    (pid, process_start): (u32, u64),
    report: ClientReport,
    now: u64,
) -> Result<Option<Client>> {
    report.validate()?;
    let server = report
        .server
        .as_deref()
        .map(normalize_endpoint)
        .transpose()
        .map_err(anyhow::Error::msg)?;
    let mut sessions: BTreeSet<String> = report.sessions.into_iter().collect();
    sessions.extend(report.active.clone());
    let client = Client {
        provider,
        pid,
        process_start,
        active: report.active,
        sessions,
        updated_at: now,
        server,
    };
    let key = client_key(provider, pid);
    if client.sessions.is_empty() && client.server.is_none() {
        state.clients.remove(&key);
        return Ok(None);
    }
    state.clients.insert(key, client.clone());
    Ok(Some(client))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn report(json: &str) -> ClientReport {
        serde_json::from_str(json).unwrap()
    }

    #[test]
    fn records_shown_sessions_including_the_active_one() {
        let mut state = State::default();
        apply_client(
            &mut state,
            Provider::OpenCode,
            (10, 20),
            report(r#"{"active":"ses_b","sessions":["ses_a"]}"#),
            5,
        )
        .unwrap();
        let client = &state.clients["opencode:10"];
        assert_eq!(client.process_start, 20);
        assert_eq!(client.active.as_deref(), Some("ses_b"));
        assert_eq!(
            client
                .sessions
                .iter()
                .map(String::as_str)
                .collect::<Vec<_>>(),
            ["ses_a", "ses_b"]
        );

        apply_client(&mut state, Provider::OpenCode, (10, 20), report("{}"), 6).unwrap();
        assert!(state.clients.is_empty());
    }

    #[test]
    fn records_the_connected_server_normalized() {
        let mut state = State::default();
        apply_client(
            &mut state,
            Provider::OpenCode,
            (10, 20),
            report(r#"{"active":"ses_a","server":"http://127.0.0.1:24589/"}"#),
            5,
        )
        .unwrap();
        assert_eq!(
            state.clients["opencode:10"].server.as_deref(),
            Some("http://127.0.0.1:24589")
        );
        assert!(
            apply_client(
                &mut state,
                Provider::OpenCode,
                (11, 20),
                report(r#"{"active":"ses_a","server":"not a url"}"#),
                5,
            )
            .is_err()
        );
        assert!(!state.clients.contains_key("opencode:11"));

        // A client on its home screen still ties its server to the bar; only
        // the exit report (no sessions, no server) removes it.
        let home = apply_client(
            &mut state,
            Provider::OpenCode,
            (10, 20),
            report(r#"{"active":null,"sessions":[],"server":"http://127.0.0.1:24589"}"#),
            6,
        )
        .unwrap();
        assert!(home.is_some_and(|client| client.sessions.is_empty()));
        assert!(state.clients.contains_key("opencode:10"));
        let exit = apply_client(&mut state, Provider::OpenCode, (10, 20), report("{}"), 7);
        assert!(exit.unwrap().is_none());
        assert!(state.clients.is_empty());
    }

    #[test]
    fn rejects_invalid_reports_without_mutating_state() {
        let mut state = State::default();
        assert!(serde_json::from_str::<ClientReport>(r#"{"pid":1}"#).is_err());
        assert!(
            apply_client(
                &mut state,
                Provider::OpenCode,
                (10, 20),
                report(r#"{"sessions":[" "]}"#),
                5,
            )
            .is_err()
        );
        let many = format!(
            r#"{{"sessions":[{}]}}"#,
            (0..=MAX_SESSIONS)
                .map(|index| format!(r#""ses_{index}""#))
                .collect::<Vec<_>>()
                .join(",")
        );
        assert!(apply_client(&mut state, Provider::OpenCode, (10, 20), report(&many), 5).is_err());
        assert!(state.clients.is_empty());
    }
}
