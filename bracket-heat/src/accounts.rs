//! Customer accounts drawn over the address layer, written by
//! an offline export from the ISP customer & billing management software. One file can
//! serve every operator: each map only asks for the accounts in its view.
//! Rows: lat, lon, status (0 Active, 1 Suspended, 2 Inactive), account ID,
//! account name, plan. Optional: without the file the layer is empty.
//! Re-read when the file's modification time changes.
use parking_lot::RwLock;
use serde_json::{json, Value};
use std::path::PathBuf;
use std::time::SystemTime;

struct Row { lat: f64, lon: f64, status: u8, id: String, name: String, plan: String }

#[derive(Default)]
struct Accounts { path: PathBuf, mtime: Option<SystemTime>, meta: Value, rows: Vec<Row> }

lazy_static::lazy_static! {
    static ref ACCOUNTS: RwLock<Accounts> = RwLock::new(Accounts::default());
}

const STATUSES: [&str; 3] = ["active", "suspended", "inactive"];

pub fn init(path: PathBuf) { ACCOUNTS.write().path = path; refresh(); }

fn parse_row(r: &Value) -> Option<Row> {
    let (lat, lon) = (r.get(0)?.as_f64()?, r.get(1)?.as_f64()?);
    if !lat.is_finite() || !lon.is_finite() { return None; }
    let s = |i: usize| r.get(i).and_then(Value::as_str).unwrap_or("").to_string();
    Some(Row { lat, lon, status: r.get(2)?.as_u64()?.min(2) as u8, id: s(3), name: s(4), plan: s(5) })
}

fn refresh() {
    let (path, known) = { let a = ACCOUNTS.read(); (a.path.clone(), a.mtime) };
    let mtime = std::fs::metadata(&path).and_then(|m| m.modified()).ok();
    if mtime == known { return; }
    let mut a = ACCOUNTS.write();
    a.mtime = mtime; a.rows.clear(); a.meta = Value::Null;
    let Some(doc) = std::fs::read_to_string(&path).ok().and_then(|s| serde_json::from_str::<Value>(&s).ok()) else { return };
    a.meta = doc.get("meta").cloned().unwrap_or(Value::Null);
    if let Some(rows) = doc.get("rows").and_then(Value::as_array) { a.rows = rows.iter().filter_map(parse_row).collect(); }
    println!("  accounts: {} rows from {}", a.rows.len(), path.display());
}

pub struct Hit { pub status: &'static str, pub id: String, pub name: String, pub plan: String, pub dist_m: f64 }

/// Accounts within `radius_m` of a point, current customers first, then nearest.
pub fn near(lat: f64, lon: f64, radius_m: f64, max: usize) -> Vec<Hit> {
    refresh();
    let a = ACCOUNTS.read();
    let (dlat, dlon) = (radius_m / 111_320.0, radius_m / (111_320.0 * lat.to_radians().cos()));
    let mut hits: Vec<Hit> = a.rows.iter()
        .filter(|r| (r.lat - lat).abs() <= dlat && (r.lon - lon).abs() <= dlon)
        .map(|r| {
            let (dy, dx) = ((r.lat - lat) * 111_320.0, (r.lon - lon) * 111_320.0 * lat.to_radians().cos());
            Hit { status: STATUSES[r.status as usize], id: r.id.clone(), name: r.name.clone(), plan: r.plan.clone(), dist_m: dx.hypot(dy) }
        })
        .filter(|h| h.dist_m <= radius_m)
        .collect();
    hits.sort_by(|x, y| (x.status == "inactive").cmp(&(y.status == "inactive")).then(x.dist_m.total_cmp(&y.dist_m)));
    hits.truncate(max);
    hits
}

/// Accounts inside the box. Above `limit` only counts are returned.
/// Output row: lat, lon, status, account ID, account name, plan.
pub fn query(swlat: f64, swlon: f64, nelat: f64, nelon: f64, limit: usize) -> Value {
    refresh();
    let a = ACCOUNTS.read();
    let mut by_status = std::collections::BTreeMap::<&str, usize>::new();
    let mut out = Vec::new();
    for r in a.rows.iter().filter(|r| r.lat >= swlat && r.lat <= nelat && r.lon >= swlon && r.lon <= nelon) {
        *by_status.entry(STATUSES[r.status as usize]).or_default() += 1;
        if out.len() <= limit { out.push(json!([r.lat, r.lon, STATUSES[r.status as usize], r.id, r.name, r.plan])); }
    }
    let in_view: usize = by_status.values().sum();
    let truncated = in_view > limit;
    json!({ "meta": a.meta, "total": a.rows.len(), "in_view": in_view, "by_status": by_status,
            "truncated": truncated, "rows": if truncated { vec![] } else { out } })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn filters_by_box_and_truncates() {
        let dir = std::env::temp_dir().join(format!("bh-accounts-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("accounts.json");
        std::fs::write(&f, r#"{"meta":{"generated":"2026-12-04"},"rows":[
            [41.3,-105.6,0,"100","A","Home 30x10"],
            [41.4,-105.5,1,"123","B","Basic"],
            [41.5,-105.4,2,"456","C",""],
            [44.0,-100.0,0,"789","Far","x"]]}"#).unwrap();
        init(f);
        let q = query(41.0, -106.0, 42.0, -105.0, 10);
        assert_eq!(q["in_view"], 3);
        assert_eq!(q["by_status"]["suspended"], 1);
        assert_eq!(q["rows"][0][2], "active");
        assert_eq!(q["rows"][2][5], "");
        let t = query(41.0, -106.0, 42.0, -105.0, 2);
        assert_eq!(t["truncated"], true);
        assert_eq!(t["rows"].as_array().unwrap().len(), 0);
        std::fs::remove_dir_all(&dir).ok();
    }
}
