//! "Start from catalogue": SpoolmanDB entries (`spoolman_rs::catalogue`) turned into
//! what Foreman's filament form holds — base material plus modifiers, colour kind, sizes —
//! and marked with the filament already in the inventory, if any.

use std::collections::HashMap;

use foreman_core::{error::AppError, materials};
use serde::Serialize;
use spoolman_rs::{
    catalogue::{ExternalFilament, ExternalMaterial},
    models::FilamentResponse,
};
use ts_rs::TS;

use crate::{
    filaments::{self, ColourKind},
    spools::Spoolman,
};

/// Results per page.
const PAGE: usize = 20;

#[derive(Debug, Clone, Serialize, TS)]
#[ts(export)]
pub struct ExternalHit {
    pub id: String,
    pub vendor: String,
    pub name: String,
    /// Base material ("PETG").
    pub material: String,
    pub modifiers: Vec<String>,
    pub colour_kind: ColourKind,
    /// `RRGGBB`; empty when the catalogue has none.
    pub colours: Vec<String>,
    pub diameter: f64,
    /// Net weight of a spool, g.
    pub weight: f64,
    pub spool_weight: Option<f64>,
    pub density: f64,
    #[ts(type = "number | null")]
    pub extruder_temp: Option<i64>,
    #[ts(type = "number | null")]
    pub bed_temp: Option<i64>,
    /// The tag built into the spool ("NFC", "RFID"), when the entry is that variant.
    pub tag: Option<String>,
    /// "plastic", "cardboard" or "metal".
    pub spool_type: Option<String>,
    /// A filament in the inventory that is this entry.
    #[ts(type = "number | null")]
    pub filament_id: Option<i64>,
}

/// One filament and the ways it is sold (spool size, diameter, tag): one result row.
#[derive(Debug, Clone, Serialize, TS)]
#[ts(export)]
pub struct ExternalGroup {
    /// The first variant's id.
    pub id: String,
    /// The name without "(NFC)".
    pub name: String,
    /// Never empty; untagged first, then by diameter and net weight.
    pub variants: Vec<ExternalHit>,
}

#[derive(Debug, Clone, Serialize, TS)]
#[ts(export)]
pub struct ExternalResults {
    /// What the catalogue is called ("SpoolmanDB").
    pub source: String,
    /// Filaments that match in all, not only those in `items`.
    pub total: u32,
    pub items: Vec<ExternalGroup>,
}

/// "Jet Black (NFC)" → ("Jet Black", Some("NFC")).
fn split_tag(name: &str) -> (&str, Option<&'static str>) {
    let name = name.trim();
    for (suffix, tag) in [("(nfc)", "NFC"), ("(rfid)", "RFID")] {
        let Some(at) = name.len().checked_sub(suffix.len()) else {
            continue;
        };
        if name
            .get(at..)
            .is_some_and(|end| end.eq_ignore_ascii_case(suffix))
        {
            return (name[..at].trim_end(), Some(tag));
        }
    }
    (name, None)
}

/// What makes two entries the same filament: everything but the spool it comes on.
fn same_filament(f: &ExternalFilament) -> String {
    let colours = f.color_hexes.as_deref().unwrap_or_default().join(",");
    format!(
        "{}\u{1f}{}\u{1f}{}\u{1f}{}\u{1f}{colours}\u{1f}{:?}\u{1f}{:?}\u{1f}{:?}\u{1f}{}{}",
        f.manufacturer,
        split_tag(&f.name).0,
        f.material,
        f.color_hex.as_deref().unwrap_or_default(),
        f.multi_color_direction,
        f.finish,
        f.pattern,
        f.translucent,
        f.glow,
    )
    .to_lowercase()
}

/// Entries grouped by filament, in the order each filament first appears.
fn group<'a>(found: &[&'a ExternalFilament]) -> Vec<Vec<&'a ExternalFilament>> {
    let mut at: HashMap<String, usize> = HashMap::new();
    let mut groups: Vec<Vec<&ExternalFilament>> = Vec::new();
    for f in found {
        let i = *at.entry(same_filament(f)).or_insert(groups.len());
        match groups.get_mut(i) {
            Some(g) => g.push(f),
            None => groups.push(vec![f]),
        }
    }
    for g in &mut groups {
        g.sort_by(|a, b| {
            split_tag(&a.name)
                .1
                .cmp(&split_tag(&b.name).1)
                .then(a.diameter.total_cmp(&b.diameter))
                .then(a.weight.total_cmp(&b.weight))
        });
    }
    groups
}

/// Split the catalogue's material ("PETG-CF", "ABS+MATTE") into base and modifiers.
fn base_material(raw: &str) -> (String, Vec<String>) {
    let raw = raw.trim();
    if let Some(info) = materials::material_info(raw) {
        return (info.name, Vec::new());
    }
    let Some((head, rest)) = raw.split_once(['-', '+']) else {
        return (raw.to_owned(), Vec::new());
    };
    // A blend of two bases ("PC+ABS") is its own material.
    if materials::material_info(head).is_some() && materials::material_info(rest).is_some() {
        return (raw.to_owned(), Vec::new());
    }
    // "PLA+WOOD" is PLA+ with a filler, not PLA with "+WOOD".
    for (at, _) in raw
        .match_indices(['-', '+'])
        .collect::<Vec<_>>()
        .iter()
        .rev()
    {
        let end = if raw[*at..].starts_with('+') {
            at + 1
        } else {
            *at
        };
        if let Some(info) = materials::material_info(&raw[..end]) {
            let rest = raw[end..].trim_start_matches(['-', '+']);
            return (info.name, materials::split_modifiers(rest));
        }
    }
    (head.to_owned(), materials::split_modifiers(rest))
}

fn hex6(c: &str) -> Option<String> {
    let c = c.trim().trim_start_matches('#').get(..6)?;
    c.chars()
        .all(|c| c.is_ascii_hexdigit())
        .then(|| c.to_ascii_uppercase())
}

fn hit(f: &ExternalFilament, defaults: &HashMap<String, ExternalMaterial>) -> ExternalHit {
    let (material, mut modifiers) = base_material(&f.material);
    let mut add = |m: &str| {
        if !modifiers.iter().any(|x| x.eq_ignore_ascii_case(m)) {
            modifiers.push(m.to_owned());
        }
    };
    if f.finish.as_deref() == Some("matte") {
        add("Matte");
    }
    match f.pattern.as_deref() {
        Some("sparkle") => add("Glitter"),
        Some("marble") => add("Marble"),
        _ => {}
    }
    if f.translucent {
        add("Translucent");
    }
    if f.glow {
        add("Glow");
    }

    let multi: Vec<String> = f
        .color_hexes
        .iter()
        .flatten()
        .filter_map(|c| hex6(c))
        .collect();
    let (colour_kind, colours) = if multi.len() > 1 {
        let kind = if f.multi_color_direction.as_deref() == Some("coaxial") {
            ColourKind::Coaxial
        } else {
            ColourKind::Longitudinal
        };
        let max = kind.range().1;
        (kind, multi.into_iter().take(max).collect())
    } else {
        let one = f.color_hex.as_deref().and_then(hex6);
        (
            ColourKind::Single,
            one.or_else(|| multi.into_iter().next())
                .into_iter()
                .collect(),
        )
    };

    let default = defaults.get(&f.material);
    ExternalHit {
        id: f.id.clone(),
        vendor: f.manufacturer.clone(),
        name: f.name.clone(),
        material,
        modifiers,
        colour_kind,
        colours,
        diameter: f.diameter,
        weight: f.weight,
        spool_weight: f.spool_weight,
        density: f.density,
        extruder_temp: f.extruder_temp.or(default.and_then(|d| d.extruder_temp)),
        bed_temp: f.bed_temp.or(default.and_then(|d| d.bed_temp)),
        tag: split_tag(&f.name).1.map(str::to_owned),
        spool_type: f.spool_type.clone(),
        filament_id: None,
    }
}

/// The inventory filament that is `hit`: linked by id, else same vendor, name,
/// material and size.
fn owned(hit: &ExternalHit, inventory: &[FilamentResponse]) -> Option<i64> {
    let same =
        |a: Option<&str>, b: &str| a.is_some_and(|a| a.trim().eq_ignore_ascii_case(b.trim()));
    inventory
        .iter()
        .find(|f| f.external_id.as_deref() == Some(hit.id.as_str()))
        .or_else(|| {
            inventory.iter().find(|f| {
                same(f.vendor.as_ref().map(|v| v.name.as_str()), &hit.vendor)
                    && same(f.name.as_deref(), &hit.name)
                    && same(f.material.as_deref(), &hit.material)
                    && (f.diameter - hit.diameter).abs() < 0.01
                    && f.weight.is_none_or(|w| (w - hit.weight).abs() < 0.5)
            })
        })
        .map(|f| f.id)
}

pub async fn search(
    sm: &Spoolman,
    query: &str,
    offset: usize,
) -> Result<ExternalResults, AppError> {
    let catalogue = sm.catalogue.clone();
    let source = catalogue.name().to_owned();
    let query = query.to_owned();
    let (total, mut items) = tokio::task::spawn_blocking(move || {
        let loaded = catalogue.loaded();
        let defaults: HashMap<String, ExternalMaterial> =
            serde_json::from_slice::<Vec<ExternalMaterial>>(&loaded.materials_json)
                .unwrap_or_default()
                .into_iter()
                .map(|m| (m.material.clone(), m))
                .collect();
        // All matches, then group: a page is a number of filaments, not of entries.
        let (found, _) = loaded.search_with_sizes(&query, usize::MAX, 0);
        let groups = group(&found);
        let items: Vec<ExternalGroup> = groups
            .iter()
            .skip(offset)
            .take(PAGE)
            .filter_map(|g| {
                let first = g.first()?;
                Some(ExternalGroup {
                    id: first.id.clone(),
                    name: split_tag(&first.name).0.to_owned(),
                    variants: g.iter().map(|f| hit(f, &defaults)).collect(),
                })
            })
            .collect();
        (groups.len(), items)
    })
    .await
    .map_err(|e| AppError::Internal(format!("catalogue search: {e}")))?;

    if !items.is_empty() {
        let inventory = filaments::all_filaments(sm).await?;
        for variant in items.iter_mut().flat_map(|g| &mut g.variants) {
            variant.filament_id = owned(variant, &inventory);
        }
    }
    Ok(ExternalResults {
        source,
        total: u32::try_from(total).unwrap_or(u32::MAX),
        items,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(name: &str, weight: f64, colour: &str) -> ExternalFilament {
        ExternalFilament {
            id: format!("{name}-{weight}-{colour}"),
            manufacturer: "Prusament".into(),
            name: name.into(),
            material: "PLA".into(),
            density: 1.24,
            weight,
            spool_weight: None,
            spool_type: None,
            diameter: 1.75,
            color_hex: Some(colour.into()),
            color_hexes: None,
            extruder_temp: None,
            bed_temp: None,
            finish: None,
            multi_color_direction: None,
            pattern: None,
            translucent: false,
            glow: false,
        }
    }

    #[test]
    fn spool_variants_are_one_filament() {
        let all = [
            entry("Jet Black (NFC)", 2000.0, "24292A"),
            entry("Galaxy Black", 1000.0, "3D3E3D"),
            entry("Jet Black", 2000.0, "24292A"),
            entry("Jet Black (NFC)", 1000.0, "24292A"),
            entry("Jet Black", 1000.0, "24292A"),
            entry("Jet Black", 1000.0, "000000"),
        ];
        let found: Vec<&ExternalFilament> = all.iter().collect();
        let groups: Vec<Vec<(&str, f64)>> = group(&found)
            .iter()
            .map(|g| g.iter().map(|f| (f.name.as_str(), f.weight)).collect())
            .collect();
        assert_eq!(
            groups,
            [
                vec![
                    ("Jet Black", 1000.0),
                    ("Jet Black", 2000.0),
                    ("Jet Black (NFC)", 1000.0),
                    ("Jet Black (NFC)", 2000.0),
                ],
                vec![("Galaxy Black", 1000.0)],
                // Another colour is another filament.
                vec![("Jet Black", 1000.0)],
            ]
        );
        assert_eq!(split_tag("Blue (RFID)"), ("Blue", Some("RFID")));
        assert_eq!(
            split_tag("Blue (PANTONE 286)"),
            ("Blue (PANTONE 286)", None)
        );
    }

    #[test]
    fn materials_split_into_base_and_modifiers() {
        let split = |s: &str| {
            let (b, m) = base_material(s);
            (b, m.join(" "))
        };
        let want = |b: &str, m: &str| (b.to_owned(), m.to_owned());
        assert_eq!(split("PLA+"), want("PLA+", ""));
        assert_eq!(split("PETG-CF"), want("PETG", "CF"));
        assert_eq!(split("ABS+MATTE"), want("ABS", "Matte"));
        assert_eq!(split("TPU-95A"), want("TPU", "95A"));
        assert_eq!(split("PLA+WOOD"), want("PLA+", "WOOD"));
        assert_eq!(split("PC+ABS"), want("PC+ABS", ""));
        assert_eq!(split("PA6-GF"), want("PA6", "GF"));
        assert_eq!(split("GREENTEC"), want("GREENTEC", ""));
    }
}
