//! The Open Filament Database (<https://openfilamentdatabase.org>, MIT), the second
//! source behind "Start from catalogue" next to SpoolmanDB.
//!
//! Its `json/all.json` is converted to SpoolmanDB's entry shape (one entry per spool
//! size, ids `ofd:<size>`), so one search serves both. A converted snapshot is built into
//! the binary; a newer one is downloaded when `api/v1/index.json` names a new commit and
//! kept in `<data_dir>/cache`. `OFD_URL` overrides the address; empty turns syncing off.
//!
//! Spoolman's `/api/v1/external/*` stays SpoolmanDB only.

use std::{
    collections::{HashMap, HashSet},
    io::Read,
    path::{Path, PathBuf},
    sync::{Arc, RwLock},
    time::Duration,
};

use flate2::read::GzDecoder;
use foreman_core::{db::ForemanDb, error::AppError, repo};
use serde::{Deserialize, Serialize};
use spoolman_rs::catalogue::{ExternalFilament, Loaded};
use ts_rs::TS;

pub const NAME: &str = "Open Filament Database";
/// What marks an entry id as coming from here.
pub const ID_PREFIX: &str = "ofd:";
const DEFAULT_URL: &str = "https://api.openfilamentdatabase.org/";
/// The database is rebuilt daily; the check downloads a few hundred bytes.
const CHECK_EVERY: Duration = Duration::from_secs(6 * 3600);
/// A guard against a misconfigured URL; the real file is about 18 MB.
const MAX_DOWNLOAD: usize = 128 * 1024 * 1024;
const BUNDLED: &[u8] = include_bytes!("../data/ofd/filaments.json.gz");
const CACHE_FILE: &str = "ofd-filaments.json";
const VERSION_FILE: &str = "ofd-version.txt";
const SETTINGS_KEY: &str = "catalogue_sources";

/// Which catalogues "Start from catalogue" searches.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, TS)]
#[serde(default)]
#[ts(export)]
pub struct CatalogueSources {
    pub spoolmandb: bool,
    pub ofd: bool,
}

impl Default for CatalogueSources {
    fn default() -> Self {
        Self {
            spoolmandb: true,
            ofd: true,
        }
    }
}

pub async fn load_sources(db: &ForemanDb) -> CatalogueSources {
    match repo::setting::get(&db.pool, SETTINGS_KEY).await {
        Ok(Some(raw)) => serde_json::from_str(&raw).unwrap_or_default(),
        _ => CatalogueSources::default(),
    }
}

pub async fn save_sources(
    db: &ForemanDb,
    sources: CatalogueSources,
) -> Result<CatalogueSources, AppError> {
    let raw = serde_json::to_string(&sources).map_err(|e| AppError::Internal(e.to_string()))?;
    repo::setting::set(&db.pool, SETTINGS_KEY, &raw).await?;
    Ok(sources)
}

// ── The download's shape (only what is used) ──────────────────────────────

#[derive(Deserialize)]
struct Database {
    brands: Vec<Brand>,
    filaments: Vec<Line>,
    variants: Vec<Variant>,
    sizes: Vec<SpoolSize>,
}

#[derive(Deserialize)]
struct Brand {
    id: String,
    name: String,
}

/// OFD's "filament": a product line ("PolyTerra PLA").
#[derive(Deserialize)]
struct Line {
    id: String,
    brand_id: String,
    name: String,
    material: String,
    density: f64,
    min_print_temperature: Option<f64>,
    max_print_temperature: Option<f64>,
    min_bed_temperature: Option<f64>,
    max_bed_temperature: Option<f64>,
}

/// A colour of a line.
#[derive(Deserialize)]
struct Variant {
    id: String,
    filament_id: String,
    name: String,
    color_hex: Option<String>,
    color_hexes: Option<Vec<String>>,
    #[serde(default)]
    traits: Option<HashMap<String, serde_json::Value>>,
}

/// A way a colour is sold.
#[derive(Deserialize)]
struct SpoolSize {
    id: String,
    variant_id: String,
    filament_weight: Option<f64>,
    diameter: Option<f64>,
    empty_spool_weight: Option<f64>,
    #[serde(default)]
    spool_refill: Option<bool>,
    container_material: Option<String>,
}

fn temperature(min: Option<f64>, max: Option<f64>) -> Option<i64> {
    let value = match (min, max) {
        (Some(a), Some(b)) if a > 0.0 && b > 0.0 => (a + b) / 2.0,
        (a, b) => b.or(a)?,
    };
    // Midpoints like 57.5 are not settings anyone types.
    (value > 0.0).then(|| ((value / 5.0).round() * 5.0) as i64)
}

fn words(s: &str) -> impl Iterator<Item = &str> {
    s.split_whitespace()
}

fn alnum(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

/// The line's own name without the brand, the material and "filament", then the colour:
/// SpoolmanDB names entries that way ("PolyTerra Charcoal Black", "Jet Black").
fn entry_name(brand: &str, line: &str, material: &str, colour: &str) -> String {
    let brand_words: HashSet<String> = words(brand).map(alnum).collect();
    let material = alnum(material);
    let colour = colour.trim();
    let kept: Vec<&str> = words(line)
        .filter(|w| {
            let a = alnum(w);
            !(a.is_empty() || brand_words.contains(&a) || a == material || a == "filament")
        })
        .filter(|w| {
            !colour
                .to_lowercase()
                .split_whitespace()
                .any(|c| c == w.to_lowercase())
        })
        .collect();
    if kept.is_empty() {
        colour.to_owned()
    } else {
        format!("{} {colour}", kept.join(" "))
    }
}

/// `all.json` → entries in SpoolmanDB's shape, ordered by brand, line, colour and size.
pub fn convert(all: &[u8]) -> serde_json::Result<Vec<ExternalFilament>> {
    let db: Database = serde_json::from_slice(all)?;
    let brands: HashMap<&str, &str> = db
        .brands
        .iter()
        .map(|b| (b.id.as_str(), b.name.as_str()))
        .collect();
    let lines: HashMap<&str, &Line> = db.filaments.iter().map(|l| (l.id.as_str(), l)).collect();
    let variants: HashMap<&str, &Variant> =
        db.variants.iter().map(|v| (v.id.as_str(), v)).collect();

    let mut out: Vec<ExternalFilament> = Vec::with_capacity(db.sizes.len());
    for size in &db.sizes {
        let Some(variant) = variants.get(size.variant_id.as_str()) else {
            continue;
        };
        let Some(line) = lines.get(variant.filament_id.as_str()) else {
            continue;
        };
        let Some(brand) = brands.get(line.brand_id.as_str()) else {
            continue;
        };
        let (Some(weight), Some(diameter)) = (size.filament_weight, size.diameter) else {
            continue;
        };
        if weight <= 0.0 || diameter <= 0.0 {
            continue;
        }
        let has = |name: &str| {
            variant.traits.as_ref().is_some_and(|t| {
                t.get(name)
                    .is_some_and(|v| v != &serde_json::Value::Bool(false))
            })
        };
        let lower = line.name.to_lowercase();
        let mut material = line.material.clone();
        if material == "PLA" && (lower.contains("pla+") || lower.contains("pla plus")) {
            material = "PLA+".to_owned();
        }
        for (suffix, present) in [
            ("-CF", has("contains_carbon_fiber")),
            ("-GF", has("contains_glass_fiber")),
            ("-WOOD", has("contains_wood")),
            ("-SILK", has("silk")),
        ] {
            if present {
                material.push_str(suffix);
            }
        }
        let colours: Option<Vec<String>> = variant
            .color_hexes
            .as_ref()
            .filter(|c| c.len() > 1)
            .map(|c| c.iter().map(|c| hex(c)).collect());
        out.push(ExternalFilament {
            id: format!("{ID_PREFIX}{}", size.id),
            manufacturer: brand.to_string(),
            name: entry_name(brand, &line.name, &line.material, &variant.name),
            material,
            density: line.density,
            weight,
            spool_weight: size.empty_spool_weight,
            spool_type: if size.spool_refill == Some(true) {
                Some("refill".to_owned())
            } else {
                size.container_material.as_ref().map(|m| m.to_lowercase())
            },
            diameter,
            color_hex: variant.color_hex.as_deref().map(hex),
            multi_color_direction: colours.as_ref().map(|_| {
                if has("coextruded") {
                    "coaxial".to_owned()
                } else {
                    "longitudinal".to_owned()
                }
            }),
            color_hexes: colours,
            extruder_temp: temperature(line.min_print_temperature, line.max_print_temperature),
            bed_temp: temperature(line.min_bed_temperature, line.max_bed_temperature),
            finish: has("matte").then(|| "matte".to_owned()),
            pattern: if has("glitter") {
                Some("sparkle".to_owned())
            } else {
                has("imitates_marble").then(|| "marble".to_owned())
            },
            translucent: has("translucent") || has("transparent"),
            glow: has("glow"),
        });
    }
    out.sort_by(|a, b| {
        (&a.manufacturer, &a.name, &a.material)
            .cmp(&(&b.manufacturer, &b.name, &b.material))
            .then(a.diameter.total_cmp(&b.diameter))
            .then(a.weight.total_cmp(&b.weight))
            .then(a.id.cmp(&b.id))
    });
    // The same spool listed twice (other store, other barcode) is one entry.
    out.dedup_by(|a, b| {
        a.manufacturer == b.manufacturer
            && a.name == b.name
            && a.material == b.material
            && a.color_hex == b.color_hex
            && a.diameter == b.diameter
            && a.weight == b.weight
            && a.spool_type == b.spool_type
    });
    Ok(out)
}

fn hex(c: &str) -> String {
    c.trim().trim_start_matches('#').to_owned()
}

/// Where the database comes from and the copy in use.
pub struct Ofd {
    cache_dir: PathBuf,
    url: String,
    current: RwLock<Option<Arc<Loaded>>>,
}

impl Ofd {
    pub fn from_env(data_dir: &Path) -> Self {
        Self::new(
            data_dir,
            std::env::var("OFD_URL").unwrap_or_else(|_| DEFAULT_URL.to_owned()),
        )
    }

    pub fn new(data_dir: &Path, url: String) -> Self {
        Self {
            cache_dir: data_dir.join("cache"),
            url: url.trim().to_owned(),
            current: RwLock::new(None),
        }
    }

    /// The copy in use, reading the cache (or the bundled snapshot) on first use.
    /// Parsing takes a while, so call this off the async threads.
    pub fn loaded(&self) -> Option<Arc<Loaded>> {
        if let Some(loaded) = self
            .current
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
        {
            return Some(loaded);
        }
        let cached = std::fs::read(self.cache_dir.join(CACHE_FILE))
            .ok()
            .and_then(|data| Loaded::parse(&data, b"[]").ok());
        let loaded = match cached.map_or_else(bundled, Ok) {
            Ok(loaded) => Arc::new(loaded),
            Err(e) => {
                tracing::error!("bundled Open Filament Database is broken: {e}");
                return None;
            }
        };
        *self.current.write().unwrap_or_else(|e| e.into_inner()) = Some(loaded.clone());
        Some(loaded)
    }

    /// Download the database if its commit changed. `Ok(None)` = already current.
    pub async fn sync(&self) -> Result<Option<usize>, String> {
        #[derive(Deserialize)]
        struct Index {
            commit: String,
        }
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(180))
            .build()
            .map_err(|e| e.to_string())?;
        let base = reqwest::Url::parse(&self.url).map_err(|e| format!("{}: {e}", self.url))?;
        let index = download(&client, &base, "api/v1/index.json").await?;
        let commit = serde_json::from_slice::<Index>(&index)
            .map_err(|e| e.to_string())?
            .commit;
        let version = self.cache_dir.join(VERSION_FILE);
        let cached = self.cache_dir.join(CACHE_FILE);
        if cached.is_file()
            && tokio::fs::read_to_string(&version)
                .await
                .is_ok_and(|v| v.trim() == commit)
        {
            return Ok(None);
        }
        let all = download(&client, &base, "json/all.json").await?;
        let (data, loaded, count) = tokio::task::spawn_blocking(move || {
            let entries = convert(&all)?;
            if entries.is_empty() {
                return Err(serde::de::Error::custom("no filaments in the download"));
            }
            let data = serde_json::to_vec(&entries)?;
            let loaded = Loaded::parse(&data, b"[]")?;
            Ok::<_, serde_json::Error>((data, loaded, entries.len()))
        })
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())?;
        // Write beside and rename, the version last: a half-written cache is re-fetched.
        let write = async {
            tokio::fs::create_dir_all(&self.cache_dir).await?;
            let part = cached.with_extension("part");
            tokio::fs::write(&part, data).await?;
            tokio::fs::rename(&part, &cached).await?;
            tokio::fs::write(&version, &commit).await
        };
        if let Err(e) = write.await {
            tracing::warn!("could not cache the Open Filament Database: {e}");
        }
        *self.current.write().unwrap_or_else(|e| e.into_inner()) = Some(Arc::new(loaded));
        Ok(Some(count))
    }

    /// Sync now and then every few hours while the source is switched on.
    pub fn start_sync(self: &Arc<Self>, db: ForemanDb) {
        if self.url.is_empty() {
            return;
        }
        let this = self.clone();
        tokio::spawn(async move {
            loop {
                if load_sources(&db).await.ofd {
                    match this.sync().await {
                        Ok(Some(n)) => {
                            tracing::info!(filaments = n, "Open Filament Database synced")
                        }
                        Ok(None) => {}
                        Err(e) => tracing::warn!("Open Filament Database sync failed: {e}"),
                    }
                }
                tokio::time::sleep(CHECK_EVERY).await;
            }
        });
    }
}

fn bundled() -> Result<Loaded, String> {
    let mut data = Vec::new();
    GzDecoder::new(BUNDLED)
        .read_to_end(&mut data)
        .map_err(|e| e.to_string())?;
    Loaded::parse(&data, b"[]").map_err(|e| e.to_string())
}

async fn download(
    client: &reqwest::Client,
    base: &reqwest::Url,
    path: &str,
) -> Result<Vec<u8>, String> {
    let url = base.join(path).map_err(|e| e.to_string())?;
    let mut response = client
        .get(url)
        .send()
        .await
        .and_then(reqwest::Response::error_for_status)
        .map_err(|e| e.to_string())?;
    let mut data = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|e| e.to_string())? {
        if data.len() + chunk.len() > MAX_DOWNLOAD {
            return Err(format!("{path} is larger than {MAX_DOWNLOAD} bytes"));
        }
        data.extend_from_slice(&chunk);
    }
    Ok(data)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: &str = r##"{
      "brands": [{"id":"b","name":"Polymaker"}],
      "filaments": [{"id":"f","brand_id":"b","name":"PolyTerra PLA","material":"PLA","density":1.31,
        "min_print_temperature":190,"max_print_temperature":230,"min_bed_temperature":0,"max_bed_temperature":60}],
      "variants": [{"id":"v","filament_id":"f","name":"Charcoal Black","color_hex":"#2B2B2B","traits":{"matte":true}}],
      "sizes": [
        {"id":"s1","variant_id":"v","filament_weight":1000,"diameter":1.75,"empty_spool_weight":140,"container_material":"Cardboard"},
        {"id":"s2","variant_id":"v","filament_weight":1000,"diameter":1.75,"container_material":"Cardboard"},
        {"id":"s3","variant_id":"v","filament_weight":3000,"diameter":2.85},
        {"id":"s4","variant_id":"v","diameter":1.75}
      ]}"##;

    #[test]
    fn sizes_become_entries_named_like_spoolmandb() {
        let entries = convert(ALL.as_bytes()).unwrap();
        let got: Vec<_> = entries
            .iter()
            .map(|e| (e.id.as_str(), e.name.as_str(), e.weight, e.diameter))
            .collect();
        assert_eq!(
            got,
            [
                ("ofd:s1", "PolyTerra Charcoal Black", 1000.0, 1.75),
                ("ofd:s3", "PolyTerra Charcoal Black", 3000.0, 2.85),
            ]
        );
        let first = &entries[0];
        assert_eq!(first.color_hex.as_deref(), Some("2B2B2B"));
        assert_eq!((first.extruder_temp, first.bed_temp), (Some(210), Some(60)));
        assert_eq!(first.finish.as_deref(), Some("matte"));
        assert_eq!(first.spool_type.as_deref(), Some("cardboard"));
        assert_eq!(
            entry_name("123-3D", "123-3D Filament PLA", "PLA", "Black"),
            "Black"
        );
    }

    #[test]
    fn bundled_snapshot_loads() {
        let c = bundled().unwrap();
        assert!(c.len() > 10000, "{}", c.len());
        assert!(c.search("prusament jet black", 5, 0).1 > 0);
    }

    #[tokio::test]
    async fn an_unreachable_source_keeps_the_snapshot() {
        let dir = tempfile::TempDir::new().unwrap();
        // Port 9 (discard) on localhost: refused.
        let ofd = Ofd::new(dir.path(), "http://127.0.0.1:9/".into());
        assert!(ofd.sync().await.is_err());
        assert!(ofd.loaded().unwrap().len() > 10000);
    }

    /// Writes the bundled snapshot from a downloaded `json/all.json`:
    /// `OFD_SOURCE=all.json OFD_SNAPSHOT=out.json cargo test -p foreman-server -- --ignored write_ofd_snapshot`,
    /// then gzip it over `data/ofd/filaments.json.gz`.
    #[test]
    #[ignore = "writes the bundled snapshot"]
    fn write_ofd_snapshot() {
        let source = std::env::var("OFD_SOURCE").unwrap();
        let out = std::env::var("OFD_SNAPSHOT").unwrap();
        let entries = convert(&std::fs::read(source).unwrap()).unwrap();
        std::fs::write(out, serde_json::to_vec(&entries).unwrap()).unwrap();
    }
}
