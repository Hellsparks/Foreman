#!/usr/bin/env node
// ONE A1 start test (owner: "A1 go", plate clear): the /cache + md5 variant of project_file.
//   node scripts/bambu-a1-cache-variant.cjs <path to .gcode.3mf> [plate, default 1] [slot, default 2]
// 1. refuses unless gcode_state is IDLE/FINISH/FAILED with no HMS (the Foreman start guard)
// 2. uploads the file to /cache/ over FTPS (a dev-script write outside /foreman/, owner-approved
//    for this one test), checks the listing
// 3. publishes ONE project_file: url file:///sdcard/cache/<name>, real md5, ams_mapping [slot]
//    and ams_mapping2 [{ams_id, slot_id}], use_ams true
// 4. logs the printer's echo and every state change for 90 s -> .dev-logs/scratch/a1-variant.jsonl
// Login from test-printers.local.toml [bambu-a1]; serial and code are redacted everywhere.
const fs = require('fs');
const path = require('path');
const tls = require('tls');
const crypto = require('crypto');
const { spawnSync } = require('child_process');

const ROOT = path.resolve(__dirname, '..');
const SCRATCH = path.join(ROOT, '.dev-logs', 'scratch');
fs.mkdirSync(SCRATCH, { recursive: true });
const FILE = process.argv[2];
const PLATE = Number(process.argv[3] || 1);
const SLOT = Number(process.argv[4] || 2);
if (!FILE || !fs.existsSync(FILE)) { console.log('usage: node bambu-a1-cache-variant.cjs <file.gcode.3mf> [plate] [slot]'); process.exit(2); }

const t = fs.readFileSync(path.join(ROOT, 'test-printers.local.toml'), 'utf8');
const sec = t.split(/^\[/m).find((s) => s.startsWith('bambu-a1]'));
const g = (k) => (sec.match(new RegExp('^' + k + '\\s*=\\s*"?([^"\\n]*)"?', 'm')) || [])[1];
const C = { host: g('host'), serial: g('serial'), code: g('access_code') };
const redact = (s) => String(s).split(C.code).join('<code>').split(C.serial).join('<serial>');
const log = fs.createWriteStream(path.join(SCRATCH, 'a1-variant.jsonl'), { flags: 'w' });
const say = (m) => console.log(`[${new Date().toISOString().slice(11, 19)}] ${redact(m)}`);

const NAME = 'knob_foreman_test.gcode.3mf';
const md5 = crypto.createHash('md5').update(fs.readFileSync(FILE)).digest('hex').toUpperCase();
const ftp = (args, input) => spawnSync('curl', ['-s', '-S', '-m', '120', '-k', '--ssl-reqd', '-K', '-', ...args],
  { input: `user = "bblp:${C.code}"\n`, encoding: 'utf8' });
const listCache = () => (ftp(['-l', `ftps://${C.host}:990/cache/`]).stdout || '').split('\n').filter(Boolean);

const str = (s) => { const b = Buffer.from(s); return Buffer.concat([Buffer.from([b.length >> 8, b.length & 255]), b]); };
const rl = (n) => { const o = []; do { let d = n % 128; n = Math.floor(n / 128); if (n) d |= 128; o.push(d); } while (n); return Buffer.from(o); };
const pkt = (hdr, body) => Buffer.concat([Buffer.from([hdr]), rl(body.length), body]);

const st = { gcode_state: null, hms: [] };
let sock, startedAt = null, seq = null, echoed = false, running = false;
const send = (obj) => sock.write(pkt(0x30, Buffer.concat([str(`device/${C.serial}/request`), Buffer.from(JSON.stringify(obj))])));
const stop = (code, why) => { say(why); say(`/cache after: ${listCache().includes(NAME) ? NAME + ' present' : NAME + ' NOT present'}`); log.end(() => process.exit(code)); };

function onReport(m) {
  log.write(JSON.stringify({ t: new Date().toISOString(), msg: JSON.parse(redact(JSON.stringify(m))) }) + '\n');
  const p = m.print;
  if (!p) return;
  if (p.hms) st.hms = p.hms;
  if (p.gcode_state && p.gcode_state !== st.gcode_state) {
    st.gcode_state = p.gcode_state;
    say(`gcode_state -> ${p.gcode_state}${p.gcode_file ? ' file=' + p.gcode_file : ''}`);
    if (startedAt && /^(PREPARE|SLICING|RUNNING)$/.test(p.gcode_state)) running = true;
  }
  if (p.command === 'project_file' && p.result !== undefined) {
    echoed = true;
    say(`ECHO project_file seq=${p.sequence_id} result=${p.result} reason=${p.reason}`);
    say('echo fields: ' + JSON.stringify(Object.fromEntries(Object.entries(p).filter(([k]) => !['url'].includes(k)))));
  }
  if (p.print_error) say(`print_error ${p.print_error}`);
}

function afterReady() {
  const ok = ['IDLE', 'FINISH', 'FAILED'].includes(st.gcode_state) && st.hms.length === 0;
  say(`pre-check: gcode_state=${st.gcode_state} hms=${st.hms.length}`);
  if (!ok) return stop(3, 'REFUSED by the start guard: printer not idle or has HMS pending. Nothing uploaded or sent.');
  const before = listCache();
  say(`/cache before: ${before.length} entries, ${NAME} ${before.includes(NAME) ? 'already there' : 'not there'}`);
  const up = ftp(['-T', FILE, `ftps://${C.host}:990/cache/${NAME}`]);
  const after = listCache();
  say(`upload exit ${up.status} ${redact(up.stderr || '')}; ${NAME} in /cache: ${after.includes(NAME)}`);
  if (!after.includes(NAME)) return stop(4, 'upload failed; nothing sent.');
  seq = String(Math.floor(Date.now() / 1000));
  const payload = { print: {
    sequence_id: seq, command: 'project_file', param: `Metadata/plate_${PLATE}.gcode`,
    project_id: '0', profile_id: '0', task_id: '0', subtask_id: '0', subtask_name: NAME,
    file: '', url: `file:///sdcard/cache/${NAME}`, md5,
    timelapse: false, bed_type: 'auto', bed_leveling: true, flow_cali: false,
    vibration_cali: false, layer_inspect: false,
    use_ams: true, ams_mapping: [SLOT], ams_mapping2: [{ ams_id: Math.floor(SLOT / 4), slot_id: SLOT % 4 }],
  } };
  say('PAYLOAD ' + JSON.stringify(payload));
  startedAt = Date.now();
  send(payload);
  say('project_file published (ONE send)');
  setTimeout(() => stop(running ? 0 : 1, running ? 'STARTED: the printer left idle.' : `NOT started after 90 s (echo ${echoed ? 'seen' : 'none'}).`), 90000);
}

sock = tls.connect({ host: C.host, port: 8883, rejectUnauthorized: false }, () => {
  sock.write(pkt(0x10, Buffer.concat([str('MQTT'), Buffer.from([4, 0xc2, 0, 60]), str('foreman-variant'), str('bblp'), str(C.code)])));
});
let buf = Buffer.alloc(0);
sock.on('data', (d) => {
  buf = Buffer.concat([buf, d]);
  for (;;) {
    if (buf.length < 2) return;
    let n = 0, m = 1, i = 1, b;
    do { if (i >= buf.length) return; b = buf[i++]; n += (b & 127) * m; m *= 128; } while (b & 128);
    if (buf.length < i + n) return;
    const type = buf[0] >> 4, body = buf.subarray(i, i + n);
    buf = buf.subarray(i + n);
    if (type === 2) {
      if (body[1] !== 0) return stop(5, 'CONNACK refused');
      sock.write(pkt(0x82, Buffer.concat([Buffer.from([0, 1]), str(`device/${C.serial}/report`), Buffer.from([0])])));
    } else if (type === 9) {
      send({ pushing: { sequence_id: '1', command: 'pushall' } }); // read-only: asks for the full state
      setTimeout(afterReady, 6000);
    } else if (type === 3) {
      const tl = body[0] * 256 + body[1];
      try { onReport(JSON.parse(body.subarray(2 + tl).toString())); } catch (e) { /* ignore */ }
    }
  }
});
sock.on('error', (e) => stop(5, 'socket error: ' + e.message));
setInterval(() => { if (!sock.destroyed) sock.write(Buffer.from([0xc0, 0])); }, 30000).unref();
