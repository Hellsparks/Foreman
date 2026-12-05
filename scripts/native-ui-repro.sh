#!/usr/bin/env bash
# Step-1 repro for the native printer UI in the desktop app (in-page DOM clicks
# only, no OS input). Needs scripts/desktop-dev.sh running and the server up.
#   scripts/native-ui-repro.sh <printer-id>...
set -u
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
E="node $ROOT/scripts/desk-eval.cjs"
for id in "$@"; do
  echo "== printer $id"
  $E eval Foreman "(async () => { history.pushState({}, '', '/printer/$id'); dispatchEvent(new PopStateEvent('popstate')); await new Promise(r => setTimeout(r, 2500)); return document.querySelector('h1,h2')?.textContent; })()"
  before=$(wc -l <"$ROOT/.dev-logs/desktop.log")
  $E eval Foreman "(() => { const a = [...document.querySelectorAll('a,button')].find(e => e.textContent.trim().startsWith('Native UI')); if (!a) return 'no Native UI button'; const info = a.tagName + ' href=' + (a.getAttribute('href') || '') + ' target=' + (a.getAttribute('target') || ''); let opened = 'n/a'; const orig = window.open; a.click(); return info + ' | url still ' + location.pathname; })()"
  sleep 3
  echo "-- webviews after click:"; $E list | grep -E '"(title|url)"'
  echo "-- desktop log after click:"; tail -n +"$((before + 1))" "$ROOT/.dev-logs/desktop.log" | grep -viE "^\s*$" | head -20
done
