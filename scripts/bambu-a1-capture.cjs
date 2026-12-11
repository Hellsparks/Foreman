#!/usr/bin/env node
// LISTEN-ONLY capture on the real Bambu A1. Publishes nothing (only MQTT keep-alive pings).
// Login from test-printers.local.toml [bambu-a1] (host, serial, access_code); serial and
// code are redacted from everything written or printed.
//
//   node scripts/bambu-a1-capture.cjs [minutes, default 30]
//
// Writes under .dev-logs/scratch/:
//   a1-capture.jsonl      every message: {t, topic, payload (raw text, redacted)}
//   a1-ftp-before.txt     FTPS listing of the SD root and /cache when the capture starts
//   a1-ftp-after.txt      the same when it ends (SIGINT/SIGTERM, `touch a1-capture.stop`, or timeout)
//   a1-capture.out        (stdout) subscribe results and a line per message
// Subscribes to: device/<serial>/report, device/<serial>/request, device/<serial>/#,
// device/+/#, # - and prints each SUBACK (a refusal shows as 0x80).
const fs = require('fs');
const path = require('path');
const tls = require('tls');
const { spawnSync } = require('child_process');

const ROOT = path.resolve(__dirname, '..');
const SCRATCH = path.join(ROOT, '.dev-logs', 'scratch');
fs.mkdirSync(SCRATCH, { recursive: true });
const STOP = path.join(SCRATCH, 'a1-capture.stop');
try { fs.unlinkSync(STOP); } catch (e) { /* none */ }

function cfg() {
  const t = fs.readFileSync(path.join(ROOT, 'test-printers.local.toml'), 'utf8');
  const sec = t.split(/^\[/m).find((s) => s.startsWith('bambu-a1]'));
  const g = (k) => (sec.match(new RegExp('^' + k + '\\s*=\\s*"?([^"\\n]*)"?', 'm')) || [])[1];
  return { host: g('host'), serial: g('serial'), code: g('access_code') };
}
const C = cfg();
const redact = (s) => String(s).split(C.code).join('<code>').split(C.serial).join('<serial>');
const MINUTES = Number(process.argv[2] || 30);

function listing(file) {
  let out = `# ${new Date().toISOString()}\n`;
  for (const dir of ['', 'cache/']) {
    const r = spawnSync('curl', ['-s', '-S', '-m', '25', '-k', '--ssl-reqd', '-K', '-', '-l', `ftps://${C.host}:990/${dir}`],
      { input: `user = "bblp:${C.code}"\n`, encoding: 'utf8' });
    out += `--- /${dir} (curl exit ${r.status})\n${redact(r.stdout || '')}${redact(r.stderr || '')}\n`;
  }
  fs.writeFileSync(path.join(SCRATCH, file), out);
  console.log(`wrote ${file}`);
}

const str = (s) => { const b = Buffer.from(s); return Buffer.concat([Buffer.from([b.length >> 8, b.length & 255]), b]); };
const rl = (n) => { const o = []; do { let d = n % 128; n = Math.floor(n / 128); if (n) d |= 128; o.push(d); } while (n); return Buffer.from(o); };
const pkt = (hdr, body) => Buffer.concat([Buffer.from([hdr]), rl(body.length), body]);

const jsonl = fs.createWriteStream(path.join(SCRATCH, 'a1-capture.jsonl'), { flags: 'w' });
// The main capture subscribes to the report topic only. The A1's broker drops the link on a
// subscribe it refuses, so every other filter is tried on its own short connection first.
const FILTERS = [`device/${C.serial}/report`];
const EXTRA = [`device/${C.serial}/request`, `device/${C.serial}/#`, 'device/+/#', '#'];

function tryFilter(f) {
  return new Promise((resolve) => {
    const x = tls.connect({ host: C.host, port: 8883, rejectUnauthorized: false }, () => {
      x.write(pkt(0x10, Buffer.concat([str('MQTT'), Buffer.from([4, 0xc2, 0, 60]), str('foreman-capture-try'), str('bblp'), str(C.code)])));
    });
    let seen = false;
    const done = (msg) => { if (!seen) { seen = true; console.log(`SUBSCRIBE ${redact(f)}: ${msg}`); x.destroy(); resolve(); } };
    x.on('data', (d) => {
      if (d[0] >> 4 === 2) x.write(pkt(0x82, Buffer.concat([Buffer.from([0, 1]), str(f), Buffer.from([0])])));
      else if (d[0] >> 4 === 9) done(d[4] === 0x80 ? 'REFUSED (SUBACK 0x80)' : `granted qos ${d[4]}`);
    });
    x.on('close', () => done('broker closed the connection (refused)'));
    x.on('error', (e) => done(`error ${redact(e.message)}`));
    setTimeout(() => done('no answer in 6 s'), 6000);
  });
}
let ended = false;
function finish(why) {
  if (ended) return;
  ended = true;
  console.log(`ending: ${why}`);
  listing('a1-ftp-after.txt');
  jsonl.end(() => process.exit(0));
}

listing('a1-ftp-before.txt');
(async () => {
for (const f of EXTRA) await tryFilter(f);
const s = tls.connect({ host: C.host, port: 8883, rejectUnauthorized: false }, () => {
  s.write(pkt(0x10, Buffer.concat([str('MQTT'), Buffer.from([4, 0xc2, 0, 60]), str('foreman-capture'), str('bblp'), str(C.code)])));
});
let buf = Buffer.alloc(0), count = 0, acked = 0;
s.on('data', (d) => {
  buf = Buffer.concat([buf, d]);
  for (;;) {
    if (buf.length < 2) return;
    let n = 0, m = 1, i = 1, b;
    do { if (i >= buf.length) return; b = buf[i++]; n += (b & 127) * m; m *= 128; } while (b & 128);
    if (buf.length < i + n) return;
    const type = buf[0] >> 4, body = buf.subarray(i, i + n);
    buf = buf.subarray(i + n);
    if (type === 2) {
      if (body[1] !== 0) { console.log('CONNACK refused, code', body[1]); finish('connack refused'); return; }
      console.log('MQTT connected (TLS 8883, user bblp)');
      FILTERS.forEach((f, k) => s.write(pkt(0x82, Buffer.concat([Buffer.from([0, k + 1]), str(f), Buffer.from([0])]))));
    } else if (type === 9) {
      const f = redact(FILTERS[body[1] - 1]);
      const rc = body[2];
      console.log(`SUBACK ${f}: ${rc === 0x80 ? 'REFUSED (0x80)' : 'granted qos ' + rc}`);
      if (++acked === FILTERS.length) console.log('LISTENING');
    } else if (type === 3) {
      const tl = body[0] * 256 + body[1];
      const topic = redact(body.subarray(2, 2 + tl).toString());
      const payload = redact(body.subarray(2 + tl).toString());
      jsonl.write(JSON.stringify({ t: new Date().toISOString(), topic, payload }) + '\n');
      count++;
      let kind = '';
      try { const j = JSON.parse(payload); kind = Object.keys(j).map((k) => `${k}${j[k] && j[k].command ? ':' + j[k].command : ''}`).join(','); } catch (e) { kind = '?'; }
      if (!/print:push_status|print$/.test(kind) || count % 50 === 0) console.log(`#${count} ${topic.replace(/<serial>/, '<s>')} ${kind}`);
    }
  }
});
s.on('error', (e) => { console.log('socket error:', redact(e.message)); finish('socket error'); });
s.on('close', () => finish('connection closed'));
setInterval(() => { if (!s.destroyed) s.write(Buffer.from([0xc0, 0])); if (fs.existsSync(STOP)) finish('stop file'); }, 5000);
setTimeout(() => finish(`timeout after ${MINUTES} min`), MINUTES * 60000);
process.on('SIGINT', () => finish('SIGINT'));
process.on('SIGTERM', () => finish('SIGTERM'));
})();
