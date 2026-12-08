# Changelog

All notable changes to this project are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

<!-- Add user-visible changes below using Keep a Changelog categories. -->

## [0.2.1] - 2026-12-08


### Fixed

- Closing an OpenCode terminal now removes its session from the bar. OpenCode 2 sessions live in a shared server that keeps running, so an idle local OpenCode session is now shown only while a TUI client shows it; it reappears when reopened, and a working or waiting session stays visible until it goes idle.

## [0.2.0] - 2026-12-03


### Added

- `agent-session-status event opencode` accepts OpenCode 2 events (`data` payloads with a top-level `location`), including `session.moved`, `session.execution.started|succeeded|failed|interrupted`, and `form.created|replied|cancelled`. Pending forms make a session `waiting`, as questions did. Forms for the non-session `global` ID are ignored. OpenCode 1 payloads are still accepted.
- The OpenCode plugin fills in missing session directories. When an event arrives for a session whose creation it did not see, it looks the session up once and forwards its directory and parent, so sessions that existed before the plugin loaded get a location and stay attached to their parent.
- An OpenCode 2 TUI part (`tui.ts`) and `agent-session-status client <PROVIDER>`. Each terminal client reports which sessions it shows, so Hyprland workspace and Emacs labels follow the client's terminal or Emacs buffer instead of the shared server.
- `agent-session-status focus <PROVIDER> <SESSION_ID>` and `agent-session-status pick`. They focus a session's Hyprland window (Lua dispatcher syntax with a classic fallback). For Emacs they raise the frame and buffer, switching `persp-mode` perspective if needed. OpenCode 2 clients switch their tab to the session. `pick` lists sessions in the `focus.picker` argv (default `fuzzel --dmenu`), and the Waybar and Ironbar examples run it on click.
- Snapshot sessions accept an optional `endpoint`: a local URL where the session's server is reachable, such as an SSH tunnel. The OpenCode TUI part reports the `--server` URL it is connected to, so a remote session is located and focused through the local TUI connected to its endpoint. `pick --source SOURCE` picks among a source's sessions and marks those not open locally.
- `idle_alerts.focus_action` (default `false`): idle notifications for local sessions get a "Go to session" action that focuses the session.

### Changed

- **Upgrading requires relinking the OpenCode plugin.** The plugin moved from `integrations/opencode/agent-session-status.ts` to the directory `integrations/opencode/agent-session-status/`, and neither pacman nor the release can update links in your home directory. Until you relink, the old link dangles, OpenCode loads no agent-session-status plugin, and the OpenCode bar module stays empty without an error. With a checkout, rerun `./install.sh`. With the AUR package, run:

  ```sh
  plugins="${XDG_CONFIG_HOME:-$HOME/.config}/opencode/plugins"
  [ -L "$plugins/agent-session-status.ts" ] && rm "$plugins/agent-session-status.ts"
  ln -s /usr/share/agent-session-status/integrations/opencode/agent-session-status \
    "$plugins/agent-session-status"
  ```

  Then restart the OpenCode server (`opencode service restart`) and your OpenCode TUIs. Do not keep both links: OpenCode would load the plugin twice and forward every event twice.
- Ported the OpenCode plugin to the OpenCode 2 plugin API (`@opencode/plugin`, `setup` with `ctx.event.subscribe`), tested with OpenCode 2.4.2. It is now a plugin directory, `integrations/opencode/agent-session-status/` with `index.ts` and `tui.ts`, linked as `~/.config/opencode/plugins/agent-session-status`. `install.sh` replaces the old `agent-session-status.ts` link; AUR users re-link by hand (see README). It forwards each event once, even though OpenCode 2 starts one plugin instance per loaded location.
- Sessions without a known directory are labelled by session ID instead of `?` in `details` and `popup` output.

### Fixed

- Claude Code and Codex sessions first seen after they started now get their directory from later events. Previously only `SessionStart` and a few request events recorded it, so a session whose start was missed, for example because Codex hooks were not yet trusted, showed no project.

### Removed

- Dropped the OpenCode 1 plugin. OpenCode 2 does not run V1 plugins, and the new plugin does not load in OpenCode 1; OpenCode 1 users should stay on 0.1.3.

## [0.1.3] - 2026-10-05


### Added

- Added theme-specific status colors, `AGENT_SESSION_STATUS_COLOR_{WAITING,WORKING,IDLE}_{LIGHT,DARK}`, falling back to the plain variables. `watch` resolves the theme on every redraw and redraws when the stylesheet is repointed, so theme switches no longer need a bar reload.

### Fixed

- Stopped concurrent renders from piling up `emacsclient` queries against a busy Emacs: queries are single-flight, cached for five seconds, back off for fifteen seconds after a timeout, and a slow client is no longer killed (which made Emacs log `Process server <N> not running: connection broken by remote peer`).

## [0.1.2] - 2026-09-01


### Fixed

- Corrected the Emacs location query and increased its timeout so busy local servers can resolve sessions.

## [0.1.1] - 2026-09-01


### Added

- Added opt-in `--emacs` and `AGENT_SESSION_STATUS_EMACS` location resolution, showing the Hyprland workspace for visible Emacs frames and the perspective name for hidden buffers.

### Fixed

- Registered the Arch container checkout as a safe Git directory before validating and publishing AUR metadata.
- Prevented multiple Hyprland windows sharing one PID from assigning an arbitrary workspace to every descendant session.

## [0.1.0] - 2026-08-05

### Added

- Event-driven OpenCode, Claude Code, and Codex session tracking with effective `waiting`, `working`, and `idle` states.
- Ironbar labels and popups plus continuous Waybar JSON modules with tooltips and dynamic status classes.
- Multiple main-session aggregation, active subagent counts, provider/source filtering, and grouped remote snapshots.
- Atomic runtime state, PID identity checks, stale/TTL pruning, filesystem-driven updates, and Hyprland workspace association.
- Optional batched idle-transition notifications and completion sounds with scope, subagent, and DND controls.
- Theme-aware OpenCode assets and explicit user-provided provider images with local generic SVG tinting.
- Source-built Arch/AUR packaging with automated validation and release-driven publication.

### Security

- Collision-safe remote identities, strict snapshot validation, escaped untrusted Pango content, private state and tint caches, and atomic cache writes.

[Unreleased]: https://github.com/dcaixinha/agent-session-status/compare/v0.2.1...HEAD
[0.2.1]: https://github.com/dcaixinha/agent-session-status/compare/v0.2.0...v0.2.1
[0.2.0]: https://github.com/dcaixinha/agent-session-status/compare/v0.1.3...v0.2.0
[0.1.3]: https://github.com/dcaixinha/agent-session-status/compare/v0.1.2...v0.1.3
[0.1.2]: https://github.com/dcaixinha/agent-session-status/compare/v0.1.1...v0.1.2
[0.1.1]: https://github.com/dcaixinha/agent-session-status/compare/v0.1.0...v0.1.1
[0.1.0]: https://github.com/dcaixinha/agent-session-status/releases/tag/v0.1.0
