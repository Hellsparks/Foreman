//! "Start from catalogue": SpoolmanDB entries (`spoolman_rs::catalogue`) turned into
//! what Foreman's filament form holds — base material plus modifiers, colour kind, sizes —
//! and marked with the filament already in the inventory, if any.

use std::{collections::HashMap, sync::Arc};

use foreman_core::{error::AppError, materials};
use serde::Serialize;
use spoolman_rs::{
    catalogue::{ExternalFilament, ExternalMaterial, Loaded},
    models::FilamentResponse,
};
use ts_rs::TS;

use crate::{
    filaments::{self, ColourKind},
    ofd::{self, CatalogueSources, Ofd},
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
    /// The catalogue it is from.
    pub source: String,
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
    /// The catalogues that list this filament.
    pub sources: Vec<String>,
}

#[derive(Debug, Clone, Serialize, TS)]
#[ts(export)]
pub struct ExternalResults {
    /// The catalogues searched (those switched on).
    pub sources: Vec<String>,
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
        sort_variants(g);
    }
    groups
}

fn sort_variants(g: &mut [&ExternalFilament]) {
    g.sort_by(|a, b| {
        split_tag(&a.name)
            .1
            .cmp(&split_tag(&b.name).1)
            .then(a.diameter.total_cmp(&b.diameter))
            .then(a.weight.total_cmp(&b.weight))
    });
}

/// What two catalogues agree on: vendor, base material, and the words of the colour and
/// line names (with the finish words a source keeps elsewhere). Their hex values differ
/// too much to compare.
fn name_key(f: &ExternalFilament) -> String {
    let alnum = |s: &str| {
        s.chars()
            .filter(|c| c.is_alphanumeric())
            .flat_map(char::to_lowercase)
            .collect::<String>()
    };
    // Fillers, silk and matte make a different product. Glitter, marble, glow and
    // translucency are flagged by one source and not the other (a colour that has them
    // says so in its name), so those flags are not compared.
    let (base, mut modifiers) = base_material(&f.material);
    modifiers.extend(f.finish.iter().filter(|x| *x != "glossy").cloned());
    let name = split_tag(&f.name)
        .0
        .to_lowercase()
        .replace("carbon fiber", "cf")
        .replace("carbon fibre", "cf")
        .replace("glass fiber", "gf")
        .replace("glass fibre", "gf")
        .replace(['™', '®'], " ");
    let vendor = alnum(&f.manufacturer);
    let skip = [alnum(&base), "filament".to_owned()];
    let words = |s: &str| {
        s.split(|c: char| !c.is_alphanumeric() && c != '+')
            .filter(|w| !w.is_empty())
            .map(str::to_lowercase)
            .collect::<Vec<_>>()
    };
    let mut tokens: Vec<String> = words(&name)
        .into_iter()
        .chain(modifiers.iter().flat_map(|m| words(m)))
        .filter(|w| !skip.contains(&alnum(w)) && alnum(w) != vendor)
        .map(|w| match w.as_str() {
            "transparent" => "translucent".to_owned(),
            "sparkle" => "glitter".to_owned(),
            "grey" => "gray".to_owned(),
            _ => w,
        })
        .collect();
    tokens.sort();
    tokens.dedup();
    format!(
        "{vendor}\u{1f}{}\u{1f}{}",
        base.to_lowercase(),
        tokens.join(" ")
    )
}

/// A result row before it is turned into what the UI gets.
struct Row<'a> {
    variants: Vec<&'a ExternalFilament>,
    /// Also listed in the Open Filament Database (its duplicate sizes are not repeated).
    in_ofd: bool,
}

/// SpoolmanDB's rows, with the Open Filament Database's entries joined onto the filament
/// they match (only sizes SpoolmanDB lacks are added), then what only it has.
fn merge<'a>(spoolmandb: &[&'a ExternalFilament], ofd: &[&'a ExternalFilament]) -> Vec<Row<'a>> {
    let mut rows: Vec<Row> = group(spoolmandb)
        .into_iter()
        .map(|variants| Row {
            variants,
            in_ofd: false,
        })
        .collect();
    let mut known: HashMap<String, usize> = HashMap::new();
    for (i, row) in rows.iter().enumerate() {
        if let Some(first) = row.variants.first() {
            known.entry(name_key(first)).or_insert(i);
        }
    }
    let mut only = Vec::new();
    for f in ofd {
        let Some(row) = known.get(&name_key(f)).and_then(|i| rows.get_mut(*i)) else {
            only.push(*f);
            continue;
        };
        row.in_ofd = true;
        let refill = |f: &ExternalFilament| f.spool_type.as_deref() == Some("refill");
        let listed = row.variants.iter().any(|v| {
            (v.diameter - f.diameter).abs() < 0.01
                && (v.weight - f.weight).abs() < 0.5
                && refill(v) == refill(f)
        });
        if !listed {
            row.variants.push(f);
        }
    }
    for row in &mut rows {
        sort_variants(&mut row.variants);
    }
    rows.extend(group(&only).into_iter().map(|variants| Row {
        variants,
        in_ofd: true,
    }));
    rows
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
        source: source_of(f).to_owned(),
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

fn source_of(f: &ExternalFilament) -> &'static str {
    if f.id.starts_with(ofd::ID_PREFIX) {
        ofd::NAME
    } else {
        "SpoolmanDB"
    }
}

pub async fn search(
    sm: &Spoolman,
    ofd: &Arc<Ofd>,
    enabled: CatalogueSources,
    query: &str,
    offset: usize,
) -> Result<ExternalResults, AppError> {
    let catalogue = sm.catalogue.clone();
    let ofd = ofd.clone();
    let query = query.to_owned();
    let mut sources = Vec::new();
    if enabled.spoolmandb {
        // `EXTERNAL_DB_NAME` renames it, as upstream's does.
        sources.push(catalogue.name().to_owned());
    }
    if enabled.ofd {
        sources.push(ofd::NAME.to_owned());
    }
    let first_source = catalogue.name().to_owned();
    let (total, mut items) = tokio::task::spawn_blocking(move || {
        let spoolmandb = enabled.spoolmandb.then(|| catalogue.loaded());
        let open = enabled.ofd.then(|| ofd.loaded()).flatten();
        let defaults: HashMap<String, ExternalMaterial> = spoolmandb
            .as_ref()
            .and_then(|l| serde_json::from_slice::<Vec<ExternalMaterial>>(&l.materials_json).ok())
            .unwrap_or_default()
            .into_iter()
            .map(|m| (m.material.clone(), m))
            .collect();
        // All matches, then group: a page is a number of filaments, not of entries.
        fn found<'a>(l: &'a Option<Arc<Loaded>>, query: &str) -> Vec<&'a ExternalFilament> {
            l.as_ref()
                .map(|l| l.search_with_sizes(query, usize::MAX, 0).0)
                .unwrap_or_default()
        }
        let rows = merge(&found(&spoolmandb, &query), &found(&open, &query));
        let items: Vec<ExternalGroup> = rows
            .iter()
            .skip(offset)
            .take(PAGE)
            .filter_map(|row| {
                let first = row.variants.first()?;
                let variants: Vec<ExternalHit> = row
                    .variants
                    .iter()
                    .map(|f| {
                        let mut h = hit(f, &defaults);
                        if h.source != ofd::NAME {
                            h.source.clone_from(&first_source);
                        }
                        h
                    })
                    .collect();
                let mut listed: Vec<String> = Vec::new();
                for v in &variants {
                    if !listed.contains(&v.source) {
                        listed.push(v.source.clone());
                    }
                }
                if row.in_ofd && !listed.iter().any(|s| s == ofd::NAME) {
                    listed.push(ofd::NAME.to_owned());
                }
                listed.sort_by_key(|s| s == ofd::NAME);
                Some(ExternalGroup {
                    id: first.id.clone(),
                    name: split_tag(&first.name).0.to_owned(),
                    variants,
                    sources: listed,
                })
            })
            .collect();
        (rows.len(), items)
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
        sources,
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
    fn the_two_catalogues_share_a_row_per_filament() {
        let from = |id: &str, name: &str, weight: f64| {
            let mut e = entry(name, weight, "000000");
            e.id = id.into();
            e
        };
        let spoolmandb = [from("a", "Jet Black", 1000.0)];
        let mut matte = from("ofd:3", "Jet Black", 1000.0);
        matte.finish = Some("matte".into());
        let ofd = [
            from("ofd:1", "Jet Black", 1000.0), // the same spool: not repeated
            from("ofd:2", "Jet Black", 250.0),  // a size SpoolmanDB lacks
            matte,                              // another filament
        ];
        let rows = merge(
            &spoolmandb.iter().collect::<Vec<_>>(),
            &ofd.iter().collect::<Vec<_>>(),
        );
        let got: Vec<(Vec<&str>, bool)> = rows
            .iter()
            .map(|r| (r.variants.iter().map(|f| f.id.as_str()).collect(), r.in_ofd))
            .collect();
        assert_eq!(got, [(vec!["ofd:2", "a"], true), (vec!["ofd:3"], true)]);
        // Where one source says it in the material and the other in the name.
        let mut silk = from("b", "Silk Grey", 1000.0);
        silk.material = "PLA".into();
        let mut silk_ofd = from("ofd:4", "Silk Gray", 1000.0);
        silk_ofd.material = "PLA-SILK".into();
        assert_eq!(name_key(&silk), name_key(&silk_ofd));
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
