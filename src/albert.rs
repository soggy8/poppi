//! Bring over what was launched with Albert, so ranking already knows the
//! user's habits ("f" is Files, "c" is the editor) on the first day.
//!
//! Albert keeps its activations in an SQLite file. Poppi has no SQLite of
//! its own; Python's built-in module (always present on Fedora, Arch, Debian
//! and Ubuntu desktops) or the `sqlite3` tool reads it.

use crate::usage::PastLaunch;
use std::path::{Path, PathBuf};
use std::process::Command;

const QUERY: &str = "select cast(strftime('%s', timestamp) as integer) as t, \
     coalesce(query, '') as q, item_id as i from activation \
     where extension_id = 'applications' and item_id is not null and item_id != ''";

const PYTHON: &str = r#"
import json, pathlib, sqlite3, sys
uri = pathlib.Path(sys.argv[1]).resolve().as_uri() + "?mode=ro"
db = sqlite3.connect(uri, uri=True, timeout=2)
print(json.dumps([[t or 0, q, i] for t, q, i in db.execute(sys.argv[2])]))
"#;

pub fn history_path() -> Option<PathBuf> {
    dirs::data_dir()
        .map(|dir| dir.join("albert").join("albert.db"))
        .filter(|path| path.is_file())
}

/// App launches recorded by Albert, oldest first.
pub fn read_launches(db: &Path) -> Result<Vec<PastLaunch>, String> {
    let output = Command::new("python3")
        .arg("-I")
        .arg("-c")
        .arg(PYTHON)
        .arg(db)
        .arg(QUERY)
        .output()
        .ok()
        .filter(|out| out.status.success())
        .or_else(|| {
            Command::new("sqlite3")
                .args(["-readonly", "-json"])
                .arg(db)
                .arg(QUERY)
                .output()
                .ok()
                .filter(|out| out.status.success())
        })
        .ok_or("neither python3 nor sqlite3 could read Albert's history")?;
    parse(&String::from_utf8_lossy(&output.stdout))
}

/// Python prints `[[time, query, item], …]`; `sqlite3 -json` prints
/// `[{"t": …, "q": …, "i": …}, …]` (or nothing for no rows).
fn parse(text: &str) -> Result<Vec<PastLaunch>, String> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(Vec::new());
    }
    let rows: Vec<serde_json::Value> = serde_json::from_str(text).map_err(|e| e.to_string())?;
    let mut launches: Vec<PastLaunch> = rows
        .iter()
        .filter_map(|row| {
            let (t, q, i) = match row {
                serde_json::Value::Array(cols) => (cols.first()?, cols.get(1)?, cols.get(2)?),
                serde_json::Value::Object(cols) => (cols.get("t")?, cols.get("q")?, cols.get("i")?),
                _ => return None,
            };
            let item = i.as_str()?.trim();
            if item.is_empty() || item.contains('/') {
                return None;
            }
            Some(PastLaunch {
                when: t.as_u64().unwrap_or(0),
                query: q.as_str().unwrap_or("").to_string(),
                id: if item.ends_with(".desktop") {
                    item.to_string()
                } else {
                    format!("{item}.desktop")
                },
            })
        })
        .collect();
    launches.sort_by_key(|launch| launch.when);
    Ok(launches)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_output_shapes_parse() {
        let python =
            r#"[[1738018830, "fil", "org.gnome.Nautilus"], [5, "", "cursor"], [6, "x", ""]]"#;
        let launches = parse(python).unwrap();
        assert_eq!(launches.len(), 2);
        assert_eq!(launches[0].id, "cursor.desktop");
        assert_eq!(launches[1].id, "org.gnome.Nautilus.desktop");
        assert_eq!(launches[1].query, "fil");
        assert_eq!(launches[1].when, 1738018830);

        let cli = r#"[{"t":7,"q":"v","i":"viber"}]"#;
        let launches = parse(cli).unwrap();
        assert_eq!(launches[0].id, "viber.desktop");
        assert!(parse("").unwrap().is_empty());
        assert!(parse("not json").is_err());
    }

    #[test]
    fn a_real_albert_database_is_read() {
        let dir = std::env::temp_dir().join(format!("poppi-albert-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let db = dir.join("albert.db");
        let made = Command::new("python3")
            .arg("-I")
            .arg("-c")
            .arg(
                "import sqlite3,sys; d=sqlite3.connect(sys.argv[1]); \
                 d.execute('CREATE TABLE activation (timestamp INTEGER DEFAULT CURRENT_TIMESTAMP, query TEXT, extension_id, item_id TEXT, action_id TEXT)'); \
                 d.execute(\"insert into activation values ('2026-01-02 03:04:05','fi','applications','org.gnome.Nautilus','launch')\"); \
                 d.execute(\"insert into activation values ('2026-01-02 03:04:06','zen','kill','123','terminate')\"); \
                 d.commit()",
            )
            .arg(&db)
            .status()
            .is_ok_and(|status| status.success());
        if made {
            let launches = read_launches(&db).unwrap();
            assert_eq!(launches.len(), 1);
            assert_eq!(launches[0].id, "org.gnome.Nautilus.desktop");
            assert_eq!(launches[0].when, 1767323045);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
