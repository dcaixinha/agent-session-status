use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail};
use serde::Deserialize;

use crate::model::{Provider, Session, State, session_key};
use crate::process::{ancestor_pids, process_name};
use crate::render::{is_remote, session_label, visible_sessions};
use crate::store::Store;
use crate::workspace::{SessionLocation, WorkspaceMap};

const EMACS_TIMEOUT: Duration = Duration::from_secs(3);

#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
pub struct Window {
    pub address: String,
    pub pid: u32,
    #[serde(default = "default_true")]
    pub mapped: bool,
    #[serde(default)]
    pub title: String,
}

const fn default_true() -> bool {
    true
}

/// The desktop operations focusing needs, so selection logic is testable.
pub trait Desktop {
    fn windows(&self) -> Result<Vec<Window>>;
    fn focus_window(&self, address: &str) -> Result<()>;
    /// Shows the Emacs buffer owning `shell_pid` and returns its frame name.
    fn emacs_show(&self, shell_pid: u32) -> Result<Option<String>>;
}

pub struct Hyprland;

impl Desktop for Hyprland {
    fn windows(&self) -> Result<Vec<Window>> {
        if std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE").is_none() {
            bail!("window focusing requires Hyprland");
        }
        let output = Command::new("hyprctl")
            .args(["-j", "clients"])
            .stderr(Stdio::null())
            .output()
            .context("failed to run hyprctl")?;
        if !output.status.success() {
            bail!("hyprctl clients exited with {}", output.status);
        }
        serde_json::from_slice(&output.stdout).context("failed to parse hyprctl clients")
    }

    fn focus_window(&self, address: &str) -> Result<()> {
        let mut replies = Vec::new();
        for dispatch in focus_dispatches(address)? {
            let output = Command::new("hyprctl")
                .args(&dispatch)
                .stderr(Stdio::null())
                .output()
                .context("failed to run hyprctl")?;
            let reply = String::from_utf8_lossy(&output.stdout).trim().to_owned();
            if output.status.success() && reply == "ok" {
                return Ok(());
            }
            replies.push(reply);
        }
        bail!(
            "hyprctl could not focus window {address}: {}",
            replies.join("; ")
        )
    }

    fn emacs_show(&self, shell_pid: u32) -> Result<Option<String>> {
        let mut child = Command::new("emacsclient")
            .args([
                "--alternate-editor=false",
                "--eval",
                &emacs_show_expression(shell_pid),
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .context("failed to run emacsclient")?;
        let started = Instant::now();
        // As for location queries, a slow client is left to finish rather
        // than killed, which would make Emacs log a broken connection.
        while child.try_wait()?.is_none() {
            if started.elapsed() >= EMACS_TIMEOUT {
                bail!("emacsclient timed out");
            }
            thread::sleep(Duration::from_millis(10));
        }
        let mut output = String::new();
        if let Some(mut stdout) = child.stdout.take() {
            stdout.read_to_string(&mut output)?;
        }
        let frame: String =
            serde_json::from_str(output.trim()).context("unexpected emacsclient reply")?;
        Ok((!frame.is_empty()).then_some(frame))
    }
}

/// `hyprctl` argument lists that focus a window: the Lua dispatcher syntax of
/// Hyprland 0.55 and later, then the classic dispatcher for older releases.
fn focus_dispatches(address: &str) -> Result<[Vec<String>; 2]> {
    if !address.starts_with("0x") || !address[2..].bytes().all(|byte| byte.is_ascii_hexdigit()) {
        bail!("invalid Hyprland window address {address}");
    }
    Ok([
        vec![
            "dispatch".into(),
            format!("hl.dsp.focus({{ window = \"address:{address}\" }})"),
        ],
        vec![
            "dispatch".into(),
            "focuswindow".into(),
            format!("address:{address}"),
        ],
    ])
}

/// Brings the window showing a local session to the front, after asking the
/// session's client (if any) to switch to it.
pub fn focus_session(
    store: &Store,
    state: &State,
    session: &Session,
    desktop: &dyn Desktop,
) -> Result<()> {
    let viewer = state.viewer(session);
    if is_remote(session) {
        // Imported session IDs belong to their producer, not to the client, so
        // the client keeps its current tab; only its window is focused.
        if viewer.is_none() {
            bail!("{} is not open locally", remote_name(session));
        }
    } else if let Some(client) = viewer {
        store
            .request_client_focus(client, &session.id)
            .context("failed to ask the client to show the session")?;
    }
    let pid = viewer
        .map(|client| client.pid)
        .or(session.pid)
        .ok_or_else(|| anyhow!("session {} has no local process", session.id))?;
    let windows = desktop.windows()?;
    let ancestors = ancestor_pids(pid);
    let window = select_window(
        &windows,
        &ancestors,
        |pid| process_name(pid).as_deref() == Some("emacs"),
        |shell_pid| desktop.emacs_show(shell_pid).ok().flatten(),
    )
    .ok_or_else(|| anyhow!("no window found for session {}", session.id))?;
    desktop.focus_window(&window.address)
}

/// Picks the window owned by the nearest ancestor that has one. Emacs owns
/// many frames, so it is asked to show the buffer and names the frame.
fn select_window<'a>(
    windows: &'a [Window],
    ancestors: &[u32],
    is_emacs: impl Fn(u32) -> bool,
    emacs_frame: impl Fn(u32) -> Option<String>,
) -> Option<&'a Window> {
    let (index, owned) = ancestors.iter().enumerate().find_map(|(index, pid)| {
        let owned: Vec<_> = windows
            .iter()
            .filter(|window| window.mapped && window.pid == *pid)
            .collect();
        (!owned.is_empty()).then_some((index, owned))
    })?;
    if is_emacs(ancestors[index])
        && let Some(shell_pid) = index.checked_sub(1).map(|index| ancestors[index])
        && let Some(frame) = emacs_frame(shell_pid)
        && let Some(window) = owned.iter().find(|window| window.title == frame)
    {
        return Some(window);
    }
    owned.first().copied()
}

fn emacs_show_expression(shell_pid: u32) -> String {
    format!(
        r#"(progn
  (require 'seq)
  (let* ((proc (seq-find (lambda (candidate) (equal (process-id candidate) {shell_pid}))
                         (process-list)))
         (buffer (and proc (process-buffer proc)))
         (window nil))
    (if (not (buffer-live-p buffer))
        ""
      (setq window (car (get-buffer-window-list buffer nil t)))
      (when (and (not window)
                 (fboundp 'persp-persps)
                 (fboundp 'persp-buffers)
                 (fboundp 'persp-switch)
                 (fboundp 'safe-persp-name))
        (let ((perspective (seq-find (lambda (candidate)
                                       (memq buffer (persp-buffers candidate)))
                                     (delq nil (persp-persps)))))
          (when perspective
            (persp-switch (safe-persp-name perspective))
            (setq window (car (get-buffer-window-list buffer nil t))))))
      (unless window
        (switch-to-buffer buffer)
        (setq window (selected-window)))
      (select-frame-set-input-focus (window-frame window))
      (select-window window)
      (frame-parameter (window-frame window) 'name))))"#
    )
}

fn remote_name(session: &Session) -> &str {
    session
        .source_label
        .as_deref()
        .filter(|label| !label.is_empty())
        .unwrap_or(&session.source_instance_id)
}

/// One picker row per visible session of `source` (local sessions when
/// omitted), unique by text.
pub fn pick_rows(
    state: &State,
    provider: Option<Provider>,
    source: Option<&str>,
    locations: &BTreeMap<u32, SessionLocation>,
) -> Vec<(String, Session)> {
    let mut rows: Vec<(String, Session)> = Vec::new();
    for session in visible_sessions(state) {
        let included = match source {
            Some(source) => session.source == source,
            None => !is_remote(session),
        };
        if !included || provider.is_some_and(|provider| session.provider != provider) {
            continue;
        }
        let mut text = if is_remote(session) {
            format!(
                "{} {} · {} · {}",
                session.provider.label(),
                remote_name(session),
                session_label(session),
                session.effective_status()
            )
        } else {
            format!(
                "{} {} · {}",
                session.provider.label(),
                session_label(session),
                session.effective_status()
            )
        };
        match state
            .display_pid(session)
            .and_then(|pid| locations.get(&pid))
        {
            Some(SessionLocation::Wayland(workspace)) => {
                text.push_str(&format!(" · workspace {workspace}"))
            }
            Some(SessionLocation::Emacs(perspective)) => {
                text.push_str(&format!(" · Emacs {perspective}"))
            }
            None if is_remote(session) && state.viewer(session).is_none() => {
                text.push_str(" · not open locally")
            }
            None => {}
        }
        if rows.iter().any(|(existing, _)| *existing == text) {
            text.push_str(&format!(" · {}", session.id));
        }
        rows.push((text, session.clone()));
    }
    rows
}

/// Focuses the only visible session, or the one chosen with the picker.
pub fn pick(
    store: &Store,
    provider: Option<Provider>,
    source: Option<&str>,
    resolve_emacs: bool,
    picker: &[String],
    desktop: &dyn Desktop,
) -> Result<()> {
    let state = store.load_and_prune()?;
    let pids: Vec<u32> = visible_sessions(&state)
        .into_iter()
        .filter_map(|session| state.display_pid(session))
        .collect();
    let locations = WorkspaceMap::detect().locations(pids, resolve_emacs);
    let rows = pick_rows(&state, provider, source, &locations);
    let session = match rows.as_slice() {
        [] => bail!("no {} sessions to focus", source.unwrap_or("local")),
        [(_, session)] => session.clone(),
        _ => {
            let Some(choice) = run_picker(picker, &rows)? else {
                return Ok(());
            };
            rows.into_iter()
                .find(|(text, _)| *text == choice)
                .map(|(_, session)| session)
                .ok_or_else(|| anyhow!("the picker returned an unknown row: {choice}"))?
        }
    };
    focus_session(store, &state, &session, desktop)
}

/// Runs a dmenu-style picker; `None` means it was dismissed.
fn run_picker(picker: &[String], rows: &[(String, Session)]) -> Result<Option<String>> {
    let Some((program, args)) = picker.split_first() else {
        bail!("focus.picker is empty");
    };
    let mut child = Command::new(program)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .with_context(|| format!("failed to run picker {program}"))?;
    if let Some(mut stdin) = child.stdin.take() {
        let input: String = rows.iter().map(|(text, _)| format!("{text}\n")).collect();
        stdin.write_all(input.as_bytes())?;
    }
    let output = child.wait_with_output()?;
    let choice = String::from_utf8_lossy(&output.stdout)
        .trim_end_matches(['\n', '\r'])
        .to_owned();
    Ok((!choice.is_empty()).then_some(choice))
}

/// Finds a session by `provider:id`, as used by notification actions.
pub fn session_by_key<'a>(state: &'a State, key: &str) -> Result<&'a Session> {
    let (provider, id) = key
        .split_once(':')
        .ok_or_else(|| anyhow!("invalid session key {key}"))?;
    let provider: Provider = serde_json::from_value(serde_json::Value::String(provider.into()))
        .map_err(|_| anyhow!("unknown provider in session key {key}"))?;
    state
        .sessions
        .get(&session_key(provider, id))
        .ok_or_else(|| anyhow!("session {key} is no longer tracked"))
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::collections::BTreeSet;

    use super::*;
    use crate::model::{Client, SessionKind, Status};

    fn window(address: &str, pid: u32, title: &str) -> Window {
        Window {
            address: address.into(),
            pid,
            mapped: true,
            title: title.into(),
        }
    }

    fn session(id: &str, pid: Option<u32>) -> Session {
        Session {
            provider: Provider::OpenCode,
            id: id.into(),
            source: "local".into(),
            source_instance_id: "local".into(),
            source_label: None,
            expires_at: None,
            root_id: id.into(),
            cwd: format!("/work/{id}"),
            kind: SessionKind::Main,
            status: Status::Idle,
            pending: BTreeSet::new(),
            pid,
            process_start: None,
            updated_at: 1,
            endpoint: None,
        }
    }

    #[test]
    fn nearest_window_owner_wins_and_emacs_names_its_frame() {
        let windows = [
            window("0xterm", 30, "OC | project"),
            window("0xemacs-a", 40, "other buffer"),
            window("0xemacs-b", 40, "project vterm"),
            window("0xhidden", 50, ""),
        ];
        let asked = RefCell::new(Vec::new());
        let emacs = |shell: u32| {
            asked.borrow_mut().push(shell);
            Some("project vterm".to_owned())
        };

        let terminal = select_window(&windows, &[10, 20, 30, 40], |pid| pid == 40, emacs);
        assert_eq!(terminal.unwrap().address, "0xterm");
        assert!(asked.borrow().is_empty());

        let in_emacs = select_window(&windows, &[11, 21, 40], |pid| pid == 40, emacs);
        assert_eq!(in_emacs.unwrap().address, "0xemacs-b");
        assert_eq!(*asked.borrow(), [21]);

        let unknown_frame = select_window(&windows, &[11, 21, 40], |pid| pid == 40, |_| None);
        assert_eq!(unknown_frame.unwrap().address, "0xemacs-a");

        let mut unmapped = windows.to_vec();
        unmapped[3].mapped = false;
        assert!(select_window(&unmapped, &[50], |_| false, |_| None).is_none());
        assert!(select_window(&windows, &[99], |_| false, |_| None).is_none());
    }

    #[test]
    fn pick_rows_cover_visible_local_sessions_with_locations() {
        let mut state = State::default();
        for (id, pid) in [("a", Some(1)), ("b", Some(2)), ("c", None)] {
            state
                .sessions
                .insert(session_key(Provider::OpenCode, id), session(id, pid));
        }
        let mut same_label = session("d", Some(1));
        same_label.cwd = "/other/a".into();
        state
            .sessions
            .insert(session_key(Provider::OpenCode, "d"), same_label);
        let mut remote = session("remote", None);
        remote.source = "relay".into();
        state.sessions.insert("remote".into(), remote);
        let mut idle_agent = session("agent", Some(1));
        idle_agent.kind = SessionKind::Agent;
        state
            .sessions
            .insert(session_key(Provider::OpenCode, "agent"), idle_agent);
        // Closed terminals: idle sessions no client shows are not listed,
        // while one still working is.
        state.sessions.insert(
            session_key(Provider::OpenCode, "e-closed"),
            session("e-closed", None),
        );
        let mut busy = session("f-busy", None);
        busy.status = Status::Working;
        state
            .sessions
            .insert(session_key(Provider::OpenCode, "f-busy"), busy);
        for (pid, active, shown) in [
            (1, "a", &["a", "d"][..]),
            (7, "b", &["b"]),
            (9, "c", &["c"]),
        ] {
            state.clients.insert(
                format!("opencode:{pid}"),
                Client {
                    provider: Provider::OpenCode,
                    pid,
                    process_start: 1,
                    active: Some(active.into()),
                    sessions: shown.iter().map(|id| (*id).to_owned()).collect(),
                    updated_at: 1,
                    server: None,
                },
            );
        }
        let locations = BTreeMap::from([
            (1, SessionLocation::Wayland("2".into())),
            (2, SessionLocation::Wayland("server".into())),
            (7, SessionLocation::Emacs("~/work".into())),
        ]);

        let rows: Vec<_> = pick_rows(&state, Some(Provider::OpenCode), None, &locations)
            .into_iter()
            .map(|(text, _)| text)
            .collect();
        assert_eq!(
            rows,
            [
                "OC a · idle · workspace 2",
                "OC b · idle · Emacs ~/work",
                "OC c · idle",
                "OC a · idle · workspace 2 · d",
                "OC f-busy · working",
            ]
        );
        assert!(pick_rows(&state, Some(Provider::Claude), None, &locations).is_empty());
    }

    #[test]
    fn focus_dispatches_use_lua_then_classic_syntax_for_valid_addresses() {
        let [lua, classic] = focus_dispatches("0x55ab").unwrap();
        assert_eq!(
            lua,
            ["dispatch", r#"hl.dsp.focus({ window = "address:0x55ab" })"#]
        );
        assert_eq!(classic, ["dispatch", "focuswindow", "address:0x55ab"]);
        assert!(focus_dispatches("0x55\" }) evil").is_err());
        assert!(focus_dispatches("55ab").is_err());
    }

    #[test]
    fn source_rows_list_remote_sessions_through_their_local_viewer() {
        let mut state = State::default();
        let remote = |instance: &str, endpoint: Option<&str>| {
            let mut session = session("opencode", None);
            session.source = "bos".into();
            session.source_instance_id = instance.into();
            session.source_label = Some(format!("{instance} label"));
            session.expires_at = Some(100);
            session.cwd = "/workspace/sona".into();
            session.endpoint = endpoint.map(Into::into);
            session
        };
        state.sessions.insert(
            "remote:open".into(),
            remote("open", Some("http://127.0.0.1:1")),
        );
        state
            .sessions
            .insert("remote:closed".into(), remote("closed", None));
        state.sessions.insert(
            session_key(Provider::OpenCode, "local"),
            session("local", Some(1)),
        );
        state.clients.insert(
            "opencode:1".into(),
            Client {
                provider: Provider::OpenCode,
                pid: 1,
                process_start: 1,
                active: Some("local".into()),
                sessions: ["local".to_owned()].into(),
                updated_at: 1,
                server: None,
            },
        );
        state.clients.insert(
            "opencode:7".into(),
            Client {
                provider: Provider::OpenCode,
                pid: 7,
                process_start: 1,
                active: Some("ses_vm".into()),
                sessions: ["ses_vm".to_owned()].into(),
                updated_at: 1,
                server: Some("http://127.0.0.1:1".into()),
            },
        );
        let locations = BTreeMap::from([(7, SessionLocation::Emacs("~/work".into()))]);

        let rows: Vec<_> = pick_rows(&state, None, Some("bos"), &locations)
            .into_iter()
            .map(|(text, _)| text)
            .collect();
        assert_eq!(
            rows,
            [
                "OC closed label · sona · idle · not open locally",
                "OC open label · sona · idle · Emacs ~/work",
            ]
        );
        let local: Vec<_> = pick_rows(&state, None, None, &locations)
            .into_iter()
            .map(|(text, _)| text)
            .collect();
        assert_eq!(local, ["OC local · idle"]);
    }

    #[test]
    fn session_keys_parse_provider_and_id() {
        let mut state = State::default();
        state.sessions.insert(
            session_key(Provider::OpenCode, "ses:1"),
            session("ses:1", None),
        );
        assert_eq!(
            session_by_key(&state, "opencode:ses:1").unwrap().id,
            "ses:1"
        );
        assert!(session_by_key(&state, "nobody:ses:1").is_err());
        assert!(session_by_key(&state, "opencode:missing").is_err());
        assert!(session_by_key(&state, "missing").is_err());
    }
}
