// Subscribe to a Moonraker websocket like Foreman's driver and print what arrives.
//   node scripts/moonraker-ws-probe.cjs ws://10.0.0.11:7125/websocket [seconds]
// Prints each RPC reply/error and a per-second count of notify_status_update messages
// with the latest extruder values.
const url = process.argv[2];
const secs = Number(process.argv[3] ?? 6);
const ws = new WebSocket(url);
let updates = 0;
let lastExtruder = null;
ws.onopen = () => {
  ws.send(JSON.stringify({
    jsonrpc: "2.0", id: 2, method: "printer.objects.subscribe",
    params: { objects: { extruder: ["temperature", "target"], print_stats: null } },
  }));
};
ws.onmessage = (ev) => {
  const m = JSON.parse(ev.data);
  if (m.id !== undefined) {
    console.log(`reply id=${m.id}`, m.error ? `error ${JSON.stringify(m.error)}` : JSON.stringify(m.result).slice(0, 200));
  } else if (m.method === "notify_status_update") {
    updates++;
    if (m.params?.[0]?.extruder) lastExtruder = m.params[0].extruder;
  } else if (m.method !== "notify_proc_stat_update") {
    console.log(`notify ${m.method}`);
  }
};
ws.onerror = (e) => console.log("ws error", e.message ?? e);
ws.onclose = (e) => console.log("ws closed", e.code);
const tick = setInterval(() => {
  console.log(`updates so far ${updates}, last extruder ${JSON.stringify(lastExtruder)}`);
}, 1000);
setTimeout(() => { clearInterval(tick); ws.close(); }, secs * 1000);
