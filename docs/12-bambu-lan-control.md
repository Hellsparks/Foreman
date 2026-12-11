# Bambu LAN control (A1 on firmware 01.04)

Owner downgraded the A1 (10.0.0.249) to firmware 01.04 on 2026-12-07 to get local control.
Bambu's Authorization Control came to the A series with firmware 01.05.00.00 (P series:
01.08.02.00); before that, local MQTT accepts control commands. Newer firmware only allows it
in LAN-only "Developer Mode".

## Facts (sources: Bambu wiki/blog, community protocol docs)
- MQTT: TLS on 8883, user `bblp`, password = LAN access code. The A1's broker only allows
  subscribing to `device/<serial>/report`; any other subscribe drops the connection.
- Files: implicit FTPS on 990, same credentials.
- Camera on P1/A1: JPEG stream on TCP 6000.
- The printer echoes every command on the report topic with our `sequence_id`, `result`,
  `reason` (ledctrl reply in 13 ms). Seed `sequence_id` from the clock so ids never repeat.

## Proven start payload (A1, 01.04, LAN-only on, 2026-12-11)
`print.project_file` from Foreman's own Send, file in `/foreman/`, started and replied
`result=success` in 24 ms:
- `url`: `file:///sdcard/foreman/foreman-<md5 12 hex>.gcode.3mf`
- `param`: `Metadata/plate_<n>.gcode`, `subtask_name`: file name with extension
- `md5`: real md5 of the file, uppercase - **required**
- `use_ams: true`, `ams_mapping: [<tray>]` (tray = ams_id*4 + slot),
  `ams_mapping2: [{ams_id, slot_id}]` - **required alongside ams_mapping**
- `project_id/profile_id/task_id/subtask_id: "0"`, `bed_type: auto`, `bed_leveling`, booleans.
Without md5 + ams_mapping2 the printer ignored project_file silently (no reply, stays idle).
Subfolders under /sdcard work. Unproven: external holder (`use_ams:false`, `[0]`,
`{255,0}`) - needs its own test.

Slot 254 (external holder) reports the last filament set even when empty: treat as
unconfirmed, never a match on its own.

## Capability rule
Control/dispatch only when proven: firmware below the auth cutoff, or the owner ticks
"LAN Developer Mode". Otherwise watch-only. Cloud dispatch stays parked. Guard: never publish
project_file unless gcode_state is IDLE/FINISH (or FAILED with no HMS). A start with no reply
must see gcode_state leave IDLE within 90 s, else the send fails.

## Real-hardware rules (A1 only; P1Ss and HellV0 read-only)
- Read-only probing any time. Anything that moves, heats, prints or writes: only after the
  owner writes "A1 go" (one go = one test), plate clear. Never touch a job Foreman didn't start.
- Foreman writes/deletes only in `/foreman/` (names `foreman-<md5>.gcode.3mf`, identical file
  reused). Anything else needs the owner's explicit OK.
- Never firmware-update, reset or calibration commands. Access code only in
  `test-printers.local.toml`.

## Slicer workflow (Orca -> Foreman -> A1)
Orca A1 profile (copy): Advanced mode -> Basic information -> Advanced -> "Use 3rd-party print
host" + "Use 3MF instead of G-code" -> Physical printer: OctoPrint host type, Foreman URL with
the A1's identifier, Foreman slicer API key. Upload -> Library; Upload and print -> Foreman
Send (slot match, guard, dispatch or queue). A virtual-Bambu-printer emulation (Bambuddy
style) is parked in future ideas.

## Steps
1. Probe - done.
2. Driver - #67: dispatch proven. Verified: camera + Send UI (headless, 7562ecc), job record
   (jobs 41, 42), pause and resume (printer replied `success` to both, state followed in 3 s and
   6 s), cancel (204, printer idle with `print_end: cancelled` in 4 s, job `cancelled`), and the
   foreman_progress deduction from the slot-2 spool (job 42: 9.63 g estimate x 0.17 = 1.64 g,
   spool 31 1000.0 g -> 998.36 g), and a print run to the end (job 43: `complete`, 2098 s, 9.63 g
   deducted from spool 31 = the estimate, 998.36 g -> 988.73 g, `print_finished` Attention item
   raised and left open). Jobs 41 and 42 had their plate gate opened 1-2 s after the end by a
   `POST /plate-cleared` of unknown origin; job 43's was not, and the endpoint now logs user and user
   agent. Still open: external holder.
   AMS slots take a spool assigned in Foreman (`printer_spool`, tool = slot; the printer is not
   told). A job stores the slot each file filament was sent to (`JobTool.slot`, from the start
   command's mapping, a manual pick included, never re-matched) and charges that slot's spool.
   A slot changed on the printer after the start is not tracked.
3. After the filament engine: AMS Lite identity, slot events, auto-assign, per-tray usage.
4. Later: P1Ss only if the owner moves them to Developer Mode or old firmware.
