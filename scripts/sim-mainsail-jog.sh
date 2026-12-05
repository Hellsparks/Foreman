#!/usr/bin/env bash
# Sim only: jog through Mainsail inside Foreman's native-UI popup (DOM clicks in
# the iframe via scripts/desk-eval.cjs, no OS input) and check the toolhead moved.
set -u
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
E=(node "$ROOT/scripts/desk-eval.cjs" --frame "//10.0.0.11")
pos() { curl -s "http://10.0.0.11:7125/printer/objects/query?toolhead=position,homed_axes" | jq -c '.result.status.toolhead | {homed: .homed_axes, x: (.position[0]*100|round/100), y: (.position[1]*100|round/100), z: (.position[2]*100|round/100)}'; }
click() {
  "${E[@]}" eval "printer=7&" "(() => { const b = [...document.querySelectorAll('button')].filter(b => b.textContent.trim() === '$1')[${2:-0}]; if (!b) return 'no button $1'; if (b.disabled) return 'disabled $1'; b.click(); return 'clicked $1'; })()"
}
echo "before: $(pos)"
click "ALL"
for _ in $(seq 1 30); do pos | grep -q '"homed":"xyz"' && break; sleep 1; done
sleep 2
echo "homed:  $(pos)"
click "+10" 0
sleep 3
echo "X+10:   $(pos)"
click "+10" 1
sleep 3
echo "Y+10:   $(pos)"
