#!/usr/bin/env bash
# Read-only probe of the simulators in docs/test-printers.md. Logins come from
# test-printers.local.toml (gitignored); they go to curl on stdin, never on the
# command line, and no secret is ever printed.
#
#   bash scripts/test-printers-probe.sh                  probe all
#   bash scripts/test-printers-probe.sh --octoprint-key  first create Foreman's
#        OctoPrint API key (OctoPrint login -> appkeys "generate") and store it in
#        the toml's [octoprint-sim] api_key, if that is still empty
#
# Probes: Sim (Moonraker /server/info), MK4-emu (PrusaLink /api/v1/status, Digest),
# OctoPrint-sim (/api/version with the API key), Ender3-sim (TCP connect + M115).
# Prints one line per printer: NAME  OK|FAIL  detail. Exit 1 if any FAIL.
set -u
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
TOML="$ROOT/test-printers.local.toml"
TMP="$ROOT/.dev-logs/scratch/probe-$$"
mkdir -p "$TMP"
trap 'rm -rf "$TMP"' EXIT
[ -f "$TOML" ] || { echo "no $TOML"; exit 2; }

# val SECTION KEY: a value from the toml (quotes stripped).
val() {
  awk -v s="[$1]" -v k="$2" '
    /^\[/ { in_s = ($0 == s); next }
    in_s && $1 == k { sub(/^[^=]*=[ \t]*/, ""); gsub(/^"|"$/, ""); print; exit }' "$TOML"
}

fails=0
line() { printf '%-14s %-4s %s\n' "$1" "$2" "$3"; [ "$2" = OK ] || fails=$((fails + 1)); }

# curl reading a config (user/headers) from stdin, so secrets stay off argv.
curl_cfg() { curl -s -m 10 -K - "$@"; }

# --- OctoPrint API key (only with --octoprint-key, only when empty) ----------
octoprint_key() {
  local url user pass csrf code key
  url="$(val octoprint-sim url)"; user="$(val octoprint-sim user)"; pass="$(val octoprint-sim password)"
  if [ -n "$(val octoprint-sim api_key)" ]; then echo "octoprint: api_key already set, not creating another"; return 0; fi
  local jar="$TMP/octo.jar"
  curl -s -m 10 -c "$jar" -o /dev/null "$url/login/"
  csrf="$(awk '$6 ~ /^csrf_token/ { print $7 }' "$jar" | tail -1)"
  code="$(jq -nc --arg u "$user" --arg p "$pass" '{user: $u, pass: $p, remember: false}' |
    curl -s -m 10 -b "$jar" -c "$jar" -o "$TMP/login.json" -w '%{http_code}' \
      -H 'Content-Type: application/json' -H "X-CSRF-Token: $csrf" --data @- "$url/api/login")"
  [ "$code" = 200 ] || { echo "octoprint: login HTTP $code"; return 1; }
  csrf="$(awk '$6 ~ /^csrf_token/ { print $7 }' "$jar" | tail -1)"
  code="$(curl -s -m 10 -b "$jar" -o "$TMP/key.json" -w '%{http_code}' \
    -H 'Content-Type: application/json' -H "X-CSRF-Token: $csrf" \
    --data '{"command":"generate","app":"Foreman"}' "$url/api/plugin/appkeys")"
  key="$(jq -r '.api_key // empty' "$TMP/key.json" 2>/dev/null)"
  [ "$code" = 200 ] && [ -n "$key" ] || { echo "octoprint: appkeys generate HTTP $code"; return 1; }
  # Write it into [octoprint-sim] api_key in place (same file, never printed).
  awk -v key="$key" '
    /^\[/ { in_s = ($0 == "[octoprint-sim]") }
    in_s && $1 == "api_key" { print "api_key = \"" key "\""; next }
    { print }' "$TOML" >"$TMP/toml" && cat "$TMP/toml" >"$TOML"
  echo "octoprint: API key for app \"Foreman\" created and stored in test-printers.local.toml"
}

[ "${1:-}" = "--octoprint-key" ] && { octoprint_key || fails=$((fails + 1)); }

# --- Sim: Moonraker -----------------------------------------------------------
sim_url="$(val sim moonraker_url)"; sim_url="${sim_url:-http://$(val sim host):7125}"
if r="$(curl -s -m 10 "$sim_url/server/info")" && [ -n "$r" ]; then
  st="$(curl -s -m 10 "$sim_url/printer/objects/query?print_stats=state" | jq -r '.result.status.print_stats.state // "?"')"
  line Sim OK "Moonraker API $(jq -r '.result.api_version_string // "?"' <<<"$r"), klippy $(jq -r '.result.klippy_state' <<<"$r"), print_stats $st"
else
  line Sim FAIL "no answer from $sim_url"
fi

# --- MK4-emu: PrusaLink, HTTP Digest -------------------------------------------
mk4="$(val mk4-emu url)"
code="$(printf 'user = "%s:%s"\n' "$(val mk4-emu user)" "$(val mk4-emu password)" |
  curl_cfg --digest -o "$TMP/mk4.json" -w '%{http_code}' "$mk4/api/v1/status")"
if [ "$code" = 200 ]; then
  ver="$(printf 'user = "%s:%s"\n' "$(val mk4-emu user)" "$(val mk4-emu password)" |
    curl_cfg --digest "$mk4/api/version" | jq -r '"fw \(.firmware // "?"), \(.hostname // "?")"' 2>/dev/null)"
  line MK4-emu OK "PrusaLink /api/v1/status 200: printer $(jq -r '.printer.state // "?"' "$TMP/mk4.json"); $ver"
else
  line MK4-emu FAIL "/api/v1/status HTTP $code"
fi

# --- OctoPrint-sim: API key ---------------------------------------------------
octo="$(val octoprint-sim url)"; key="$(val octoprint-sim api_key)"
if [ -z "$key" ]; then
  code="$(curl -s -m 10 -o /dev/null -w '%{http_code}' "$octo/api/version")"
  line OctoPrint-sim FAIL "no api_key in the toml (run with --octoprint-key); /api/version without key: HTTP $code"
else
  code="$(printf 'header = "X-Api-Key: %s"\n' "$key" | curl_cfg -o "$TMP/octo.json" -w '%{http_code}' "$octo/api/version")"
  if [ "$code" = 200 ]; then
    conn="$(printf 'header = "X-Api-Key: %s"\n' "$key" | curl_cfg "$octo/api/connection" | jq -r '.current.state // "?"')"
    line OctoPrint-sim OK "OctoPrint $(jq -r '.server' "$TMP/octo.json"), API $(jq -r '.api' "$TMP/octo.json"); connection: $conn"
  else
    line OctoPrint-sim FAIL "/api/version HTTP $code"
  fi
fi

# --- Ender3-sim: raw G-code over TCP --------------------------------------------
eh="$(val ender3-sim host)"; ep="$(val ender3-sim port)"
if exec 3<>"/dev/tcp/$eh/$ep" 2>/dev/null; then
  printf 'M115\n' >&3
  timeout 5 cat <&3 >"$TMP/ender.txt" 2>/dev/null &
  sleep 3; kill $! 2>/dev/null; exec 3<&- 3>&-
  fw="$(grep -o 'FIRMWARE_NAME:[^ ]* [^ ]*' "$TMP/ender.txt" | head -1)"
  mt="$(grep -o 'MACHINE_TYPE:[^ ]*' "$TMP/ender.txt" | head -1)"
  if [ -n "$fw" ]; then line Ender3-sim OK "TCP $eh:$ep, M115: $fw $mt"; else line Ender3-sim FAIL "TCP connected, no M115 reply: $(head -c 120 "$TMP/ender.txt" | tr '\n' ' ')"; fi
else
  line Ender3-sim FAIL "TCP connect to $eh:$ep failed"
fi

[ "$fails" -eq 0 ]
