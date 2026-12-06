//! Command palette search (docs/02 "Backend implications", docs/03 "Command
//! palette"): one query across printers, Library files, spools, filaments,
//! projects, jobs and service tasks. Each hit carries the app route that opens
//! it. Actions ("Add spool", "Send…") live in the frontend's action registry;
//! they need no data from here.
//!
//! Matching: every word of the query must appear (case ignored) somewhere in
//! the record's text. `#42` matches spool 42. Within a kind, hits whose title
//! equals or starts with the query come first.

use foreman_core::{error::AppError, repo};
use serde::{Deserialize, Serialize};
use tracing::debug;
use ts_rs::TS;

use crate::{filaments, maintenance, projects, spools, state::AppState};

/// What a hit is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum SearchKind {
    Printer,
    File,
    Spool,
    Filament,
    Project,
    Job,
    Task,
}

/// One palette result.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct SearchHit {
    pub kind: SearchKind,
    #[ts(type = "number")]
    pub id: i64,
    pub title: String,
    /// One line of context (material and grams, folder, printer…).
    pub subtitle: Option<String>,
    /// App route that opens the record (e.g. `/filament?spool=42`).
    pub href: String,
    /// Swatch colours, `RRGGBB` (spools and filaments; empty otherwise).
    pub colours: Vec<String>,
}

/// `GET /api/search`.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct SearchResults {
    /// Grouped by kind in the order of [`SearchKind`], best first within a kind.
    pub hits: Vec<SearchHit>,
    /// Kinds that could not be searched (spools and filaments while filament
    /// tracking is off or Spoolman is down).
    pub unavailable: Vec<SearchKind>,
}

/// The query's words, lower-cased. A leading `#` before a 6-digit hex colour
/// is dropped so `#ff0000` matches a stored `FF0000`.
pub fn words(q: &str) -> Vec<String> {
    q.split_whitespace()
        .map(|w| {
            let w = w.to_lowercase();
            match w.strip_prefix('#') {
                Some(hex) if hex.len() == 6 && hex.chars().all(|c| c.is_ascii_hexdigit()) => {
                    hex.to_string()
                }
                _ => w,
            }
        })
        .collect()
}

/// Every word appears in one of `fields` (case ignored).
pub fn matches(words: &[String], fields: &[&str]) -> bool {
    let hay = fields.join("\u{1f}").to_lowercase();
    words.iter().all(|w| hay.contains(w.as_str()))
}

/// Lower is better: 0 title equals the query, 1 title starts with it,
/// 2 a title word starts with the first query word, 3 anything else.
pub fn rank(title: &str, q: &str) -> u8 {
    let t = title.to_lowercase();
    let q = q.trim().to_lowercase();
    if t == q {
        0
    } else if t.starts_with(&q) {
        1
    } else if q.split_whitespace().next().is_some_and(|first| {
        t.split_whitespace().any(|tw| {
            tw.trim_start_matches('#')
                .starts_with(first.trim_start_matches('#'))
        })
    }) {
        2
    } else {
        3
    }
}

/// Keep the best `limit` hits (stable within equal rank).
fn best(mut hits: Vec<SearchHit>, q: &str, limit: usize) -> Vec<SearchHit> {
    hits.sort_by_key(|h| rank(&h.title, q));
    hits.truncate(limit);
    hits
}

fn grams(g: Option<f64>) -> String {
    g.map_or_else(|| "? g".to_string(), |g| format!("{g:.0} g"))
}

/// Run the search. `limit` caps each kind.
pub async fn search(state: &AppState, q: &str, limit: usize) -> Result<SearchResults, AppError> {
    let w = words(q);
    let mut out = SearchResults {
        hits: vec![],
        unavailable: vec![],
    };
    if w.is_empty() {
        return Ok(out);
    }
    let pool = &state.foreman_db.pool;

    // Printers.
    let printers = repo::printer::list(pool).await?;
    let hits = printers
        .iter()
        .filter(|p| {
            let fw = format!("{:?}", p.firmware);
            let tags = p.tags.join(" ");
            matches(
                &w,
                &[&p.name, &fw, &tags, p.primary_url.as_deref().unwrap_or("")],
            )
        })
        .map(|p| SearchHit {
            kind: SearchKind::Printer,
            id: p.id,
            title: p.name.clone(),
            subtitle: Some(format!("{:?}", p.firmware).to_lowercase()),
            href: format!("/printer/{}", p.id),
            colours: vec![],
        })
        .collect();
    out.hits.extend(best(hits, q, limit));

    // Library files (any format), by path.
    let files = state.library.search_files(q, limit * 4).await?;
    let hits = files
        .into_iter()
        .map(|e| {
            let folder = e.path.rsplit_once('/').map(|(d, _)| d.to_string());
            SearchHit {
                kind: SearchKind::File,
                id: e.id,
                title: e.name.clone(),
                subtitle: Some(
                    folder.map_or_else(|| "Library".to_string(), |d| format!("Library / {d}")),
                ),
                href: format!("/library?file={}", e.id),
                colours: vec![],
            }
        })
        .collect();
    out.hits.extend(best(hits, q, limit));

    // Spools and filaments: only with filament tracking on and Spoolman up.
    match state.tracking.spools() {
        Some(sm) => {
            match spools::all(sm, false).await {
                Ok(all) => {
                    let hits = all
                        .iter()
                        .filter(|s| {
                            let id = format!("#{}", s.id);
                            let colours = s.multi_color_hexes.join(" ");
                            matches(
                                &w,
                                &[
                                    &id,
                                    &s.name,
                                    s.vendor.as_deref().unwrap_or(""),
                                    s.material.as_deref().unwrap_or(""),
                                    s.modifier.as_deref().unwrap_or(""),
                                    s.location.as_deref().unwrap_or(""),
                                    s.color_hex.as_deref().unwrap_or(""),
                                    &colours,
                                    s.lot_nr.as_deref().unwrap_or(""),
                                ],
                            )
                        })
                        .map(|s| {
                            let mut sub = vec![
                                s.material.clone().unwrap_or_else(|| "?".into()),
                                grams(s.remaining_weight),
                            ];
                            if let Some(v) = &s.vendor {
                                sub.push(v.clone());
                            }
                            if let Some(l) = s.location.as_deref().filter(|l| !l.trim().is_empty())
                            {
                                sub.push(l.to_string());
                            }
                            SearchHit {
                                kind: SearchKind::Spool,
                                id: s.id,
                                title: format!("#{} {}", s.id, s.name),
                                subtitle: Some(sub.join(" · ")),
                                href: format!("/filament?spool={}", s.id),
                                colours: if s.multi_color_hexes.is_empty() {
                                    s.color_hex.iter().cloned().collect()
                                } else {
                                    s.multi_color_hexes.clone()
                                },
                            }
                        })
                        .collect::<Vec<_>>();
                    // "#1" means spool 1 before #11, #12…
                    let exact: Vec<i64> = w
                        .iter()
                        .filter_map(|x| x.strip_prefix('#')?.parse().ok())
                        .collect();
                    let mut hits = best(hits, q, usize::MAX);
                    hits.sort_by_key(|h| !exact.contains(&h.id));
                    hits.truncate(limit);
                    out.hits.extend(hits);
                }
                Err(e) => {
                    debug!(error = %e, "search: spools unavailable");
                    out.unavailable.push(SearchKind::Spool);
                }
            }
            match filaments::filaments(sm).await {
                Ok(all) => {
                    let hits = all
                        .iter()
                        .filter(|f| {
                            let mods = f.modifiers.join(" ");
                            let colours = f.colours.join(" ");
                            matches(
                                &w,
                                &[
                                    &f.name,
                                    f.vendor.as_deref().unwrap_or(""),
                                    f.material.as_deref().unwrap_or(""),
                                    &mods,
                                    &colours,
                                ],
                            )
                        })
                        .map(|f| SearchHit {
                            kind: SearchKind::Filament,
                            id: f.id,
                            title: f.name.clone(),
                            subtitle: Some(
                                [f.material.clone(), f.vendor.clone()]
                                    .into_iter()
                                    .flatten()
                                    .collect::<Vec<_>>()
                                    .join(" · "),
                            )
                            .filter(|s| !s.is_empty()),
                            href: format!("/filament?tab=filaments&filament={}", f.id),
                            colours: f.colours.clone(),
                        })
                        .collect();
                    out.hits.extend(best(hits, q, limit));
                }
                Err(e) => {
                    debug!(error = %e, "search: filaments unavailable");
                    out.unavailable.push(SearchKind::Filament);
                }
            }
        }
        None => out
            .unavailable
            .extend([SearchKind::Spool, SearchKind::Filament]),
    }

    // Projects (open and closed).
    let all = projects::list(state).await?;
    let hits = all
        .iter()
        .filter(|p| {
            matches(
                &w,
                &[&p.name, p.template_name.as_deref().unwrap_or(""), &p.status],
            )
        })
        .map(|p| SearchHit {
            kind: SearchKind::Project,
            id: p.id,
            title: p.name.clone(),
            subtitle: Some(match &p.due_date {
                Some(d) => format!("{} · due {d}", p.status),
                None => p.status.clone(),
            }),
            href: format!("/projects/{}", p.id),
            colours: p.swatches.clone(),
        })
        .collect();
    out.hits.extend(best(hits, q, limit));

    // Jobs: newest first, by file name; then printer name and material.
    let (jobs, _) = repo::job::list(
        pool,
        &repo::job::JobFilter {
            limit: 500,
            ..Default::default()
        },
    )
    .await?;
    let hits = jobs
        .iter()
        .filter(|j| {
            matches(
                &w,
                &[
                    &j.file_name,
                    &j.printer_name,
                    j.material.as_deref().unwrap_or(""),
                ],
            )
        })
        .take(limit * 4)
        .map(|j| SearchHit {
            kind: SearchKind::Job,
            id: j.id,
            title: j.file_name.clone(),
            subtitle: Some(format!(
                "{} · {} · {}",
                j.printer_name,
                j.started_at.get(..10).unwrap_or(&j.started_at),
                serde_json::to_value(j.end)
                    .ok()
                    .and_then(|v| v.as_str().map(str::to_string))
                    .unwrap_or_default()
            )),
            href: format!("/jobs?tab=history&job={}", j.id),
            colours: vec![],
        })
        .collect();
    out.hits.extend(best(hits, q, limit));

    // Service tasks.
    let ov = maintenance::overview(pool, None).await?;
    let hits = ov
        .tasks
        .iter()
        .filter(|t| {
            matches(
                &w,
                &[
                    &t.task.name,
                    &t.printer_name,
                    t.task.notes.as_deref().unwrap_or(""),
                ],
            )
        })
        .map(|t| SearchHit {
            kind: SearchKind::Task,
            id: t.task.id,
            title: t.task.name.clone(),
            subtitle: Some(t.printer_name.clone()),
            href: format!("/service?task={}", t.task.id),
            colours: vec![],
        })
        .collect();
    out.hits.extend(best(hits, q, limit));

    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_lowercase_and_hex() {
        assert_eq!(words("  PLA  Black "), vec!["pla", "black"]);
        assert_eq!(words("#FF0000 #42"), vec!["ff0000", "#42"]);
    }

    #[test]
    fn every_word_must_match_somewhere() {
        let w = words("pla black");
        assert!(matches(&w, &["Black", "PLA"]));
        assert!(!matches(&w, &["Black", "PETG"]));
        assert!(matches(&words("#4"), &["#42"]));
    }

    #[test]
    fn rank_prefers_exact_then_prefix() {
        assert_eq!(rank("Benchy", "benchy"), 0);
        assert_eq!(rank("Benchy v2", "bench"), 1);
        assert_eq!(rank("#42 Black", "black"), 2);
        assert_eq!(rank("#42 Black", "42"), 2);
        assert_eq!(rank("Matte Black", "att"), 3);
    }
}
