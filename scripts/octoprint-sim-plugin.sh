#!/usr/bin/env bash
# OctoPrint-Spoolman on OctoPrint-sim (the simulator only; never a real printer).
#   bash scripts/octoprint-sim-plugin.sh state
#       -> "<enabled true|false|missing> <spoolmanUrl> <selectedSpoolIds json>"
#   bash scripts/octoprint-sim-plugin.sh set on|off [SPOOLMAN_URL] [SELECTED_JSON]
#       enables / disables the plugin (OctoPrint restarts when that changes, and the
#       script waits until it answers again), then sets its Spoolman URL and spool
#       selection when given.
#   bash scripts/octoprint-sim-plugin.sh install
#       installs mdziekon/octoprint-spoolman 1.4.0 through the plugin manager.
# The API key comes from test-printers.local.toml [octoprint-sim] and is passed to
# curl through a pipe, never on the command line, in a file or in output.
set -u
ROOT="$(git rev-parse --show-toplevel)"
TOML="$ROOT/test-printers.local.toml"
ZIP="https://github.com/mdziekon/octoprint-spoolman/archive/refs/tags/1.4.0.zip"
val() { awk -v s="[$1]" -v k="$2" '/^\[/{in_s=($0==s);next} in_s&&$1==k{sub(/^[^=]*=[ \t]*/,"");gsub(/^"|"$/,"");print;exit}' "$TOML"; }
URL="$(val octoprint-sim url)"
KEY="$(val octoprint-sim api_key)"
[[ -n "$URL" && -n "$KEY" ]] || { echo "no [octoprint-sim] url/api_key in test-printers.local.toml" >&2; exit 2; }

octo() {  # octo METHOD PATH [JSON]
  local data=()
  [[ -n "${3:-}" ]] && data=(-H 'Content-Type: application/json' --data "$3")
  curl -s -m 30 -X "$1" -K <(printf 'header = "X-Api-Key: %s"\n' "$KEY") "${data[@]}" "$URL$2"
}

enabled() {
  octo GET /plugin/pluginmanager/plugins |
    jq -r '([.plugins[]? | select(.key == "Spoolman")][0]) as $p | if $p == null then "missing" else ($p.enabled | tostring) end'
}

up() { [[ "$(octo GET /api/version 2>/dev/null | jq -r '.server // empty' 2>/dev/null)" != "" ]]; }

wait_back() {  # the old process goes away, then the new one answers (and has loaded plugins)
  for _ in $(seq 1 30); do up || break; sleep 1; done
  for _ in $(seq 1 90); do
    if up; then sleep 3; return 0; fi
    sleep 2
  done
  echo "OctoPrint-sim did not come back" >&2
  return 1
}

restart() {
  octo POST /api/system/commands/core/restart >/dev/null
  wait_back
}

case "${1:-}" in
  state)
    s="$(octo GET /api/settings | jq -c '.plugins.Spoolman // {} | [.spoolmanUrl // "", (.selectedSpoolIds // {})]')"
    echo "$(enabled) $(jq -r '.[0]' <<<"$s") $(jq -c '.[1]' <<<"$s")"
    ;;
  set)
    want="${2:-}"
    [[ "$want" == on || "$want" == off ]] || { echo "set on|off [url] [selected]" >&2; exit 2; }
    now="$(enabled)"
    [[ "$now" == missing ]] && { echo "OctoPrint-Spoolman is not installed (use: install)" >&2; exit 1; }
    target=$([[ "$want" == on ]] && echo true || echo false)
    if [[ "$now" != "$target" ]]; then
      cmd=$([[ "$want" == on ]] && echo enable || echo disable)
      octo POST /api/plugin/pluginmanager "{\"command\":\"$cmd\",\"plugin\":\"Spoolman\"}" >/dev/null
      restart || exit 1
    fi
    if [[ "$want" == on && -n "${3:-}" ]]; then
      sel="${4:-}"
      body="{\"plugins\":{\"Spoolman\":{\"spoolmanUrl\":\"$3\"$([[ -n "$sel" ]] && echo ",\"selectedSpoolIds\":$sel")}}}"
      octo POST /api/settings "$body" >/dev/null
    fi
    echo "Spoolman plugin: $(enabled)"
    ;;
  install)
    [[ "$(enabled)" != missing ]] && { echo "already installed"; exit 0; }
    octo POST /api/plugin/pluginmanager "{\"command\":\"install\",\"url\":\"$ZIP\"}" | jq -c '{result, needs_restart}'
    restart && echo "Spoolman plugin: $(enabled)"
    ;;
  *) echo "usage: $0 state | set on|off [url] [selected-json] | install" >&2; exit 2 ;;
esac
