#!/usr/bin/env bash
# Sim only: upload a test G-code to Sim, then start it from Mainsail inside
# Foreman's native-UI popup (G-code Files -> file -> Start Job -> print), all as
# DOM clicks in the iframe (no OS input).
#   scripts/sim-mainsail-print.sh <file.gcode>
set -u
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
file="${1:?usage: scripts/sim-mainsail-print.sh <file.gcode>}"
name="$(basename "$file")"
curl -s -m 20 -F "file=@$file" -F "root=gcodes" http://10.0.0.11:7125/server/files/upload | jq -c '{uploaded: .item.path}'
node "$ROOT/scripts/desk-eval.cjs" --frame "//10.0.0.11" eval "printer=7&" "(async () => {
  const wait = (ms) => new Promise(r => setTimeout(r, ms));
  [...document.querySelectorAll('a')].find(a => /g-code files/i.test(a.textContent))?.click();
  await wait(2500);
  const row = [...document.querySelectorAll('tr')].find(tr => tr.textContent.includes('$name'));
  if (!row) return 'file row not found';
  (row.querySelector('td:nth-child(2)') || row).click();
  await wait(1500);
  const dlg = document.querySelector('.v-dialog--active') || document.querySelector('.v-dialog');
  const go = dlg && [...dlg.querySelectorAll('button')].find(b => b.textContent.trim().toLowerCase() === 'print');
  if (!go) return 'no Start Job dialog';
  go.click();
  await wait(1000);
  [...document.querySelectorAll('a')].find(a => /dashboard/i.test(a.textContent))?.click();
  return 'started from Mainsail: $name';
})()"
sleep 3
curl -s "http://10.0.0.11:7125/printer/objects/query?print_stats" | jq -c '.result.status.print_stats | {state, filename}'
