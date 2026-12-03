#!/bin/sh
set -eu

repo_dir=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
bin_dir=${HOME}/.local/bin
data_dir=${XDG_DATA_HOME:-${HOME}/.local/share}/agent-session-status
opencode_plugin_dir=${XDG_CONFIG_HOME:-${HOME}/.config}/opencode/plugins

cargo build --locked --release --manifest-path "${repo_dir}/Cargo.toml"
mkdir -p "${bin_dir}" "${data_dir}" "${opencode_plugin_dir}"
ln -sf "${repo_dir}/target/release/agent-session-status" "${bin_dir}/agent-session-status"
ln -sf "${repo_dir}/assets/opencode-logo-light-square.svg" \
  "${data_dir}/opencode-logo-light-square.svg"
ln -sf "${repo_dir}/assets/opencode-logo-dark-square.svg" \
  "${data_dir}/opencode-logo-dark-square.svg"
ln -sf "${repo_dir}/assets/agent-complete.wav" \
  "${data_dir}/agent-complete.wav"
ln -sf "${repo_dir}/assets/LICENSE.OpenCode" \
  "${data_dir}/LICENSE.OpenCode"

# Earlier releases linked a single-file plugin; OpenCode would load both.
if [ -L "${opencode_plugin_dir}/agent-session-status.ts" ]; then
  rm -f "${opencode_plugin_dir}/agent-session-status.ts"
fi
plugin_link=${opencode_plugin_dir}/agent-session-status
if [ -L "${plugin_link}" ]; then
  rm -f "${plugin_link}"
elif [ -e "${plugin_link}" ]; then
  printf '%s\n' "error: ${plugin_link} exists and is not a symlink; remove it first" >&2
  exit 1
fi
ln -s "${repo_dir}/integrations/opencode/agent-session-status" "${plugin_link}"

printf '%s\n' \
  "Installed agent-session-status in ${bin_dir}." \
  "Installed assets in ${data_dir}." \
  "Installed the OpenCode 2 plugin in ${opencode_plugin_dir}." \
  "  Restart the OpenCode server if it does not pick up the plugin." \
  "" \
  "Manual configuration remains:" \
  "  Ironbar: examples/ironbar-module.json and examples/ironbar-style.css" \
  "  Waybar:  examples/waybar-module.json and examples/waybar-style.css" \
  "  Click-to-focus: \`agent-session-status pick\` (fuzzel by default; see README)" \
  "  Claude:  integrations/claude/settings.json" \
  "  Codex:   integrations/codex/hooks.json (then review it with /hooks)"
