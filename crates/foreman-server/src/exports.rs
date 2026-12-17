//! Exports + swatches (task 5.5, W11): reads Spoolman, hands the data to the
//! pure generators in `foreman_core::exports` and `foreman_swatch`.

pub use foreman_core::library::swatches::swatch_filament_of;
use foreman_core::library::swatches::SWATCH_TAG;
use foreman_core::{
    error::AppError,
    exports::{self as ex, ExportFilament, HueForgeSkipped, OrcaProfileInfo},
    materials,
};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::{
    calibration::orca_text,
    filaments::{self, FilamentRow},
    spools::{self, Spoolman},
};

/// Every filament (or the ids asked for, in that order) flattened for export.
pub async fn export_filaments(
    sm: &Spoolman,
    ids: Option<&[i64]>,
) -> Result<Vec<(FilamentRow, ExportFilament)>, AppError> {
    let rows = filaments::filaments(sm).await?;
    let raw = filaments::all_filaments(sm).await?;
    let spools = spools::all(sm, false).await?;
    let one = |f: &FilamentRow| {
        let r = raw.iter().find(|r| r.id == f.id);
        let owned = spools.iter().any(|s| {
            s.filament_id == f.id && !s.archived && s.remaining_weight.is_none_or(|w| w > 0.0)
        });
        ExportFilament {
            id: f.id,
            name: f.name.clone(),
            vendor: f.vendor.clone(),
            material: f.material.clone(),
            modifiers: f.modifiers.clone(),
            colours: f.colours.clone(),
            density: f.density,
            diameter: f.diameter,
            extruder_temp: f.extruder_temp,
            bed_temp: f.bed_temp,
            price: f.price,
            weight: f.weight,
            orca_config: r.and_then(|r| orca_text(&r.extra)),
            hue_td: f.hue_td,
            owned,
        }
    };
    match ids {
        None => Ok(rows.iter().map(|f| (f.clone(), one(f))).collect()),
        Some(ids) => {
            let mut out = Vec::with_capacity(ids.len());
            for id in ids {
                let f = rows
                    .iter()
                    .find(|f| f.id == *id)
                    .ok_or_else(|| AppError::NotFound(format!("filament {id}")))?;
                out.push((f.clone(), one(f)));
            }
            if out.is_empty() {
                return Err(AppError::InvalidInput("Pick at least one filament.".into()));
            }
            Ok(out)
        }
    }
}

/// Body of the export / swatch-batch requests: `null` / missing = all.
#[derive(Debug, Clone, Default, Deserialize, Serialize, TS)]
#[ts(export)]
pub struct ExportRequest {
    #[serde(default)]
    #[ts(type = "number[] | null")]
    pub filament_ids: Option<Vec<i64>>,
}

/// One row of the Export tab: the filament and what each export does with it.
#[derive(Debug, Clone, Serialize, TS)]
#[ts(export)]
pub struct ExportRow {
    #[ts(type = "number")]
    pub id: i64,
    pub name: String,
    pub vendor: Option<String>,
    pub material: Option<String>,
    pub colours: Vec<String>,
    pub hue_td: Option<f64>,
    pub owned: bool,
    pub orca: OrcaProfileInfo,
    /// Why HueForge leaves it out; `None` = included.
    pub hueforge_skip: Option<foreman_core::exports::HueForgeSkip>,
    /// Default swatch text.
    pub swatch_line1: String,
    pub swatch_line2: String,
}

/// Default swatch lines, as Marathon made them: "Vendor Material" / name.
pub fn swatch_lines(f: &FilamentRow) -> (String, String) {
    let mut l1: Vec<String> = Vec::new();
    if let Some(v) = f.vendor.as_deref().filter(|v| !v.trim().is_empty()) {
        l1.push(v.trim().to_owned());
    }
    if let Some(m) = f.material.as_deref().filter(|m| !m.trim().is_empty()) {
        l1.push(m.trim().to_owned());
    }
    let mods = materials::join_modifiers(&f.modifiers);
    if !mods.is_empty() && !l1.join(" ").contains(&mods) {
        l1.push(mods);
    }
    (l1.join(" "), f.name.trim().to_owned())
}

pub async fn rows(sm: &Spoolman) -> Result<Vec<ExportRow>, AppError> {
    let all = export_filaments(sm, None).await?;
    let flat: Vec<ExportFilament> = all.iter().map(|(_, e)| e.clone()).collect();
    let (_, skipped) = ex::hueforge_catalogue(&flat);
    Ok(all
        .into_iter()
        .map(|(f, e)| {
            let (swatch_line1, swatch_line2) = swatch_lines(&f);
            ExportRow {
                id: f.id,
                name: f.name,
                vendor: f.vendor,
                material: f.material,
                colours: f.colours,
                hue_td: f.hue_td,
                owned: e.owned,
                orca: ex::orca_profile(&e).1,
                hueforge_skip: skipped
                    .iter()
                    .find(|s| s.filament_id == e.id)
                    .map(|s| s.reason),
                swatch_line1,
                swatch_line2,
            }
        })
        .collect())
}

pub async fn orca_zip(
    sm: &Spoolman,
    ids: Option<&[i64]>,
) -> Result<(Vec<u8>, Vec<OrcaProfileInfo>), AppError> {
    let fs: Vec<ExportFilament> = export_filaments(sm, ids)
        .await?
        .into_iter()
        .map(|(_, e)| e)
        .collect();
    ex::orca_zip(&fs)
}

/// Filaments as the Library's files know them (filament tracking Off): one per
/// distinct material + colour across every sliced file, with the material's
/// usual temperatures and density.
pub async fn file_filaments(pool: &sqlx::SqlitePool) -> Result<Vec<ExportFilament>, AppError> {
    let rows: Vec<(String,)> = sqlx::query_as(
        "SELECT m.tools_json FROM file_meta m JOIN library_entry e ON e.id = m.entry_id \
         WHERE e.deleted_at IS NULL",
    )
    .fetch_all(pool)
    .await
    .map_err(|e| AppError::Database(e.to_string()))?;
    let mut seen: Vec<(String, String)> = Vec::new();
    for (json,) in rows {
        let tools: Vec<foreman_core::domain::ToolUsage> =
            serde_json::from_str(&json).unwrap_or_default();
        for t in tools {
            let Some(mat) = t
                .material
                .map(|m| m.trim().to_owned())
                .filter(|m| !m.is_empty())
            else {
                continue;
            };
            let hex = t
                .colour
                .map(|c| c.trim_start_matches('#').to_ascii_uppercase())
                .unwrap_or_default();
            if !seen
                .iter()
                .any(|(m, c)| m.eq_ignore_ascii_case(&mat) && *c == hex)
            {
                seen.push((mat, hex));
            }
        }
    }
    seen.sort();
    Ok(seen
        .into_iter()
        .enumerate()
        .map(|(i, (mat, hex))| {
            let base = materials::normalize_filament_type(&mat);
            let info = materials::material_info(&base);
            ExportFilament {
                id: i as i64 + 1,
                name: if hex.is_empty() {
                    mat.clone()
                } else {
                    format!("{mat} #{hex}")
                },
                vendor: None,
                material: Some(mat),
                modifiers: vec![],
                colours: if hex.is_empty() { vec![] } else { vec![hex] },
                density: info.as_ref().map_or(1.24, |m| m.density),
                diameter: 1.75,
                extruder_temp: info.as_ref().map(|m| m.nozzle_temp),
                bed_temp: info.as_ref().map(|m| m.bed_temp),
                price: None,
                weight: None,
                orca_config: None,
                hue_td: None,
                owned: false,
            }
        })
        .collect())
}

/// OrcaSlicer profiles for the Library's own materials and colours.
pub async fn orca_zip_from_files(
    pool: &sqlx::SqlitePool,
) -> Result<(Vec<u8>, Vec<OrcaProfileInfo>), AppError> {
    let fs = file_filaments(pool).await?;
    if fs.is_empty() {
        return Err(AppError::InvalidInput(
            "no sliced file in the Library names a material yet".into(),
        ));
    }
    ex::orca_zip(&fs)
}

pub async fn hueforge(
    sm: &Spoolman,
    ids: Option<&[i64]>,
) -> Result<(serde_json::Value, Vec<HueForgeSkipped>), AppError> {
    let fs: Vec<ExportFilament> = export_filaments(sm, ids)
        .await?
        .into_iter()
        .map(|(_, e)| e)
        .collect();
    Ok(ex::hueforge_catalogue(&fs))
}

// ---------------------------------------------------------------------------
// Swatches
// ---------------------------------------------------------------------------

/// The two swatch lines.
#[derive(Debug, Clone, Default, Deserialize, Serialize, TS)]
#[ts(export)]
pub struct SwatchLines {
    #[serde(default)]
    pub line1: String,
    #[serde(default)]
    pub line2: String,
}

/// How one line fits.
#[derive(Debug, Clone, Serialize, TS)]
#[ts(export)]
pub struct SwatchLineFit {
    pub text: String,
    /// Text size, mm (6.4 at full size).
    pub font_size: f64,
    pub shrunk: bool,
    /// mm from the left inset.
    pub width: f64,
}

#[derive(Debug, Clone, Serialize, TS)]
#[ts(export)]
pub struct SwatchFit {
    pub line1: Option<SwatchLineFit>,
    pub line2: Option<SwatchLineFit>,
    /// Plain-language error (too long, missing glyph); the STL can't be made.
    pub error: Option<String>,
    pub max_width: f64,
    pub full_size: f64,
}

fn fit_dto(f: foreman_swatch::LineFit) -> SwatchLineFit {
    SwatchLineFit {
        text: f.text,
        font_size: (f.font_size * 100.0).round() / 100.0,
        shrunk: f.shrunk,
        width: (f.width * 100.0).round() / 100.0,
    }
}

fn swatch_text(l: &SwatchLines) -> foreman_swatch::SwatchText {
    foreman_swatch::SwatchText {
        line1: l.line1.clone(),
        line2: l.line2.clone(),
    }
}

pub fn swatch_fit(l: &SwatchLines) -> SwatchFit {
    let (line1, line2, error) = match foreman_swatch::fit(&swatch_text(l)) {
        Ok((a, b)) => (a.map(fit_dto), b.map(fit_dto), None),
        Err(e) => (None, None, Some(e.to_string())),
    };
    SwatchFit {
        line1,
        line2,
        error,
        max_width: foreman_swatch::MAX_WIDTH,
        full_size: foreman_swatch::FONT_SIZE,
    }
}

fn swatch_err(e: foreman_swatch::SwatchError) -> AppError {
    match e {
        foreman_swatch::SwatchError::Text(m) => AppError::InvalidInput(m),
        e => AppError::Internal(e.to_string()),
    }
}

/// Binary STL. CPU-bound: runs on the blocking pool.
pub async fn swatch_stl(l: SwatchLines) -> Result<Vec<u8>, AppError> {
    tokio::task::spawn_blocking(move || foreman_swatch::generate(&swatch_text(&l)))
        .await
        .map_err(|e| AppError::Internal(format!("swatch task: {e}")))?
        .map(|s| s.stl)
        .map_err(swatch_err)
}

/// "Polymaker PLA Teal" → "polymaker-pla-teal".
pub fn file_slug(s: &str) -> String {
    let slug: String = s
        .chars()
        .map(|c| {
            if c.is_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect();
    let parts: Vec<&str> = slug.split('-').filter(|p| !p.is_empty()).collect();
    if parts.is_empty() {
        "swatch".into()
    } else {
        parts.join("-")
    }
}

/// The STL name of a swatch; with a filament, the name carries its id.
/// The name a Library file is sent to a printer under. A swatch reads as what it is,
/// "Swatch SIM test spool PLA.gcode" (filament name and material, no ids); every
/// other file keeps its Library name. The Library name stays the job's own name.
pub async fn printer_file_name(sm: Option<&Spoolman>, entry_name: &str) -> String {
    let Some(id) = swatch_filament_of(entry_name) else {
        return entry_name.to_owned();
    };
    let ext = gcode_ext(entry_name);
    let row = match sm {
        Some(sm) => filaments::filaments(sm)
            .await
            .ok()
            .and_then(|rows| rows.into_iter().find(|f| f.id == id)),
        None => None,
    };
    match row {
        Some(f) => swatch_print_name(&f.name, f.material.as_deref(), ext),
        None => entry_name.to_owned(),
    }
}

/// "Swatch <name> <material><ext>", the material left out when the name has it.
pub fn swatch_print_name(name: &str, material: Option<&str>, ext: &str) -> String {
    let name = name.trim();
    let mut words = vec!["Swatch".to_owned()];
    if !name.is_empty() {
        words.push(name.to_owned());
    }
    if let Some(m) = material.map(str::trim).filter(|m| !m.is_empty()) {
        if !name.to_lowercase().contains(&m.to_lowercase()) {
            words.push(m.to_owned());
        }
    }
    format!("{}{ext}", words.join(" "))
}

/// ".gcode.3mf", ".gcode", ".bgcode", … of a file name ("" when none).
fn gcode_ext(name: &str) -> &str {
    let lower = name.to_ascii_lowercase();
    for ext in [".gcode.3mf", ".bgcode", ".gcode", ".3mf"] {
        if lower.ends_with(ext) {
            return &name[name.len() - ext.len()..];
        }
    }
    ""
}

pub fn swatch_file_name(filament_id: Option<i64>, l: &SwatchLines) -> String {
    let slug = file_slug(&format!("{} {}", l.line1, l.line2));
    match filament_id {
        Some(id) => format!("{SWATCH_TAG}{id}-{slug}.stl"),
        None => format!("swatch-{slug}.stl"),
    }
}

/// A zip of swatch STLs, one per filament, with the default lines.
pub async fn swatch_zip(sm: &Spoolman, ids: &[i64]) -> Result<Vec<u8>, AppError> {
    let rows = export_filaments(sm, Some(ids)).await?;
    let jobs: Vec<(String, SwatchLines)> = rows
        .iter()
        .map(|(f, _)| {
            let (line1, line2) = swatch_lines(f);
            let lines = SwatchLines { line1, line2 };
            (swatch_file_name(Some(f.id), &lines), lines)
        })
        .collect();
    tokio::task::spawn_blocking(move || -> Result<Vec<u8>, AppError> {
        use std::io::Write;
        let mut buf = std::io::Cursor::new(Vec::new());
        {
            let mut zip = zip::ZipWriter::new(&mut buf);
            let opts = zip::write::SimpleFileOptions::default();
            for (name, l) in jobs {
                let s = foreman_swatch::generate(&swatch_text(&l))
                    .map_err(|e| AppError::InvalidInput(format!("{name}: {}", swatch_err(e))))?;
                zip.start_file(name.as_str(), opts)
                    .map_err(|e| AppError::Internal(format!("zip: {e}")))?;
                zip.write_all(&s.stl)
                    .map_err(|e| AppError::Internal(format!("zip: {e}")))?;
            }
            zip.finish()
                .map_err(|e| AppError::Internal(format!("zip: {e}")))?;
        }
        Ok(buf.into_inner())
    })
    .await
    .map_err(|e| AppError::Internal(format!("swatch task: {e}")))?
}

// ---------------------------------------------------------------------------
// Spool CSV + Spoolman JSON (session 35)
// ---------------------------------------------------------------------------

async fn all_spool_responses(
    sm: &Spoolman,
) -> Result<Vec<spoolman_rs::models::SpoolResponse>, AppError> {
    let (rows, _) = spoolman_rs::db::spool::find(
        &sm.db.pool,
        &sm.db.engine,
        &spoolman_rs::db::spool::SpoolFilter {
            allow_archived: true,
            limit: Some(1_000_000),
            ..Default::default()
        },
    )
    .await
    .map_err(|e| AppError::Internal(format!("spoolman: {e}")))?;
    Ok(rows)
}

/// A CSV cell: quoted when needed; text that a spreadsheet would run as a formula
/// (`=`, `+`, `-`, `@`, tab, CR) gets a leading `'`.
fn csv_text(v: &str) -> String {
    let v = if v.starts_with(['=', '+', '-', '@', '\t', '\r']) {
        format!("'{v}")
    } else {
        v.to_owned()
    };
    if v.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", v.replace('"', "\"\""))
    } else {
        v
    }
}

fn csv_num(v: Option<f64>) -> String {
    v.map(|x| {
        let r = (x * 100.0).round() / 100.0;
        r.to_string()
    })
    .unwrap_or_default()
}

/// Every spool (archived ones flagged) with weights, location and prices, one row each.
pub async fn spools_csv(sm: &Spoolman) -> Result<(Vec<u8>, usize), AppError> {
    let rows = all_spool_responses(sm).await?;
    let mut out = String::from(
        "spool_id,vendor,filament,material,colour,remaining_g,used_g,initial_g,\
         empty_spool_g,location,spool_price,filament_price,lot_nr,first_used,last_used,\
         archived,comment\n",
    );
    for s in &rows {
        let f = &s.filament;
        let colour = f
            .color_hex
            .clone()
            .or_else(|| f.multi_color_hexes.clone())
            .unwrap_or_default();
        let t = |v: &Option<String>| v.as_deref().map(csv_text).unwrap_or_default();
        let cells = [
            s.id.to_string(),
            f.vendor
                .as_ref()
                .map(|v| csv_text(&v.name))
                .unwrap_or_default(),
            t(&f.name),
            t(&f.material),
            csv_text(&colour),
            csv_num(s.remaining_weight),
            csv_num(Some(s.used_weight)),
            csv_num(s.initial_weight.or(f.weight)),
            csv_num(s.spool_weight.or(f.spool_weight)),
            t(&s.location),
            csv_num(s.price),
            csv_num(f.price),
            t(&s.lot_nr),
            t(&s.first_used),
            t(&s.last_used),
            s.archived.to_string(),
            t(&s.comment),
        ];
        out.push_str(&cells.join(","));
        out.push('\n');
    }
    Ok((out.into_bytes(), rows.len()))
}

/// Vendors, filaments and spools exactly as Spoolman's REST API returns them (incl.
/// extra fields and archived spools), in one file.
pub async fn spoolman_json(sm: &Spoolman) -> Result<serde_json::Value, AppError> {
    let map = |e: spoolman_rs::error::SpoolmanError| AppError::Internal(format!("spoolman: {e}"));
    let (vendors, _) = spoolman_rs::db::vendor::find(
        &sm.db.pool,
        &sm.db.engine,
        &spoolman_rs::db::vendor::VendorFilter {
            limit: Some(1_000_000),
            ..Default::default()
        },
    )
    .await
    .map_err(map)?;
    let (filaments, _) = spoolman_rs::db::filament::find(
        &sm.db.pool,
        &sm.db.engine,
        &spoolman_rs::db::filament::FilamentFilter {
            limit: Some(1_000_000),
            ..Default::default()
        },
    )
    .await
    .map_err(map)?;
    let spools = all_spool_responses(sm).await?;
    Ok(serde_json::json!({
        "format": "foreman-spoolman-export",
        "spoolman_api": "v1",
        "spoolman_schema": spoolman_rs::db::migrations::HEAD,
        "exported_at": chrono::Utc::now().to_rfc3339(),
        "vendors": vendors,
        "filaments": filaments,
        "spools": spools,
    }))
}
