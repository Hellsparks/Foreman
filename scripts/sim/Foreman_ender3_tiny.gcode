; Foreman test print for Ender3-sim (Marlin simulator, runs in real time) - about 1.5 minutes,
; most of it heating. Low temperatures to keep the heat-up short.
; estimated printing time (normal mode) = 1m 30s
; filament used [mm] = 80.0
; filament_type = PLA
; Extrusion Foreman should count: 2 layers x 4 x 10 mm = 80, retract/unretract net 0,
; final retract -2 -> 78.0 mm.
M140 S40
M104 S175
G28
M190 S40
M109 S175
G90
M83
G92 E0
G1 Z0.3 F600
G1 X100 Y100 F6000
; LAYER:0
G1 X140 Y100 E10 F1500
G1 X140 Y140 E10
G1 X100 Y140 E10
G1 X100 Y100 E10
G1 E-1 F1800
G1 Z0.6 F600
G1 E1 F1800
; LAYER:1
G1 X140 Y100 E10 F1500
G1 X140 Y140 E10
G1 X100 Y140 E10
G1 X100 Y100 E10
G1 E-2 F1800
G1 Z20 F600
M104 S0
M140 S0
M107
