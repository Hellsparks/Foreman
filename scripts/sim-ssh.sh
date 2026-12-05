#!/usr/bin/env bash
# Run one command on the Sim (Klipper simulator) host over SSH.
# Login comes from test-printers.local.toml [sim] (gitignored); the password is
# handed to ssh through SSH_ASKPASS and is never printed or written anywhere.
# Usage: scripts/sim-ssh.sh '<remote command>'
set -euo pipefail
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
toml="$here/../test-printers.local.toml"

sim_field() {
  awk -v key="$1" '
    /^\[/ { in_sim = ($0 == "[sim]") ; next }
    in_sim && $1 == key { sub(/^[^=]*=[ \t]*/, ""); gsub(/"/, ""); print; exit }
  ' "$toml"
}

# ssh runs this script again as its askpass helper (prompt text as $1).
if [[ -n "${FOREMAN_SIM_ASKPASS:-}" ]]; then
  sim_field ssh_password
  exit 0
fi

host="$(sim_field host)"
port="$(sim_field ssh_port)"
user="$(sim_field ssh_user)"
[[ -n "$host" && -n "$port" && -n "$user" ]] || { echo "missing [sim] in $toml" >&2; exit 2; }

mkdir -p "$here/../.dev-logs"
FOREMAN_SIM_ASKPASS=1 SSH_ASKPASS="$here/sim-ssh.sh" SSH_ASKPASS_REQUIRE=force DISPLAY="${DISPLAY:-:0}" \
  setsid -w ssh -p "$port" \
    -o StrictHostKeyChecking=accept-new -o UserKnownHostsFile="$here/../.dev-logs/sim_known_hosts" \
    -o PreferredAuthentications=password,keyboard-interactive -o PubkeyAuthentication=no \
    -o ConnectTimeout=10 \
    "$user@$host" "$@" < /dev/null
