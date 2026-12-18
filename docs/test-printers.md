# Test printers

Simulators for driver work and end-to-end tests, all on the Windows box **10.0.0.11**.
They are free to use (owner, 2026-12-18: "the sim printers are for you to play with, as long
as you're not interrupting anything else"): sessions may start, cancel and reset jobs and clear
errors on them without asking. The one limit: don't interrupt anything else. Before touching a
simulator, check that no other session is using it (a print running or recently started that
this session didn't start); if one is, wait. A stale error or a finished/cancelled job left
behind may be cleared. Real hardware is unchanged: HellV0 and the P1Ss stay read-only, the A1
needs "A1 go" (see CLAUDE.md).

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
from Foreman; doc 04, "Foreman Connect"). Loading the settings file is an owner step:
`connect-mk4-emu.sh --serve` makes it and serves it on the LAN at a random URL (port
8443, which the dev machine's firewall lets in; 9090 too, other ports are blocked).
Put `prusa_printer_settings.ini` on the emulator's USB drive, then on its screen:
Settings > Network > Connect > Load Settings, and switch Enabled on. PrusaLink's upload
can't carry the file (it takes printable files only: 415 "Not a GCODE"). A new file
makes a new token: load it again after. With the server running on :9090:

```
bash scripts/connect-mk4-emu.sh              # paired / live / websocket or HTTP
bash scripts/connect-mk4-emu.sh --serve      # new settings file, served on the LAN
bash scripts/connect-mk4-emu.sh --stop-serve # stop serving, delete the file
bash scripts/connect-mk4-emu.sh --unlink     # forget the pairing
bash scripts/e2e-sim.sh mk4-emu              # with the file present: the run takes
                                             # :9090 for itself, pairs with the same
                                             # token and answers dialogs over Connect
```

The file (with its token) stays in `.dev-logs/scratch/connect-ini/` (gitignored) while
the e2e run needs it; `--stop-serve` deletes it.

## MK4-emu quirks

- **Hotend fan warning (code 13828, "Hotend fan not spinning. Check it for possible debris, then inspect the wiring.", button Ok).** An emulator artifact: the emulated hotend fan reports no RPM, so the firmware raises this about 15 s into every print and pauses it in ATTENTION. `bash scripts/e2e-sim.sh mk4-emu` expects it, answers Ok through Foreman and logs it (`dialogs.log`), the same as the print-start filament check 13805. Any other dialog still fails the run.
- **No filament loaded (13805).** The emulator reports its filament as `---`, so every print of a file that names a filament asks "Print preview wrong filament" first.
- A dialog's text and buttons reach Foreman only with the printer's event. After Foreman restarts while a dialog is open, the status shows the dialog id but no text or buttons until the next event.

## Bambu A1 (real, firmware 01.04)

Real hardware at `10.0.0.249`, downgraded by the owner to firmware 01.04.00.00, before
Bambu's Authorization Control (A-series 01.05.00.00). Read-only probe, 2026-12-07; access
code and serial live only in `test-printers.local.toml` `[bambu-a1]`. Nothing was moved,
heated, printed, uploaded, downloaded or changed.

- **MQTT** (TLS 8883, user `bblp`, self-signed cert): connects, subscribes to
  `device/<serial>/report`; `pushall` and `get_version` are answered (`result: success`).
  Idle (`gcode_state` IDLE), 0.4 stainless nozzle, SD card present, Wi-Fi -56 dBm.
- **Modules** (`get_version`): ota 01.04.00.00, esp32 01.11.33.55 (AP05), mc 00.00.29.76
  (MC02), th 00.00.07.69 (TH01), `ams_f1/0` 00.00.07.94 (AMS_F102): an **AMS Lite** is
  attached (humidity field present, 4 tray slots in `ams`).
- **Cloud**: not visible over LAN. The report has no cloud or bind field; `ipcam.tutk_server`
  is `disable`. Whether Bambu's cloud connection is also up could not be told from here.
- **FTPS** (implicit TLS 990, `bblp`): the SD root lists (226): folders `logger image recorder
  ipcam cache model timelapse corelogger`, a few `.gcode.3mf` files, and an
  `offline-ota-...-v01.04.00.00` zip. No transfer was made.
- **Camera** (TLS 6000, 80-byte auth packet, then 16-byte frame header + JPEG): one 1080p
  JPEG frame, 176,879 bytes.
- **Control proof**: `system.get_access_code` (OpenBambuAPI `docs/mqtt.md`, system
  commands), published once to `device/<serial>/request`. Answered `result: success`,
  `reason: success`, so control commands are accepted on 01.04 (no -3120 / 403 rejection).
  It changes nothing; the reply carries the access code, so never log it.
