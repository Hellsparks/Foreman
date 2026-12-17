#!/usr/bin/env node
// READ-ONLY: dump one Bambu printer's full MQTT report (pushall + get_version) as JSON.
// Login is read from the owner's Foreman DB (printer row); serial and access code are
// redacted in the output and never printed.
//
//   node scripts/bambu-report-dump.cjs <printer id> [db path]
//   -> .dev-logs/scratch/bambu-report-<id>.json
const fs = require('fs');
const os = require('os');
const path = require('path');
const tls = require('tls');
const { execFileSync } = require('child_process');

const ROOT = path.resolve(__dirname, '..');
const SCRATCH = path.join(ROOT, '.dev-logs', 'scratch');
fs.mkdirSync(SCRATCH, { recursive: true });

const id = Number(process.argv[2]);
if (!Number.isInteger(id)) { console.log('usage: bambu-report-dump.cjs <printer id> [db path]'); process.exit(2); }
const db = process.argv[3] || path.join(os.homedir(), '.local/share/foreman/foreman.db');
const q = (col) => execFileSync('sqlite3', ['-readonly', db, `select ${col} from printer where id=${id}`]).toString().trim();
const C = { host: q('primary_url').split(':')[0], serial: q('serial_number'), code: q('access_code') };
const redact = (s) => String(s).split(C.code).join('<code>').split(C.serial).join('<serial>');

const str = (s) => { const b = Buffer.from(s); return Buffer.concat([Buffer.from([b.length >> 8, b.length & 255]), b]); };
const rl = (n) => { const o = []; do { let d = n % 128; n = Math.floor(n / 128); if (n) d |= 128; o.push(d); } while (n); return Buffer.from(o); };
const pkt = (hdr, body) => Buffer.concat([Buffer.from([hdr]), rl(body.length), body]);

const out = { print: {}, info: null, other: [] };
const s = tls.connect({ host: C.host, port: 8883, rejectUnauthorized: false }, () => {
  s.write(pkt(0x10, Buffer.concat([str('MQTT'), Buffer.from([4, 0xc2, 0, 60]), str('foreman-dump'), str('bblp'), str(C.code)])));
});
let buf = Buffer.alloc(0);
const send = (obj) => s.write(pkt(0x30, Buffer.concat([str(`device/${C.serial}/request`), Buffer.from(JSON.stringify(obj))])));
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
      if (body[1] !== 0) { console.log('CONNACK refused, code', body[1]); s.destroy(); return; }
      s.write(pkt(0x82, Buffer.concat([Buffer.from([0, 1]), str(`device/${C.serial}/report`), Buffer.from([0])])));
      setTimeout(() => {
        send({ pushing: { sequence_id: '1', command: 'pushall' } });
        send({ info: { sequence_id: '2', command: 'get_version' } });
      }, 500);
    } else if (type === 3) {
      const tl = body[0] * 256 + body[1];
      let msg; try { msg = JSON.parse(body.subarray(2 + tl).toString()); } catch (e) { continue; }
      if (msg.print) Object.assign(out.print, msg.print);
      else if (msg.info) out.info = msg.info;
      else out.other.push(msg);
    }
  }
});
s.on('error', (e) => console.log('socket error:', redact(e.message)));
setTimeout(() => {
  s.destroy();
  const file = path.join(SCRATCH, `bambu-report-${id}.json`);
  fs.writeFileSync(file, redact(JSON.stringify(out, null, 1)));
  console.log(`print keys: ${Object.keys(out.print).length}, get_version: ${out.info ? 'yes' : 'no'} -> ${path.relative(ROOT, file)}`);
}, 10000);
