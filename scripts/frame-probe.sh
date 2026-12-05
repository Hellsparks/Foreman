#!/usr/bin/env bash
# Load each URL in an iframe inside the running desktop app's main webview,
# report whether it loaded, and save a page snapshot. In-page only, no OS input.
#   scripts/frame-probe.sh <url>...
set -u
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
E=(node "$ROOT/scripts/desk-eval.cjs")
for u in "$@"; do
  name="frame-$(echo "$u" | cut -d/ -f3 | tr ':' '_')"
  "${E[@]}" eval Foreman "(async () => {
    document.getElementById('probe-frame')?.remove();
    const f = document.createElement('iframe');
    f.id = 'probe-frame'; f.src = '$u';
    f.style.cssText = 'position:fixed;left:0;top:0;width:1100px;height:700px;z-index:99999;background:white;border:0';
    const t0 = performance.now();
    const loaded = new Promise(r => f.onload = () => r('$u: load after ' + Math.round(performance.now() - t0) + 'ms'));
    document.body.appendChild(f);
    return await Promise.race([loaded, new Promise(r => setTimeout(() => r('$u: no load event in 8s'), 8000))]);
  })()"
  sleep 4
  "${E[@]}" shot Foreman "$ROOT/.dev-logs/scratch/$name.png"
done
"${E[@]}" eval Foreman "document.getElementById('probe-frame')?.remove()" >/dev/null
