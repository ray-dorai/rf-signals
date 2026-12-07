//! Operator-specific text and branding, read once at startup from the JSON file
//! named by `BRACKET_HEAT_SITE_TEXT` and kept outside the source tree. Without
//! it the legend shows no install failure rates, customers get no account link
//! and active customers no logo. Keys:
//!   rates_measured_on     network (isp.ron name) the failure rates come from
//!   rates_note_measured   legend footnote on that network
//!   rates_note_other      legend footnote everywhere else
//!   legend.{clear,check,pole,obstructed}.{label,title}
//!   crm_name              what the customer & billing system is called in labels
//!   account_url           its account page, with {id} for the account ID
//!   active_mark           PNG drawn on active customers' dots
//!   service_area          { bounds: {south, west, north, east}, regions: ["XX", ...],
//!                           outside_message }: the map cannot pan outside bounds,
//!                           and search keeps only results whose address has one
//!                           of the region codes before the postcode. Unset = anywhere.
//! See site-text.example.json.
use serde_json::Value;
use std::path::PathBuf;
use std::sync::OnceLock;

static SITE: OnceLock<Value> = OnceLock::new();

pub fn init(path: &str) {
    let v = if path.is_empty() { Value::Null } else {
        match std::fs::read_to_string(path).map_err(|e| e.to_string())
            .and_then(|s| serde_json::from_str(&s).map_err(|e| e.to_string())) {
            Ok(v) => v,
            Err(e) => { eprintln!("WARNING: site text {} unreadable ({}).", path, e); Value::Null }
        }
    };
    let _ = SITE.set(v);
}

/// A string at a '/'-separated path, e.g. "legend/clear/title".
pub fn text(path: &str) -> Option<String> {
    let mut v = SITE.get()?;
    for k in path.split('/') { v = v.get(k)?; }
    v.as_str().filter(|s| !s.is_empty()).map(str::to_string)
}

pub fn account_url() -> Option<String> { text("account_url") }

/// Name of the customer & billing system, as the panel and dot hovers label it.
pub fn crm_name() -> String { text("crm_name").unwrap_or_else(|| "ISP customer & billing management software".to_string()) }

/// A value as JSON for the page, or `null`.
pub fn json(key: &str) -> String {
    SITE.get().and_then(|v| v.get(key)).map(|v| v.to_string()).unwrap_or_else(|| "null".to_string())
}

pub fn active_mark() -> Option<PathBuf> { text("active_mark").map(PathBuf::from).filter(|p| p.is_file()) }
