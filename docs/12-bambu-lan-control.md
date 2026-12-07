# Bambu LAN control (A1 on firmware 01.04)

Owner downgraded the A1 (10.0.0.249) to firmware 01.04 on 2026-12-07 to get local control.
Bambu's Authorization Control came to the A series with firmware 01.05.00.00 (P series:
01.08.02.00); before that, local MQTT accepts control commands. Newer firmware only allows it
in LAN-only "Developer Mode".

## Facts (sources: Bambu wiki/blog, community protocol docs)
- MQTT: TLS on 8883, user `bblp`, password = LAN access code, topics `device/<serial>/report`
  and `device/<serial>/request`.
- Files: implicit FTPS on 990, same credentials. Upload to the SD card.
- Start a print: `print.project_file` with `url` (e.g. `file:///sdcard/<name>.gcode.3mf`),
  `param` (`Metadata/plate_<n>.gcode`), `use_ams`, `ams_mapping`, `bed_type`, `bed_leveling`,
  `flow_cali`, `timelapse`.
- Camera on P1/A1: JPEG stream on TCP 6000 (X1 uses RTSP 322).

## Capability rule
`dispatch`/control is on only when it's proven: firmware below the auth cutoff (A < 01.05,
P < 01.08.02), or the owner enables "LAN Developer Mode" and a harmless test command is
acknowledged (not rejected). Otherwise the printer stays watch-only. Cloud dispatch stays parked.
One channel per printer: LAN when reachable, cloud watch-only as fallback.

## Real-hardware rules (A1 only; P1Ss stay read-only)
- Read-only probing any time.
- Anything that moves, heats or prints: only after the owner writes "A1 go", with the plate
  clear. Smallest test file. Never touch a job Foreman didn't start.
- Never send firmware-update, factory-reset or calibration-wipe commands. Never accept an update.
- Access code only in `test-printers.local.toml`.

## Steps
1. Probe (read-only): firmware version, MQTT report, FTPS listing, one camera frame, which
   harmless command proves control is accepted.
2. Driver: LAN control + dispatch. 3MF plates (per-plate filaments/estimates from
   `Metadata/slice_info.config`), FTPS upload, `project_file` with AMS mapping from Send's
   spool-to-slot match, pause/resume/stop, temps/fan/speed/light, camera. Capabilities by the
   rule above. Uses the existing deduction path (`foreman_progress`).
3. After the filament engine: AMS Lite identity (rfid/reported), slot events, auto-assign,
   per-tray usage from the AMS mapping (doc 11 step 3). AMS Lite has no live remaining %.
4. Later: P1Ss, only if the owner moves them to Developer Mode or old firmware.
