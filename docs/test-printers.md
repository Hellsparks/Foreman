# Test printers

Simulators for driver work and end-to-end tests, all on the Windows box **10.0.0.11**.
They are free to use, but never touch a job you didn't start. Real hardware (HellV0, the
Bambus) stays read-only: see CLAUDE.md.

Logins live only in `test-printers.local.toml` (gitignored), one section per printer
below. Never put them in docs, code, commits or logs.

| Name | What it is | Address | Protocol / auth | Foreman driver | Status (2026-12-05) |
|---|---|---|---|---|---|
| Sim | Klipper simulator + Mainsail | `http://10.0.0.11:7125` (Moonraker), Mainsail on `:80` | Moonraker HTTP + WebSocket, no auth; SSH on 2222 (`[sim]`) | `moonraker` (exists) | OK: Moonraker API 1.5.0, klippy ready |
| MK4-emu | Emulated Prusa MK4, Prusa firmware 6.6.0 | `http://10.0.0.11:8081` | PrusaLink HTTP API, HTTP Digest (`[mk4-emu]`) | `prusalink` | OK: `/api/v1/status` 200, printer IDLE, fw 6.6.0; USB drive in (8.3 names). Every print stops at start in ATTENTION (a dialog on its screen), see doc 04 |
| OctoPrint-sim | OctoPrint + virtual Marlin | `http://10.0.0.11:8082` | OctoPrint REST, `X-Api-Key` (Foreman's app key in `[octoprint-sim]`) | `octoprint` (to build) | OK: OctoPrint 2.0.2, connection Operational |
| Ender3-sim | Real Marlin (bugfix-2.1.x) in the Marlin Simulator as an Ender-3, 220×220×250 | `10.0.0.11:8099` | Raw G-code over TCP, no login (`[ender3-sim]`) | `marlin_tcp` | OK: M115 answers `Marlin bugfix-2.1.x`, `MACHINE_TYPE:Ender-3`; no SD card (prints are streamed); one TCP client at a time (a new one drops the old). `bash scripts/e2e-sim.sh ender3-sim` |

## Probe

```
bash scripts/test-printers-probe.sh
```

The probe is read-only. It reads the logins from the toml, passes them to curl on stdin and
never prints them. It checks:

- Sim: `/server/info`
- MK4-emu: PrusaLink `/api/v1/status` with Digest auth
- OctoPrint-sim: `/api/version` with the API key
- Ender3-sim: TCP connect, then `M115`

`--octoprint-key` creates Foreman's OctoPrint API key first (login, then the appkeys
plugin's `generate` for app "Foreman") and writes it to the toml, if `api_key` is still
empty.

## Foreman Connect on MK4-emu

Foreman can be MK4-emu's Connect server (jog, temperatures, console and dialog answers
from Foreman; doc 04, "Foreman Connect"). With the server running on :9090:

```
bash scripts/connect-mk4-emu.sh            # pair, put the settings file on its USB drive
bash scripts/connect-mk4-emu.sh --status   # paired / linked / websocket or HTTP
```

Then, once, on the emulator's screen: Settings > Network > Connect > Load Settings, and
switch Enabled on. The status there turns Online and `--status` says `"live":true`.
Running the script again makes a new token: load the settings again after it.
