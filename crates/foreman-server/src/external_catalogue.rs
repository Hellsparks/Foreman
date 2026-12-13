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
    /// A filament in the inventory that is this entry.
    #[ts(type = "number | null")]
    pub filament_id: Option<i64>,
}

#[derive(Debug, Clone, Serialize, TS)]
#[ts(export)]
pub struct ExternalResults {
    /// What the catalogue is called ("SpoolmanDB").
    pub source: String,
    /// Matches in all, not only in `items`.
    pub total: u32,
    pub items: Vec<ExternalHit>,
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
        let (found, total) = loaded.search_with_sizes(&query, PAGE, offset);
        let items: Vec<ExternalHit> = found.into_iter().map(|f| hit(f, &defaults)).collect();
        (total, items)
    })
    .await
    .map_err(|e| AppError::Internal(format!("catalogue search: {e}")))?;

    if !items.is_empty() {
        let inventory = filaments::all_filaments(sm).await?;
        for item in &mut items {
            item.filament_id = owned(item, &inventory);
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
