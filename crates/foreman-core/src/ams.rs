//! What sits in each AMS slot, and what changed (docs/11 "identity"). Pure: the engine
//! that acts on it lives in `foreman-server`.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::{
    driver::AmsSlotSetting,
    drivers::bambu_control::EXTERNAL_SLOT,
    events::PrinterStatus,
    filament::{hex_distance, materials_match, SpoolFacts, COLOUR_MATCH_DISTANCE},
};

/// The part of an AMS slot that says which filament is in it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Slot {
    pub loaded: bool,
    pub tray_uuid: Option<String>,
    pub material: Option<String>,
    /// `RRGGBB`.
    pub color: Option<String>,
}

/// The last known state of a printer's AMS slots.
pub type Slots = BTreeMap<u32, Slot>;

/// The AMS slots a status tells about. The external holder is left out: the printer
/// repeats whatever was last set on it, loaded or not.
pub fn slots_of(status: &PrinterStatus) -> Slots {
    status
        .tray_identity
        .iter()
        .filter(|i| i.slot != EXTERNAL_SLOT)
        .map(|i| {
            let tray = status.ams_trays.iter().find(|t| t.slot == i.slot);
            let slot = Slot {
                loaded: i.identity != "empty",
                tray_uuid: i.tray_uuid.clone(),
                material: tray.and_then(|t| t.material.clone()),
                color: tray.and_then(|t| t.color.clone()),
            };
            (i.slot, slot)
        })
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Change {
    /// Filament in a slot that was empty (or that was never seen before).
    Inserted,
    Removed,
    /// Another filament, or other settings, in a loaded slot.
    Changed,
}

/// What differs between the remembered slots and the ones just reported. A slot that
/// isn't reported is unchanged, never removed.
pub fn diff(before: &Slots, now: &Slots) -> Vec<(u32, Change)> {
    now.iter()
        .filter_map(|(&n, cur)| {
            let change = match before.get(&n) {
                Some(p) if p == cur => return None,
                Some(p) if p.loaded && cur.loaded => Change::Changed,
                Some(p) if p.loaded => Change::Removed,
                _ if cur.loaded => Change::Inserted,
                _ => return None,
            };
            Some((n, change))
        })
        .collect()
}

/// Is one of them carbon / glass filled ("PA-CF", "PLA CF")?
fn fibre(label: &str) -> (bool, bool) {
    let has = |f: &str| {
        label
            .split(['-', ' ', '+', '_'])
            .any(|p| p.eq_ignore_ascii_case(f))
    };
    (has("CF"), has("GF"))
}

/// The spool's material is the slot's: same family, and filled exactly when it is.
pub fn material_fits(spool: &SpoolFacts, material: &str) -> bool {
    let label = spool.material_label();
    spool.material.is_some()
        && materials_match(&label, material)
        && fibre(&label) == fibre(material)
}

/// The smallest distance between `colour` and any colour of the spool.
fn colour_gap(spool: &SpoolFacts, colour: &str) -> Option<f64> {
    spool
        .colours()
        .iter()
        .filter_map(|c| hex_distance(c, colour))
        .min_by(f64::total_cmp)
}

/// Could the spool already assigned to a slot be what is in it now? What one side
/// doesn't say (no type set, no colour recorded) doesn't count against it.
pub fn still_fits(spool: &SpoolFacts, slot: &Slot) -> bool {
    let material = slot
        .material
        .as_deref()
        .is_none_or(|m| spool.material.is_none() || material_fits(spool, m));
    let colour = slot
        .color
        .as_deref()
        .and_then(|c| colour_gap(spool, c))
        .is_none_or(|d| d <= COLOUR_MATCH_DISTANCE);
    material && colour
}

/// Spools that could be the third-party filament in a slot: in stock, not in another
/// slot (`taken`), of its material and close to its colour.
pub fn candidates<'a>(
    spools: &'a [SpoolFacts],
    material: Option<&str>,
    colour: Option<&str>,
    taken: &[i64],
) -> Vec<&'a SpoolFacts> {
    let (Some(material), Some(colour)) = (material, colour) else {
        return Vec::new();
    };
    spools
        .iter()
        .filter(|s| !s.archived && s.remaining_weight.is_none_or(|w| w > 0.0))
        .filter(|s| !taken.contains(&s.id))
        .filter(|s| material_fits(s, material))
        .filter(|s| colour_gap(s, colour).is_some_and(|d| d <= COLOUR_MATCH_DISTANCE))
        .collect()
}

/// Bambu's generic preset for a material: (base names, carbon filled, preset id, tray
/// type, lowest and highest nozzle temperature).
type Preset = (
    &'static [&'static str],
    bool,
    &'static str,
    &'static str,
    u32,
    u32,
);

const PRESETS: &[Preset] = &[
    (&["PLA"], false, "GFL99", "PLA", 190, 240),
    (&["PLA"], true, "GFL98", "PLA-CF", 190, 250),
    (&["PETG"], false, "GFG99", "PETG", 220, 270),
    (&["PETG"], true, "GFG98", "PETG-CF", 240, 270),
    (&["ABS"], false, "GFB99", "ABS", 240, 280),
    (&["ASA"], false, "GFB98", "ASA", 240, 280),
    (&["PC"], false, "GFC99", "PC", 260, 280),
    (
        &["PA", "PA6", "PA12", "NYLON"],
        false,
        "GFN99",
        "PA",
        260,
        300,
    ),
    (
        &["PA", "PA6", "PA12", "NYLON"],
        true,
        "GFN98",
        "PA-CF",
        260,
        300,
    ),
    (&["TPU"], false, "GFU99", "TPU", 200, 250),
    (&["PVA"], false, "GFS99", "PVA", 190, 240),
];

/// What to tell an AMS slot that holds `spool`. A material with no generic preset here,
/// or a spool with no colour, is an error saying so: nothing is guessed.
pub fn slot_setting(spool: &SpoolFacts, slot: u32) -> Result<AmsSlotSetting, String> {
    let label = spool.material_label();
    let color = spool.colours().into_iter().next();
    // The filament's own temperature widens the preset's range, never narrows it.
    let own = spool.extruder_temp.and_then(|t| u32::try_from(t).ok());
    let material = spool.material.as_deref();
    setting(&label, material, color, own, slot)
}

/// The generic setting that puts a slot back to what it reported ("PETG-CF", `RRGGBB`).
pub fn tray_setting(material: &str, color: &str, slot: u32) -> Result<AmsSlotSetting, String> {
    let color = color.to_owned();
    setting(material, Some(material), Some(color), None, slot)
}

fn setting(
    label: &str,
    material: Option<&str>,
    color: Option<String>,
    own: Option<u32>,
    slot: u32,
) -> Result<AmsSlotSetting, String> {
    let base = material
        .and_then(|m| m.split(['-', ' ', '+', '_']).find(|p| !p.is_empty()))
        .map(str::to_ascii_uppercase)
        .ok_or_else(|| "the spool has no material".to_owned())?;
    let (cf, gf) = fibre(label);
    let &(_, _, idx, tray_type, low, high) = PRESETS
        .iter()
        .find(|p| !gf && p.1 == cf && p.0.contains(&base.as_str()))
        .ok_or_else(|| format!("Foreman has no Bambu preset for {label}"))?;
    let color = color.ok_or_else(|| "the spool has no colour".to_owned())?;
    Ok(AmsSlotSetting {
        slot,
        tray_info_idx: idx.to_owned(),
        tray_type: tray_type.to_owned(),
        color,
        nozzle_temp_min: own.map_or(low, |t| low.min(t)),
        nozzle_temp_max: own.map_or(high, |t| high.max(t)),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn loaded(material: &str, color: &str) -> Slot {
        Slot {
            loaded: true,
            tray_uuid: None,
            material: Some(material.into()),
            color: Some(color.into()),
        }
    }

    fn spool(material: &str, modifier: Option<&str>, color: &str) -> SpoolFacts {
        SpoolFacts {
            material: Some(material.into()),
            modifier: modifier.map(Into::into),
            color_hex: Some(color.into()),
            ..Default::default()
        }
    }

    #[test]
    fn a_spool_becomes_its_generic_preset() {
        let mut s = spool("PETG", None, "0086d6");
        s.extruder_temp = Some(275);
        let got = slot_setting(&s, 1).expect("petg");
        assert_eq!(
            (got.tray_info_idx.as_str(), got.tray_type.as_str()),
            ("GFG99", "PETG")
        );
        assert_eq!(got.color, "0086D6");
        assert_eq!((got.nozzle_temp_min, got.nozzle_temp_max), (220, 275));
        let cf = slot_setting(&spool("PA12", Some("CF"), "000000"), 0).expect("pa-cf");
        assert_eq!(cf.tray_type, "PA-CF");
        let plus = slot_setting(&spool("PLA+", None, "FFFFFF"), 0).expect("pla+");
        assert_eq!(plus.tray_type, "PLA");
        assert!(slot_setting(&spool("PETG", Some("GF"), "000000"), 0).is_err());
        assert!(slot_setting(&spool("PEEK", None, "000000"), 0).is_err());
        assert!(slot_setting(&spool("PLA", None, ""), 0).is_err());
    }

    #[test]
    fn diff_tells_insert_remove_change_and_ignores_absent_slots() {
        let before = Slots::from([
            (0, loaded("PLA", "FFFFFF")),
            (1, loaded("PLA", "000000")),
            (2, Slot::default()),
            (3, loaded("PETG", "FF0000")),
        ]);
        let now = Slots::from([
            (0, loaded("PLA", "FFFFFF")),
            (1, Slot::default()),
            (2, loaded("PLA", "00FF00")),
            (4, loaded("PLA", "00FF00")),
            (5, Slot::default()),
        ]);
        assert_eq!(
            diff(&before, &now),
            vec![
                (1, Change::Removed),
                (2, Change::Inserted),
                (4, Change::Inserted)
            ]
        );
        let other = Slots::from([(3, loaded("PETG", "0000FF"))]);
        assert_eq!(diff(&before, &other), vec![(3, Change::Changed)]);
    }

    #[test]
    fn fibre_filled_only_fits_fibre_filled() {
        assert!(material_fits(&spool("PA12", Some("CF"), "000000"), "PA-CF"));
        assert!(!material_fits(&spool("PA12", None, "000000"), "PA-CF"));
        assert!(!material_fits(&spool("PLA", Some("CF"), "000000"), "PLA"));
        assert!(material_fits(&spool("PLA", Some("Silk"), "000000"), "PLA"));
    }

    #[test]
    fn an_assigned_spool_stays_while_material_and_colour_fit() {
        let s = spool("PLA", None, "FFFFFF");
        assert!(still_fits(&s, &loaded("PLA", "F0F0F0")));
        assert!(!still_fits(&s, &loaded("PETG", "FFFFFF")));
        assert!(!still_fits(&s, &loaded("PLA", "000000")));
        let unset = Slot {
            loaded: true,
            ..Default::default()
        };
        assert!(still_fits(&s, &unset));
    }
}
