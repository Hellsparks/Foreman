#!/usr/bin/env bash
# Linux desktop: check Settings → About → This app → "GPU rendering" end to end.
# Starts the dev server (9090) and the dev app (scripts/desktop-dev.sh), turns the toggle off inside the page
# (element.click() over the WebKit inspector, never OS input), restarts the app and
# checks WEBKIT_DISABLE_DMABUF_RENDERER=1 in its environment, then turns it back on
# and checks the variable is gone. Restores desktop.json and stops the app at the end.
# Screenshots: .dev-logs/scratch/gpu-*.png
#   bash scripts/desktop-gpu-check.sh
set -u
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
E=(node "$ROOT/scripts/desk-eval.cjs")
S="$ROOT/.dev-logs/scratch"
CONF="$HOME/.local/share/app.foreman.desktop/desktop.json"
mkdir -p "$S"
fails=0
pass() { printf 'PASS  %-20s %s\n' "$1" "${2:-}"; }
fail() { printf 'FAIL  %-20s %s\n' "$1" "${2:-}"; fails=$((fails + 1)); }

had_conf=0
[[ -f "$CONF" ]] && { cp "$CONF" "$S/desktop.json.bak"; had_conf=1; }

stop_app() {
  pkill -f "$ROOT/target/debug/foreman-desktop" 2>/dev/null
  pkill -f "tauri dev" 2>/dev/null
  pkill -f "$ROOT/frontend/node_modules/.bin/vite" 2>/dev/null
  for _ in $(seq 1 30); do pgrep -f "$ROOT/target/debug/foreman-desktop" >/dev/null || break; sleep 0.5; done
  pkill -9 -f "$ROOT/target/debug/foreman-desktop" 2>/dev/null
}
finish() {
  stop_app
  bash "$ROOT/scripts/server-restart.sh" --stop >/dev/null
  if (( had_conf )); then cp "$S/desktop.json.bak" "$CONF"; else rm -f "$CONF"; fi
  echo "desktop.json restored"
  if (( fails )); then echo "RESULT: $fails step(s) FAILED"; exit 1; fi
  echo "RESULT: all steps passed"
}
trap finish EXIT

start_app() {
  setsid bash "$ROOT/scripts/desktop-dev.sh" </dev/null >/dev/null 2>&1 &
  for _ in $(seq 1 240); do
    # Up once the page is in and the built-in server answers (no reconnect screen).
    if "${E[@]}" eval main "document.querySelector('main') && !/reconnecting|stopped answering/i.test(document.body.innerText) ? location.pathname : ''" 2>/dev/null | grep -q '/'; then return 0; fi
    sleep 1
  done
  return 1
}
# The app logs the renderer setting it applied at startup (set in-process, so
# /proc/<pid>/environ would not show it): "webkit renderer gpu_rendering=… dmabuf_env=…".
renderer() { sed 's/\x1b\[[0-9;]*m//g' "$ROOT/.dev-logs/desktop.log" | grep -o 'webkit renderer.*' | tail -1; }
app_env() { renderer | grep -c 'dmabuf_env=Some("1")'; }

# Go to Settings → About and report the toggle: "<checked> | <hint>".
toggle_js="(async () => {
  history.pushState({}, '', '/settings/about'); dispatchEvent(new PopStateEvent('popstate'));
  for (let i = 0; i < 40 && ![...document.querySelectorAll('label')].some(l => /GPU rendering/.test(l.textContent)); i++) await new Promise(r => setTimeout(r, 250));
  const l = [...document.querySelectorAll('label')].find(l => /GPU rendering/.test(l.textContent));
  if (!l) return 'missing at ' + location.pathname + ': ' + document.body.innerText.replace(/\\s+/g, ' ').slice(0, 300);
  if (CLICK) { l.querySelector('input').click(); await new Promise(r => setTimeout(r, 800)); }
  return l.querySelector('input').checked + ' | ' + l.textContent.replace(/\\s+/g, ' ').trim();
})()"
read_toggle() { "${E[@]}" eval main "${toggle_js//CLICK/false}"; }
click_toggle() { "${E[@]}" eval main "${toggle_js//CLICK/true}"; }

stop_app
# The dev app connects to the dev server on 9090 (its stored route); start it.
bash "$ROOT/scripts/server-restart.sh" >/dev/null && pass server-up || { fail server-up "see .dev-logs/server.log"; exit 1; }
start_app && pass app-up || { fail app-up "see .dev-logs/desktop.log"; exit 1; }
t="$(read_toggle)"
[[ "$t" == *'true | GPU rendering Turn off if the window is blank or freezes (some NVIDIA drivers). Takes effect on restart.'* ]] \
  && pass default-on "$t" || fail default-on "$t"
[[ "$(app_env)" == 0 && -n "$(renderer)" ]] && pass env-default "$(renderer)" || fail env-default "$(renderer)"
"${E[@]}" shot main "$S/gpu-on.png" >/dev/null

t="$(click_toggle)"
[[ "$t" == *'false | '*'Restart Foreman to apply.'* ]] && pass toggle-off "$t" || fail toggle-off "$t"
jq -e '.gpu_rendering == false' "$CONF" >/dev/null && pass saved-off "$(jq -c . "$CONF")" || fail saved-off "$(cat "$CONF" 2>/dev/null)"
"${E[@]}" shot main "$S/gpu-off-pending.png" >/dev/null

stop_app
start_app && pass app-restart || { fail app-restart; exit 1; }
[[ "$(app_env)" == 1 ]] && pass env-off "$(renderer)" || fail env-off "$(renderer)"
t="$(read_toggle)"
[[ "$t" == *'false | '*'Takes effect on restart.'* ]] && pass off-after-restart "$t" || fail off-after-restart "$t"

t="$(click_toggle)"
[[ "$t" == *'true | '*'Restart Foreman to apply.'* ]] && pass toggle-on "$t" || fail toggle-on "$t"
stop_app
start_app && pass app-restart-2 || { fail app-restart-2; exit 1; }
[[ "$(app_env)" == 0 && -n "$(renderer)" ]] && pass env-on-again "$(renderer)" || fail env-on-again "$(renderer)"
