#!/usr/bin/env node
// READ-ONLY probe of the real Bambu A1 (firmware 01.04). Login from test-printers.local.toml
// [bambu-a1] (host, serial, access_code); never printed. Output is redacted.
//
//   node scripts/bambu-a1-probe.cjs mqtt     report stream + pushall + get_version
//   node scripts/bambu-a1-probe.cjs ctrl     one harmless control-proof command (get_access_code)
//   node scripts/bambu-a1-probe.cjs cam      one camera JPEG -> .dev-logs/scratch/a1-frame.jpg
//   node scripts/bambu-a1-probe.cjs ftp      list SD root (curl, implicit FTPS 990, no transfer)
const fs = require('fs');
const path = require('path');
const tls = require('tls');
const { spawnSync } = require('child_process');

const ROOT = path.resolve(__dirname, '..');
const SCRATCH = path.join(ROOT, '.dev-logs', 'scratch');
fs.mkdirSync(SCRATCH, { recursive: true });

function cfg() {
  const t = fs.readFileSync(path.join(ROOT, 'test-printers.local.toml'), 'utf8');
  const sec = t.split(/^\[/m).find((s) => s.startsWith('bambu-a1]'));
  const g = (k) => (sec.match(new RegExp('^' + k + '\\s*=\\s*"?([^"\\n]*)"?', 'm')) || [])[1];
  return { host: g('host'), serial: g('serial'), code: g('access_code') };
}
const C = cfg();
const redact = (s) => String(s).split(C.code).join('<code>').split(C.serial).join('<serial>');

// ---- minimal MQTT 3.1.1 over TLS ----
const str = (s) => { const b = Buffer.from(s); return Buffer.concat([Buffer.from([b.length >> 8, b.length & 255]), b]); };
const rl = (n) => { const o = []; do { let d = n % 128; n = Math.floor(n / 128); if (n) d |= 128; o.push(d); } while (n); return Buffer.from(o); };
const pkt = (hdr, body) => Buffer.concat([Buffer.from([hdr]), rl(body.length), body]);

function mqtt(onMsg, script, ms) {
  return new Promise((resolve) => {
    const s = tls.connect({ host: C.host, port: 8883, rejectUnauthorized: false }, () => {
      const flags = 0xc2;
      s.write(pkt(0x10, Buffer.concat([str('MQTT'), Buffer.from([4, flags, 0, 60]), str('foreman-probe'), str('bblp'), str(C.code)])));
    });
    let buf = Buffer.alloc(0);
    const send = (topic, obj) => s.write(pkt(0x30, Buffer.concat([str(topic), Buffer.from(JSON.stringify(obj))])));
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
          console.log('MQTT connected (TLS 8883, user bblp)');
          s.write(pkt(0x82, Buffer.concat([Buffer.from([0, 1]), str(`device/${C.serial}/report`), Buffer.from([0])])));
          setTimeout(() => script(send), 500);
        } else if (type === 3) {
          const tl = body[0] * 256 + body[1];
          try { onMsg(JSON.parse(body.subarray(2 + tl).toString())); } catch (e) { /* ignore */ }
        }
      }
    });
    s.on('error', (e) => { console.log('socket error:', redact(e.message)); resolve(); });
    setTimeout(() => { s.destroy(); resolve(); }, ms);
  });
}

async function cmdMqtt() {
  const keys = new Set();
  let report = {};
  let version = null;
  await mqtt((m) => {
    if (m.print) { Object.keys(m.print).forEach((k) => keys.add(k)); Object.assign(report, m.print); }
    if (m.info && m.info.command === 'get_version') version = m.info;
  }, (send) => {
    const topic = `device/${C.serial}/request`;
    send(topic, { pushing: { sequence_id: '1', command: 'pushall' } });
    send(topic, { info: { sequence_id: '2', command: 'get_version' } });
  }, 12000);
  console.log('report keys:', [...keys].sort().join(' '));
  const pick = ['gcode_state', 'print_type', 'nozzle_diameter', 'nozzle_type', 'wifi_signal', 'sdcard', 'ipcam', 'lights_report',
    'upgrade_state', 'online', 'home_flag', 'hw_switch_state', 'ams_status', 'mc_percent', 'print_error', 'mess_production_state',
    'machine_type', 'hms', 'force_upgrade', 'cfg', 'fun', 'fun2', 'net'];
  for (const k of pick) if (k in report) console.log(`  ${k} =`, redact(JSON.stringify(report[k])).slice(0, 300));
  if (report.ams) console.log('  ams =', redact(JSON.stringify(report.ams)).slice(0, 400));
  for (const k of Object.keys(report)) if (/cloud|tutk|bind|sn$/i.test(k) && !/^(sn)$/.test(k)) console.log(`  ${k} =`, redact(JSON.stringify(report[k])).slice(0, 120));
  if (version) {
    console.log('get_version result:', version.result, 'reason:', version.reason);
    for (const m of version.module || []) console.log(`  module ${m.name}  sw=${m.sw_ver}  hw=${m.hw_ver}  product=${m.product_name || ''}`);
  } else console.log('get_version: no answer');
}

async function cmdCtrl() {
  // system.get_access_code: documented in OpenBambuAPI docs/mqtt.md (system commands).
  // Only the outcome is printed, never the code.
  let got = null;
  await mqtt((m) => { if (m.system && m.system.command === 'get_access_code') got = m.system; }, (send) => {
    send(`device/${C.serial}/request`, { system: { sequence_id: '3', command: 'get_access_code' } });
  }, 8000);
  if (!got) { console.log('get_access_code: no answer within 8 s'); return; }
  const safe = { ...got }; delete safe.access_code;
  console.log('get_access_code answer (access_code field omitted):', JSON.stringify(safe), '| has access_code:', 'access_code' in got);
}

function cmdCam() {
  const s = tls.connect({ host: C.host, port: 6000, rejectUnauthorized: false }, () => {
    const h = Buffer.alloc(80);
    h.writeUInt32LE(0x40, 0); h.writeUInt32LE(0x3000, 4);
    Buffer.from('bblp').copy(h, 16); Buffer.from(C.code).copy(h, 48);
    s.write(h);
  });
  let buf = Buffer.alloc(0), need = -1;
  s.on('data', (d) => {
    buf = Buffer.concat([buf, d]);
    if (need < 0 && buf.length >= 16) { need = buf.readUInt32LE(0); buf = buf.subarray(16); }
    if (need >= 0 && buf.length >= need) {
      const jpg = buf.subarray(0, need);
      const ok = jpg[0] === 0xff && jpg[1] === 0xd8;
      const out = path.join(SCRATCH, 'a1-frame.jpg');
      if (ok) fs.writeFileSync(out, jpg);
      console.log(ok ? `JPEG frame ${need} bytes -> .dev-logs/scratch/a1-frame.jpg` : `payload ${need} bytes but not a JPEG`);
      s.destroy();
    }
  });
  s.on('error', (e) => console.log('camera error:', redact(e.message)));
  s.on('close', () => { if (need < 0) console.log('camera: closed without a frame'); });
  setTimeout(() => { console.log('camera: timeout'); s.destroy(); process.exit(0); }, 15000);
}

function cmdFtp() {
  const conf = `user = "bblp:${C.code}"\n`;
  const r = spawnSync('curl', ['-s', '-S', '-m', '25', '-k', '--ssl-reqd', '-K', '-', '-w', '\nHTTP/FTP exit: %{response_code}\n', `ftps://${C.host}:990/`],
    { input: conf, encoding: 'utf8' });
  console.log(redact(r.stdout || ''), redact(r.stderr || ''), 'curl exit', r.status);
}

({ mqtt: cmdMqtt, ctrl: cmdCtrl, cam: cmdCam, ftp: cmdFtp }[process.argv[2]] || (() => console.log('usage: mqtt|ctrl|cam|ftp')))();
