//! How often and how recently things were launched, used for ranking.

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

const DAY: u64 = 86_400;

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
struct Record {
    count: u32,
    /// Unix time of the last launch; 0 when unknown.
    last: u64,
}

/// Older files stored a bare launch count per id.
#[derive(Deserialize)]
#[serde(untagged)]
enum Stored {
    Record(Record),
    Count(u32),
}

#[derive(Debug, Default)]
pub struct Usage {
    records: HashMap<String, Record>,
    path: Option<PathBuf>,
    /// What was picked for what was typed: query -> id -> record. Lets
    /// "te" + Enter open the terminal you always pick for it.
    picks: HashMap<String, HashMap<String, Record>>,
    picks_path: Option<PathBuf>,
}

/// Most `boost` adds to a score.
pub const MAX_BOOST: i64 = 50;
/// Typed queries remembered at most; the least recently used go first.
const MAX_PICK_QUERIES: usize = 2000;
/// Most a learned pick adds to a score: enough to beat a better kind of
/// text match (a keyword over a name), not enough to surface junk.
const MAX_PICK_BOOST: f64 = 300.0;

/// One launch recorded by another launcher.
#[derive(Debug, Clone, PartialEq)]
pub struct PastLaunch {
    /// Unix time; 0 when unknown.
    pub when: u64,
    pub query: String,
    /// Desktop file id, e.g. `org.gnome.Nautilus.desktop`.
    pub id: String,
}

fn normalize_query(query: &str) -> String {
    query
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Recent use counts fully; old habits fade but never vanish.
fn recency_weight(age_secs: u64) -> f64 {
    match age_secs / DAY {
        0..=3 => 1.0,
        4..=14 => 0.8,
        15..=60 => 0.5,
        _ => 0.3,
    }
}

impl Usage {
    fn default_path() -> Option<PathBuf> {
        dirs::state_dir()
            .or_else(dirs::data_local_dir)
            .map(|dir| dir.join("poppi_launcher").join("usage.json"))
    }

    pub fn load() -> Self {
        let mut usage = Self::load_from(Self::default_path());
        usage.picks_path = Self::default_path().map(|p| p.with_file_name("picks.json"));
        usage.picks = usage
            .picks_path
            .as_ref()
            .and_then(|p| std::fs::read_to_string(p).ok())
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default();
        usage
    }

    pub fn load_from(path: Option<PathBuf>) -> Self {
        let stored: HashMap<String, Stored> = path
            .as_ref()
            .and_then(|p| std::fs::read_to_string(p).ok())
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default();
        let records = stored
            .into_iter()
            .map(|(id, stored)| {
                let record = match stored {
                    Stored::Record(record) => record,
                    Stored::Count(count) => Record { count, last: 0 },
                };
                (id, record)
            })
            .collect();
        Self {
            records,
            path,
            ..Self::default()
        }
    }

    #[cfg(test)]
    pub fn count(&self, id: &str) -> u32 {
        self.records.get(id).map(|r| r.count).unwrap_or(0)
    }

    /// Frecency: logarithmic in the number of launches, scaled down as the
    /// last launch recedes. 0 for things never launched.
    pub fn frecency_at(&self, id: &str, now: u64) -> f64 {
        match self.records.get(id) {
            Some(record) if record.count > 0 => {
                (f64::from(record.count) + 1.0).ln()
                    * recency_weight(now.saturating_sub(record.last))
            }
            _ => 0.0,
        }
    }

    pub fn frecency(&self, id: &str) -> f64 {
        self.frecency_at(id, now())
    }

    /// Score bonus: enough to win ties and near ties, never enough to bury a
    /// clearly better text match.
    pub fn boost(&self, id: &str) -> i64 {
        ((self.frecency(id) * 10.0) as i64).min(MAX_BOOST)
    }

    /// `boost` of every id starting with `prefix` that has one, keyed by
    /// the rest of the id: ranking a long list then needs no id per item.
    pub fn boosts_under(&self, prefix: &str) -> HashMap<&str, i64> {
        self.records
            .keys()
            .filter_map(|id| Some((id.strip_prefix(prefix)?, self.boost(id))))
            .filter(|(_, boost)| *boost > 0)
            .collect()
    }

    /// Remember that `id` was picked after typing `query`, and count the launch.
    pub fn record_pick(&mut self, query: &str, id: &str) {
        if self.add_pick(query, id, now()) {
            self.trim_picks();
            self.save_picks();
        }
        self.record(id);
    }

    fn add_pick(&mut self, query: &str, id: &str, when: u64) -> bool {
        let query = normalize_query(query);
        if query.is_empty() || query.chars().count() > 64 {
            return false;
        }
        let record = self
            .picks
            .entry(query)
            .or_default()
            .entry(id.to_string())
            .or_insert(Record { count: 0, last: 0 });
        record.count += 1;
        record.last = record.last.max(when);
        true
    }

    fn trim_picks(&mut self) {
        let newest =
            |ids: &HashMap<String, Record>| ids.values().map(|r| r.last).max().unwrap_or(0);
        while self.picks.len() > MAX_PICK_QUERIES {
            let Some(oldest) = self
                .picks
                .iter()
                .min_by_key(|(_, ids)| newest(ids))
                .map(|(q, _)| q.clone())
            else {
                break;
            };
            self.picks.remove(&oldest);
        }
    }

    /// Nothing has been launched with Poppi yet: no counts, no picks, and
    /// no files for them.
    pub fn is_new(&self) -> bool {
        self.records.is_empty()
            && self.picks.is_empty()
            && !self.path.as_ref().is_some_and(|p| p.exists())
            && !self.picks_path.as_ref().is_some_and(|p| p.exists())
    }

    /// Count launches made with another launcher as if made here, with
    /// their original times, and save. Returns how many were taken.
    pub fn import(&mut self, launches: &[PastLaunch]) -> usize {
        for launch in launches {
            let record = self
                .records
                .entry(launch.id.clone())
                .or_insert(Record { count: 0, last: 0 });
            record.count += 1;
            record.last = record.last.max(launch.when);
            self.add_pick(&launch.query, &launch.id, launch.when);
        }
        if !launches.is_empty() {
            self.trim_picks();
            self.save_picks();
            if let Err(e) = self.save() {
                eprintln!("Could not save usage data: {}", e);
            }
        }
        launches.len()
    }

    /// Score bonus per id for what has been picked after typing `query` or
    /// something it begins ("fi" counts picks made after "fire", at half
    /// weight). Computed once per keystroke.
    pub fn pick_boosts(&self, query: &str) -> HashMap<String, i64> {
        let query = normalize_query(query);
        let mut weights: HashMap<&str, f64> = HashMap::new();
        if query.is_empty() {
            return HashMap::new();
        }
        let now = now();
        for (typed, ids) in &self.picks {
            let factor = if *typed == query {
                1.0
            } else if typed.starts_with(&query) {
                0.5
            } else {
                continue;
            };
            for (id, record) in ids {
                *weights.entry(id.as_str()).or_default() += factor
                    * f64::from(record.count)
                    * recency_weight(now.saturating_sub(record.last));
            }
        }
        weights
            .into_iter()
            .map(|(id, weight)| {
                let boost = (120.0 * (1.0 + weight).ln()).min(MAX_PICK_BOOST);
                (id.to_string(), boost as i64)
            })
            .collect()
    }

    fn save_picks(&self) {
        let Some(path) = &self.picks_path else {
            return;
        };
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(text) = serde_json::to_string(&self.picks) {
            if let Err(e) = crate::utils::write_atomically(path, &text, None) {
                eprintln!("Could not save usage data: {}", e);
            }
        }
    }

    pub fn record(&mut self, id: &str) {
        let record = self
            .records
            .entry(id.to_string())
            .or_insert(Record { count: 0, last: 0 });
        record.count += 1;
        record.last = now();
        if let Err(e) = self.save() {
            eprintln!("Could not save usage data: {}", e);
        }
    }

    fn save(&self) -> Result<(), String> {
        let Some(path) = &self.path else {
            return Ok(());
        };
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let text = serde_json::to_string(&self.records).map_err(|e| e.to_string())?;
        crate::utils::write_atomically(path, &text, None).map_err(|e| e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn imported_launches_count_as_picks_with_their_times() {
        let mut usage = Usage::default();
        assert!(usage.is_new());
        let launch = |when, query: &str, id: &str| PastLaunch {
            when,
            query: query.to_string(),
            id: id.to_string(),
        };
        let recent = now() - 60;
        let taken = usage.import(&[
            launch(recent, "f", "files.desktop"),
            launch(recent, "F ", "files.desktop"),
            launch(recent, "f", "firefox.desktop"),
            launch(0, "", "old.desktop"),
        ]);
        assert_eq!(taken, 4);
        assert!(!usage.is_new());
        assert_eq!(usage.count("files.desktop"), 2);
        assert_eq!(usage.count("old.desktop"), 1);
        let boosts = usage.pick_boosts("f");
        assert!(boosts["files.desktop"] > boosts["firefox.desktop"]);
        assert!(!boosts.contains_key("old.desktop"));
    }

    #[test]
    fn boost_grows_with_use_and_is_capped() {
        let mut usage = Usage::load_from(None);
        assert_eq!(usage.boost("a"), 0);
        usage.record("a");
        let once = usage.boost("a");
        assert!(once > 0);
        for _ in 0..10 {
            usage.record("a");
        }
        assert!(usage.boost("a") > once);
        usage.records.get_mut("a").unwrap().count = 1_000_000;
        assert_eq!(usage.boost("a"), 50);
    }

    #[test]
    fn picks_are_learned_per_query_and_by_prefix() {
        let mut usage = Usage::load_from(None);
        usage.record_pick("Te", "kitty.desktop");
        usage.record_pick("te", "kitty.desktop");
        usage.record_pick("terminal", "org.gnome.Terminal.desktop");

        let boosts = usage.pick_boosts("te");
        // Picked twice for exactly this, once for something longer.
        assert!(boosts["kitty.desktop"] > boosts["org.gnome.Terminal.desktop"]);
        assert!(boosts["kitty.desktop"] <= MAX_PICK_BOOST as i64);
        // A longer query only counts its own picks and longer ones.
        let boosts = usage.pick_boosts("ter");
        assert!(!boosts.contains_key("kitty.desktop"));
        assert!(boosts.contains_key("org.gnome.Terminal.desktop"));
        assert!(usage.pick_boosts("").is_empty());
        // Picks are launches too.
        assert_eq!(usage.count("kitty.desktop"), 2);
    }

    #[test]
    fn recent_use_outranks_old_habits() {
        let mut usage = Usage::load_from(None);
        let now = 1_000 * DAY;
        usage.records.insert(
            "old".into(),
            Record {
                count: 40,
                last: now - 200 * DAY,
            },
        );
        usage.records.insert(
            "new".into(),
            Record {
                count: 8,
                last: now - DAY,
            },
        );
        assert!(usage.frecency_at("new", now) > usage.frecency_at("old", now));
        // Still remembered, just weaker.
        assert!(usage.frecency_at("old", now) > 0.0);
        assert_eq!(usage.frecency_at("never", now), 0.0);
    }

    #[test]
    fn counts_persist_and_old_format_loads() {
        let path =
            std::env::temp_dir().join(format!("poppi-usage-test-{}.json", std::process::id()));
        std::fs::write(&path, r#"{"legacy.desktop": 7}"#).unwrap();

        let mut usage = Usage::load_from(Some(path.clone()));
        assert_eq!(usage.count("legacy.desktop"), 7);
        usage.record("firefox.desktop");
        usage.record("firefox.desktop");

        let reloaded = Usage::load_from(Some(path.clone()));
        assert_eq!(reloaded.count("firefox.desktop"), 2);
        assert_eq!(reloaded.count("legacy.desktop"), 7);
        assert!(reloaded.frecency("firefox.desktop") > 0.0);
        let _ = std::fs::remove_file(&path);
    }
}
