// A stand-in push service and phone for scripts/e2e-sim.sh. It decrypts what
// Foreman sends with Node's own crypto (RFC 8291), independently of the Rust
// encryption, and checks the VAPID signature.
//
//   node scripts/sim/push-mock.mjs PORT DIR
//
// Writes DIR/push-device.json (the subscription to register) and appends one
// JSON line per received message to DIR/push.jsonl.
import { createDecipheriv, createECDH, createPublicKey, hkdfSync, randomBytes, verify } from "node:crypto";
import { appendFileSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import { join } from "node:path";

const [port, dir] = process.argv.slice(2);
const b64 = (buf) => Buffer.from(buf).toString("base64url");

const device = createECDH("prime256v1");
device.generateKeys();
const auth = randomBytes(16);

function decrypt(body) {
  const salt = body.subarray(0, 16);
  const idlen = body[20];
  const sender = body.subarray(21, 21 + idlen);
  const record = body.subarray(21 + idlen);
  const hkdf = (ikm, s, info, n) => Buffer.from(hkdfSync("sha256", ikm, s, info, n));
  const info = Buffer.concat([Buffer.from("WebPush: info\0"), device.getPublicKey(), sender]);
  const ikm = hkdf(device.computeSecret(sender), auth, info, 32);
  const key = hkdf(ikm, salt, "Content-Encoding: aes128gcm\0", 16);
  const nonce = hkdf(ikm, salt, "Content-Encoding: nonce\0", 12);
  const gcm = createDecipheriv("aes-128-gcm", key, nonce);
  gcm.setAuthTag(record.subarray(record.length - 16));
  const plain = Buffer.concat([gcm.update(record.subarray(0, record.length - 16)), gcm.final()]);
  return JSON.parse(plain.subarray(0, plain.lastIndexOf(2)).toString());
}

function signed(authorization = "") {
  const m = authorization.match(/^vapid t=([^.]+)\.([^.]+)\.([^,]+), k=(.+)$/);
  if (!m) return false;
  const point = Buffer.from(m[4], "base64url");
  const key = createPublicKey({
    format: "jwk",
    key: { kty: "EC", crv: "P-256", x: b64(point.subarray(1, 33)), y: b64(point.subarray(33)) },
  });
  return verify("sha256", Buffer.from(`${m[1]}.${m[2]}`), { key, dsaEncoding: "ieee-p1363" }, Buffer.from(m[3], "base64url"));
}

createServer((req, res) => {
  const chunks = [];
  req.on("data", (c) => chunks.push(c));
  req.on("end", () => {
    let line;
    try {
      if (!signed(req.headers.authorization)) throw new Error("bad VAPID signature");
      line = { ok: true, ...decrypt(Buffer.concat(chunks)).notification };
      res.writeHead(201);
    } catch (e) {
      line = { ok: false, error: String(e) };
      res.writeHead(400);
    }
    appendFileSync(join(dir, "push.jsonl"), `${JSON.stringify(line)}\n`);
    res.end();
  });
}).listen(Number(port), "127.0.0.1", () => {
  writeFileSync(
    join(dir, "push-device.json"),
    JSON.stringify({
      endpoint: `http://127.0.0.1:${port}/send`,
      p256dh: b64(device.getPublicKey()),
      auth: b64(auth),
      origin: "https://foreman.e2e.ts.net",
      label: "e2e phone",
    }),
  );
});
