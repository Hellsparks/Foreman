//! The external filament catalogue (SpoolmanDB), mirroring upstream
//! `spoolman/externaldb.py`.
//!
//! `filaments.json` and `materials.json` are fetched from `EXTERNAL_DB_URL` at start and
//! every `EXTERNAL_DB_SYNC_INTERVAL` seconds (3600; 0 = only at start; an empty URL turns
//! syncing off) and kept in `<data_dir>/cache`. Until a sync has succeeded, a snapshot
//! built into the binary is served, so the catalogue works offline from the first start.

use std::{
    env,
    io::Read,
    path::{Path, PathBuf},
    sync::{Arc, RwLock},
    time::Duration,
};

use flate2::read::GzDecoder;
use serde::{Deserialize, Serialize};

const DEFAULT_URL: &str = "https://donkie.github.io/SpoolmanDB/";
const DEFAULT_NAME: &str = "SpoolmanDB";
const DEFAULT_INTERVAL: u64 = 3600;
/// A guard against a misconfigured URL; the real file is about 6 MB.
const MAX_DOWNLOAD: usize = 64 * 1024 * 1024;

const BUNDLED_FILAMENTS: &[u8] = include_bytes!("../data/spoolmandb/filaments.json.gz");
const BUNDLED_MATERIALS: &[u8] = include_bytes!("../data/spoolmandb/materials.json");

const FILAMENTS_FILE: &str = "filaments.json";
const MATERIALS_FILE: &str = "materials.json";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExternalFilament {
    pub id: String,
    pub manufacturer: String,
    pub name: String,
    pub material: String,
    pub density: f64,
    pub weight: f64,
    #[serde(default)]
    pub spool_weight: Option<f64>,
    #[serde(default)]
    pub spool_type: Option<String>,
    pub diameter: f64,
    #[serde(default)]
    pub color_hex: Option<String>,
    #[serde(default)]
    pub color_hexes: Option<Vec<String>>,
    #[serde(default)]
    pub extruder_temp: Option<i64>,
    #[serde(default)]
    pub bed_temp: Option<i64>,
    #[serde(default)]
    pub finish: Option<String>,
    #[serde(default)]
    pub multi_color_direction: Option<String>,
    #[serde(default)]
    pub pattern: Option<String>,
    #[serde(default)]
    pub translucent: bool,
    #[serde(default)]
    pub glow: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExternalMaterial {
    pub material: String,
    pub density: f64,
    #[serde(default)]
    pub extruder_temp: Option<i64>,
    #[serde(default)]
    pub bed_temp: Option<i64>,
}

/// One parsed copy of the catalogue.
pub struct Loaded {
    /// Each filament with its lowercased "manufacturer name material", built once.
    filaments: Vec<(String, ExternalFilament)>,
    /// The two files as served by `/external/filament` and `/external/material`.
    pub filaments_json: axum::body::Bytes,
    pub materials_json: axum::body::Bytes,
}

impl Loaded {
    /// Parse the two files (also how another source is made searchable).
    pub fn parse(filaments: &[u8], materials: &[u8]) -> serde_json::Result<Self> {
        let filaments: Vec<ExternalFilament> = serde_json::from_slice(filaments)?;
        let materials: Vec<ExternalMaterial> = serde_json::from_slice(materials)?;
        Ok(Self {
            filaments_json: serde_json::to_vec(&filaments)?.into(),
            materials_json: serde_json::to_vec(&materials)?.into(),
            filaments: filaments
                .into_iter()
                .map(|f| {
                    let hay = format!("{} {} {}", f.manufacturer, f.name, f.material);
                    (hay.to_lowercase(), f)
                })
                .collect(),
        })
    }

    /// Upstream's search: every word must appear in "manufacturer name material". Returns
    /// the page in catalogue order and the total number of matches.
    pub fn search(
        &self,
        query: &str,
        limit: usize,
        offset: usize,
    ) -> (Vec<&ExternalFilament>, usize) {
        let words: Vec<String> = query
            .to_lowercase()
            .split_whitespace()
            .map(str::to_owned)
            .collect();
        self.matching(&words, |_| true, limit, offset)
    }

    /// Foreman's search: like [`Self::search`], but `1.75` / `1.75mm` filters on diameter
    /// and `1kg` / `750g` on net weight, and a query of only those is allowed.
    pub fn search_with_sizes(
        &self,
        query: &str,
        limit: usize,
        offset: usize,
    ) -> (Vec<&ExternalFilament>, usize) {
        let mut words = Vec::new();
        let (mut diameter, mut weight) = (None, None);
        for word in query.to_lowercase().split_whitespace() {
            match size_of(word) {
                Some(Size::Diameter(d)) => diameter = Some(d),
                Some(Size::Weight(g)) => weight = Some(g),
                None => words.push(word.to_owned()),
            }
        }
        if words.is_empty() && diameter.is_none() && weight.is_none() {
            return (Vec::new(), 0);
        }
        let fits = |f: &ExternalFilament| {
            diameter.is_none_or(|d| (f.diameter - d).abs() < 0.01)
                && weight.is_none_or(|g| (f.weight - g).abs() < 0.5)
        };
        if words.is_empty() {
            return page(
                self.filaments.iter().map(|(_, f)| f).filter(|f| fits(f)),
                limit,
                offset,
            );
        }
        self.matching(&words, fits, limit, offset)
    }

    fn matching(
        &self,
        words: &[String],
        fits: impl Fn(&ExternalFilament) -> bool,
        limit: usize,
        offset: usize,
    ) -> (Vec<&ExternalFilament>, usize) {
        if words.is_empty() {
            return (Vec::new(), 0);
        }
        let hits = self
            .filaments
            .iter()
            .filter(|(hay, f)| words.iter().all(|w| hay.contains(w)) && fits(f))
            .map(|(_, f)| f);
        page(hits, limit, offset)
    }

    pub fn get(&self, id: &str) -> Option<&ExternalFilament> {
        self.filaments.iter().map(|(_, f)| f).find(|f| f.id == id)
    }

    pub fn len(&self) -> usize {
        self.filaments.len()
    }

    pub fn is_empty(&self) -> bool {
        self.filaments.is_empty()
    }
}

fn page<'a>(
    hits: impl Iterator<Item = &'a ExternalFilament>,
    limit: usize,
    offset: usize,
) -> (Vec<&'a ExternalFilament>, usize) {
    let mut total = 0;
    let mut out = Vec::new();
    for f in hits {
        if total >= offset && out.len() < limit {
            out.push(f);
        }
        total += 1;
    }
    (out, total)
}

enum Size {
    Diameter(f64),
    Weight(f64),
}

fn size_of(word: &str) -> Option<Size> {
    let word = word.replace(',', ".");
    let number = |s: &str| s.parse::<f64>().ok().filter(|n| n.is_finite() && *n > 0.0);
    if matches!(word.as_str(), "1.75" | "2.85") {
        return number(&word).map(Size::Diameter);
    }
    if let Some(n) = word.strip_suffix("mm").and_then(number) {
        return Some(Size::Diameter(n));
    }
    if let Some(n) = word.strip_suffix("kg").and_then(number) {
        return Some(Size::Weight(n * 1000.0));
    }
    word.strip_suffix('g').and_then(number).map(Size::Weight)
}

/// Where the catalogue comes from and the copy in use.
pub struct Catalogue {
    cache_dir: PathBuf,
    url: String,
    name: String,
    interval: u64,
    current: RwLock<Option<Arc<Loaded>>>,
}

impl std::fmt::Debug for Catalogue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Catalogue")
            .field("url", &self.url)
            .finish_non_exhaustive()
    }
}

impl Catalogue {
    pub fn from_env(data_dir: &Path) -> Self {
        Self::new(
            data_dir,
            env::var("EXTERNAL_DB_URL").unwrap_or_else(|_| DEFAULT_URL.to_owned()),
            env::var("EXTERNAL_DB_NAME").unwrap_or_else(|_| DEFAULT_NAME.to_owned()),
            env::var("EXTERNAL_DB_SYNC_INTERVAL")
                .ok()
                .and_then(|v| v.trim().parse().ok())
                .unwrap_or(DEFAULT_INTERVAL),
        )
    }

    pub fn new(data_dir: &Path, url: String, name: String, interval: u64) -> Self {
        Self {
            cache_dir: data_dir.join("cache"),
            url: url.trim().to_owned(),
            name,
            interval,
            current: RwLock::new(None),
        }
    }

    /// What to call the catalogue in a UI.
    pub fn name(&self) -> &str {
        &self.name
    }

    fn read(&self) -> Option<Arc<Loaded>> {
        self.current
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    fn store(&self, loaded: Loaded) -> Arc<Loaded> {
        let loaded = Arc::new(loaded);
        *self.current.write().unwrap_or_else(|e| e.into_inner()) = Some(loaded.clone());
        loaded
    }

    /// The copy in use, reading the cache (or the bundled snapshot) on first use.
    /// Parsing takes tens of milliseconds, so call this off the async threads.
    pub fn loaded(&self) -> Arc<Loaded> {
        if let Some(loaded) = self.read() {
            return loaded;
        }
        let loaded = self.read_cache().unwrap_or_else(|| {
            // The snapshot is SpoolmanDB: it stands in for that source only. Another
            // source, or none, behaves as upstream does (empty until downloaded).
            if self.url == DEFAULT_URL {
                bundled()
            } else {
                empty()
            }
        });
        self.store(loaded)
    }

    fn read_cache(&self) -> Option<Loaded> {
        let filaments = std::fs::read(self.cache_dir.join(FILAMENTS_FILE)).ok()?;
        let materials = std::fs::read(self.cache_dir.join(MATERIALS_FILE)).ok()?;
        match Loaded::parse(&filaments, &materials) {
            Ok(loaded) => Some(loaded),
            Err(e) => {
                tracing::warn!("cached catalogue is unreadable, using the bundled copy: {e}");
                None
            }
        }
    }

    /// Fetch both files once. A failure leaves the current copy in use.
    pub async fn sync(&self) -> Result<usize, String> {
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(60))
            .build()
            .map_err(|e| e.to_string())?;
        let base = reqwest::Url::parse(&self.url).map_err(|e| format!("{}: {e}", self.url))?;
        let filaments = download(&client, &base, FILAMENTS_FILE).await?;
        let materials = download(&client, &base, MATERIALS_FILE).await?;
        let loaded = Loaded::parse(&filaments, &materials).map_err(|e| e.to_string())?;
        for (name, data) in [(FILAMENTS_FILE, &filaments), (MATERIALS_FILE, &materials)] {
            if let Err(e) = write_if_changed(&self.cache_dir, name, data).await {
                tracing::warn!("could not cache {name}: {e}");
            }
        }
        let count = loaded.len();
        self.store(loaded);
        Ok(count)
    }

    /// Sync now and then every interval, until the runtime stops.
    pub fn start_sync(self: &Arc<Self>) {
        if self.url.is_empty() {
            tracing::info!("EXTERNAL_DB_URL is empty; the filament catalogue is not synced");
            return;
        }
        let this = self.clone();
        tokio::spawn(async move {
            loop {
                match this.sync().await {
                    Ok(n) => tracing::info!(filaments = n, "filament catalogue synced"),
                    Err(e) => tracing::warn!("filament catalogue sync failed: {e}"),
                }
                if this.interval == 0 {
                    break;
                }
                tokio::time::sleep(Duration::from_secs(this.interval)).await;
            }
        });
    }
}

/// The snapshot built into the binary.
fn bundled() -> Loaded {
    let mut filaments = Vec::new();
    let parsed = GzDecoder::new(BUNDLED_FILAMENTS)
        .read_to_end(&mut filaments)
        .map_err(|e| e.to_string())
        .and_then(|_| Loaded::parse(&filaments, BUNDLED_MATERIALS).map_err(|e| e.to_string()));
    parsed.unwrap_or_else(|e| {
        // Covered by a test; an empty catalogue beats a crash if it ever happens.
        tracing::error!("bundled catalogue is broken: {e}");
        empty()
    })
}

fn empty() -> Loaded {
    Loaded {
        filaments: Vec::new(),
        filaments_json: "[]".into(),
        materials_json: "[]".into(),
    }
}

async fn download(
    client: &reqwest::Client,
    base: &reqwest::Url,
    name: &str,
) -> Result<Vec<u8>, String> {
    let url = base.join(name).map_err(|e| e.to_string())?;
    let mut response = client
        .get(url)
        .send()
        .await
        .and_then(reqwest::Response::error_for_status)
        .map_err(|e| e.to_string())?;
    let mut data = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|e| e.to_string())? {
        if data.len() + chunk.len() > MAX_DOWNLOAD {
            return Err(format!("{name} is larger than {MAX_DOWNLOAD} bytes"));
        }
        data.extend_from_slice(&chunk);
    }
    Ok(data)
}

async fn write_if_changed(dir: &Path, name: &str, data: &[u8]) -> std::io::Result<()> {
    let path = dir.join(name);
    if tokio::fs::read(&path).await.is_ok_and(|old| old == data) {
        return Ok(());
    }
    tokio::fs::create_dir_all(dir).await?;
    // Write beside it and rename, so a reader never sees half a file.
    let part = dir.join(format!("{name}.part"));
    tokio::fs::write(&part, data).await?;
    tokio::fs::rename(&part, &path).await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(id: &str, manufacturer: &str, name: &str, material: &str) -> serde_json::Value {
        serde_json::json!({
            "id": id, "manufacturer": manufacturer, "name": name, "material": material,
            "density": 1.24, "weight": 1000, "diameter": 1.75
        })
    }

    /// The fixture of upstream's `tests/test_externaldb_search.py`.
    fn catalogue() -> Loaded {
        let mut rows: Vec<_> = (0..25)
            .map(|i| {
                entry(
                    &format!("filament_{i}"),
                    "Elegoo",
                    &format!("White {i}"),
                    "PLA",
                )
            })
            .collect();
        rows.insert(
            10,
            entry("filament_100", "Polymaker", "PolyLite Black", "PETG"),
        );
        Loaded::parse(&serde_json::to_vec(&rows).unwrap(), b"[]").unwrap()
    }

    #[test]
    fn pages_cover_every_match_once_in_catalogue_order() {
        let c = catalogue();
        let mut ids = Vec::new();
        for offset in [0, 10, 20] {
            let (items, total) = c.search("elegoo white", 10, offset);
            assert_eq!(total, 25);
            ids.extend(items.iter().map(|f| f.id.clone()));
        }
        let expected: Vec<_> = (0..25).map(|i| format!("filament_{i}")).collect();
        assert_eq!(ids, expected);
    }

    #[test]
    fn upstream_search_rules() {
        let c = catalogue();
        let (items, total) = c.search("elegoo", 10, 30);
        assert!(items.is_empty() && total == 25);
        let (items, total) = c.search("POLYMAKER petg", 10, 0);
        assert_eq!((items[0].id.as_str(), total), ("filament_100", 1));
        assert_eq!(c.search("   ", 10, 0).1, 0);
    }

    #[test]
    fn sizes_filter_in_foremans_search() {
        let c = catalogue();
        assert_eq!(c.search_with_sizes("polymaker 1.75 1kg", 10, 0).1, 1);
        assert_eq!(c.search_with_sizes("polymaker 2.85mm", 10, 0).1, 0);
        assert_eq!(c.search_with_sizes("polymaker 750g", 10, 0).1, 0);
        assert_eq!(c.search_with_sizes("1000g", 10, 0).1, 26);
        assert_eq!(c.search_with_sizes("", 10, 0).1, 0);
    }

    #[test]
    fn bundled_snapshot_loads() {
        let c = bundled();
        assert!(c.len() > 5000, "{}", c.len());
        assert!(c.search("prusament petg", 5, 0).1 > 0);
    }

    #[test]
    fn the_snapshot_stands_in_for_spoolmandb_only() {
        let dir = tempfile::TempDir::new().unwrap();
        let at = |url: &str| Catalogue::new(dir.path(), url.into(), "x".into(), 0).loaded();
        assert!(at(DEFAULT_URL).len() > 5000);
        assert_eq!(at("http://127.0.0.1:9/").len(), 0);
        assert_eq!(at("").len(), 0);
    }

    #[tokio::test]
    async fn an_unreachable_source_keeps_the_cache() {
        let dir = tempfile::TempDir::new().unwrap();
        // Port 9 (discard) on localhost: refused.
        let url = "http://127.0.0.1:9/".to_owned();
        let c = Catalogue::new(dir.path(), url.clone(), "x".into(), 0);
        assert!(c.sync().await.is_err());

        std::fs::create_dir_all(dir.path().join("cache")).unwrap();
        let one = serde_json::to_vec(&[entry("a", "Acme", "Red", "PLA")]).unwrap();
        std::fs::write(dir.path().join("cache").join(FILAMENTS_FILE), one).unwrap();
        std::fs::write(dir.path().join("cache").join(MATERIALS_FILE), "[]").unwrap();
        let c = Catalogue::new(dir.path(), url, "x".into(), 0);
        assert_eq!(c.loaded().len(), 1);
    }
}
