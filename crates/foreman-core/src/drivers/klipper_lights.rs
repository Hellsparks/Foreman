//! Klipper lights: RGB(W) LED chains and light pins (pure, no I/O).
//!
//! Klipper status reference: `led`, `neopixel`, `dotstar`, `pca9533`, `pca9632`
//! objects report `color_data` (one `[r, g, b, w]` per LED, 0..1); `output_pin`
//! reports `value` (0..1). G-code: `SET_LED LED=<name> RED= GREEN= BLUE= WHITE=`
//! and `SET_PIN PIN=<name> VALUE=` (Klipper G-Codes reference).

use serde_json::Value;

use crate::error::AppError;
use crate::events::LightReading;

/// Klipper object types that are RGB(W) LED chains.
const LED_PREFIXES: [&str; 5] = ["led ", "neopixel ", "dotstar ", "pca9533 ", "pca9632 "];

/// An `output_pin` counts as a light when its name says so.
fn pin_is_light(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    ["light", "led", "lamp"].iter().any(|w| n.contains(w))
}

/// The light objects in a `printer.objects.list` answer. Names starting with `_`
/// are hidden by Klipper convention.
pub fn light_objects(objects_list: &Value) -> Vec<String> {
    objects_list
        .get("objects")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .filter(|o| match short(o) {
            Some((kind, name)) if !name.starts_with('_') => {
                kind != "output_pin" || pin_is_light(name)
            }
            _ => false,
        })
        .map(str::to_owned)
        .collect()
}

/// `"neopixel caselight"` → `("neopixel", "caselight")`, for the light types only.
fn short(object: &str) -> Option<(&str, &str)> {
    let (kind, name) = object.split_once(' ')?;
    let known = LED_PREFIXES.iter().any(|p| p.trim_end() == kind) || kind == "output_pin";
    (known && !name.is_empty()).then_some((kind, name))
}

/// The fields to subscribe to for a light object.
pub fn fields(object: &str) -> &'static [&'static str] {
    if object.starts_with("output_pin ") {
        &["value"]
    } else {
        &["color_data"]
    }
}

/// What a light object last reported.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct KlipperLight {
    /// First LED of the chain, `[r, g, b, w]`.
    pub color: Option<[f64; 4]>,
    /// `output_pin` value.
    pub value: Option<f64>,
}

impl KlipperLight {
    /// Merge a status update for this object.
    pub fn merge(&mut self, v: &Value) {
        if let Some(first) = v
            .get("color_data")
            .and_then(Value::as_array)
            .and_then(|a| a.first())
            .and_then(Value::as_array)
        {
            let c = |i: usize| first.get(i).and_then(Value::as_f64).unwrap_or(0.0);
            self.color = Some([c(0), c(1), c(2), c(3)]);
        }
        if let Some(x) = v.get("value").and_then(Value::as_f64) {
            self.value = Some(x);
        }
    }
}

/// The reading the UI shows.
pub fn reading(object: &str, l: &KlipperLight) -> LightReading {
    let (kind, name) = short(object).unwrap_or(("", object));
    let rgb = kind != "output_pin";
    let on = match (rgb, l.color, l.value) {
        (true, Some(c), _) => c.iter().any(|x| *x > 0.0),
        (false, _, Some(v)) => v > 0.0,
        _ => false,
    };
    LightReading {
        node: object.to_owned(),
        label: name.replace('_', " "),
        mode: if on { "on" } else { "off" }.to_owned(),
        rgb,
        color: l.color.filter(|_| rgb).map(|c| {
            // White-only light on a W channel: show it as white.
            let (r, g, b) = if c[..3].iter().all(|x| *x == 0.0) && c[3] > 0.0 {
                (c[3], c[3], c[3])
            } else {
                (c[0], c[1], c[2])
            };
            let byte = |x: f64| (x.clamp(0.0, 1.0) * 255.0).round() as u8;
            format!("{:02X}{:02X}{:02X}", byte(r), byte(g), byte(b))
        }),
    }
}

/// `RRGGBB` → 0..1 channels.
fn parse_hex(hex: &str) -> Result<[f64; 3], AppError> {
    let h = hex.trim().trim_start_matches('#');
    let bad = || AppError::InvalidInput(format!("not a colour: {hex:?}"));
    if h.len() != 6 || !h.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(bad());
    }
    let ch = |i: usize| {
        u8::from_str_radix(h.get(i..i + 2).ok_or_else(bad)?, 16)
            .map(|v| f64::from(v) / 255.0)
            .map_err(|_| bad())
    };
    Ok([ch(0)?, ch(2)?, ch(4)?])
}

/// The G-code that sets `object` (a full Klipper object name from [`light_objects`]).
/// RGB lights: `color` scaled by `brightness`; without a colour, on is white (or the
/// colour it had) and off is dark.
pub fn gcode(
    object: &str,
    brightness: f64,
    color: Option<&str>,
    known: Option<&KlipperLight>,
) -> Result<String, AppError> {
    let (kind, name) =
        short(object).ok_or_else(|| AppError::InvalidInput(format!("not a light: {object:?}")))?;
    // The name goes into G-code: Klipper section names only.
    if !name
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    {
        return Err(AppError::InvalidInput(format!("light name {name:?}")));
    }
    let b = brightness.clamp(0.0, 1.0);
    if kind == "output_pin" {
        return Ok(format!("SET_PIN PIN={name} VALUE={b:.2}"));
    }
    let [r, g, bl, w] = match color {
        Some(hex) => {
            let [r, g, bl] = parse_hex(hex)?;
            [r, g, bl, 0.0]
        }
        None => match known
            .and_then(|k| k.color)
            .filter(|c| c.iter().any(|x| *x > 0.0))
        {
            // Off → on again without a colour: keep a colour that is still set.
            Some(c) if b > 0.0 => c,
            _ => [1.0, 1.0, 1.0, 0.0],
        },
    };
    Ok(format!(
        "SET_LED LED={name} RED={:.3} GREEN={:.3} BLUE={:.3} WHITE={:.3}",
        r * b,
        g * b,
        bl * b,
        w * b
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn finds_led_chains_and_light_pins_only() {
        let list = json!({"objects": ["neopixel caselight", "led status", "output_pin caselight",
            "output_pin beeper", "neopixel _hidden", "extruder", "gcode_macro LIGHTS_ON"]});
        assert_eq!(
            light_objects(&list),
            vec!["neopixel caselight", "led status", "output_pin caselight"]
        );
        assert_eq!(fields("output_pin caselight"), &["value"]);
        assert_eq!(fields("neopixel caselight"), &["color_data"]);
    }

    #[test]
    fn readings_show_state_and_colour() {
        let mut l = KlipperLight::default();
        l.merge(&json!({"color_data": [[1.0, 0.5, 0.0, 0.0], [0.0, 0.0, 0.0, 0.0]]}));
        let r = reading("neopixel case_light", &l);
        assert_eq!(
            (r.label.as_str(), r.mode.as_str(), r.rgb),
            ("case light", "on", true)
        );
        assert_eq!(r.color.as_deref(), Some("FF8000"));
        let mut p = KlipperLight::default();
        p.merge(&json!({"value": 0.0}));
        let r = reading("output_pin caselight", &p);
        assert_eq!((r.mode.as_str(), r.rgb, r.color), ("off", false, None));
    }

    #[test]
    fn gcode_for_pins_and_leds() {
        assert_eq!(
            gcode("output_pin caselight", 1.0, None, None).unwrap(),
            "SET_PIN PIN=caselight VALUE=1.00"
        );
        assert_eq!(
            gcode("neopixel case", 0.5, Some("FF0000"), None).unwrap(),
            "SET_LED LED=case RED=0.500 GREEN=0.000 BLUE=0.000 WHITE=0.000"
        );
        assert_eq!(
            gcode("neopixel case", 0.0, None, None).unwrap(),
            "SET_LED LED=case RED=0.000 GREEN=0.000 BLUE=0.000 WHITE=0.000"
        );
        assert!(gcode("neopixel case", 1.0, Some("red"), None).is_err());
        assert!(gcode("extruder", 1.0, None, None).is_err());
        assert!(gcode("neopixel a\nM112", 1.0, None, None).is_err());
    }
}
