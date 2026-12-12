//! What sits in each AMS slot, and what changed (docs/11 "identity"). Pure: the engine
//! that acts on it lives in `foreman-server`.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::{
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
