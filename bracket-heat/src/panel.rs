//! The side panel, rendered on the server as HTML fragments: what we can sell
//! at a point (verdict, plans, other options, path sparklines, customer), a
//! tower's APs, and the full path profile. The page swaps these in; the only
//! data it needs back is the survey lines, carried in a JSON script tag.
//! Wording is the reviewed UI copy; change it only with the operator's review.
use crate::calculators::{self, clearshot, Disposition, PossibleLink};
use crate::catalog::{Catalog, Package};
use crate::data_defs::{Tower, AP};
use crate::{accounts, address_layer, site, WISP};
use rf_signal_algorithms::LatLon;
use serde_json::json;
use std::fmt::Write;

/// The survey's mount ceiling, as the address layer is surveyed.
pub const SURVEY_HEIGHT_M: f64 = 4.0;
const ADDRESS_RADIUS_M: f64 = 30.0;
const CUSTOMER_RADIUS_M: f64 = 25.0;
const MAX_SPARKLINES: usize = 3;
const KM_PER_MI: f64 = 1.609344;
const FT_PER_M: f64 = 3.28084;

pub fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;").replace('\'', "&#39;")
}
fn mi(km: f64) -> String { format!("{:.1}", km / KM_PER_MI) }
fn dbm(v: f64) -> String { format!("{}{} dBm", if v.round() < 0.0 { "\u{2212}" } else { "" }, v.round().abs()) }
fn m_ft(m: f64) -> String { format!("{:.0} m ({:.0} ft)", m, m * FT_PER_M) }

/// Grade as the legend names it, with "pole likely" split out of check mount.
fn grade_kind(l: &PossibleLink) -> &'static str {
    match l.disposition {
        Disposition::Clear => "clear",
        Disposition::CheckMount if l.roof == Some(clearshot::Roof::Blocked) => "pole",
        Disposition::CheckMount => "check",
        Disposition::Unverified => "nolidar",
        Disposition::Obstructed => "obstructed",
    }
}
fn grade_name(kind: &str) -> &'static str {
    match kind { "clear" => "Clear", "check" => "Check mount", "pole" => "Pole likely", "nolidar" => "No LiDAR", _ => "Obstructed" }
}

fn usable(m: Option<f64>) -> Option<f64> { m.filter(|v| v.is_finite() && *v <= 20.0) }

/// The lowest clear mount: at the address, or at the best spot within 15 m (up to 20 m).
fn mount_m(l: &PossibleLink) -> Option<f64> {
    match (usable(l.min_mount_agl_m), usable(l.min_mount_nearby_agl_m)) {
        (Some(a), Some(n)) => Some(a.min(n)),
        (a, n) => a.or(n),
    }
}
/// The nearby spot, when it is what makes the quoted mount lower than the address's own.
fn nearby_better_m(l: &PossibleLink) -> Option<f64> {
    let n = usable(l.min_mount_nearby_agl_m)?;
    usable(l.min_mount_agl_m).map_or(true, |a| n < a - 0.5).then_some(n)
}

/// "{tower}:{AP}", the name the planner has always shown.
fn full_name(l: &PossibleLink) -> String { format!("{}:{}", l.tower, l.name) }

fn find_ap<'a>(towers: &'a [Tower], tower: &str, ap: &str) -> Option<(&'a Tower, &'a AP)> {
    let t = towers.iter().find(|t| t.name == tower)?;
    Some((t, t.access_points.iter().find(|a| a.name == ap)?))
}

fn tech_name(cat: &Catalog, id: &str) -> String {
    cat.technologies.iter().find(|t| t.id == id).map_or_else(|| "Other".to_string(), |t| t.name.clone())
}

fn qualifies(p: &Package, tech: &str, l: &PossibleLink) -> bool {
    p.rules.iter().any(|r| r.tech == tech && l.signal >= r.min_rssi_dbm && r.max_km.map_or(true, |m| l.range_km <= m))
}

/// Survey order: best grade, then a roof or yard pole ahead of "pole likely", then strongest.
fn sort_links(links: &mut [PossibleLink]) {
    links.sort_by(|a, b| clearshot::rank(a.disposition).cmp(&clearshot::rank(b.disposition))
        .then((a.roof == Some(clearshot::Roof::Blocked)).cmp(&(b.roof == Some(clearshot::Roof::Blocked))))
        .then(b.signal.total_cmp(&a.signal)));
}

/// Every AP link at a point, in survey order.
pub fn survey(pos: &LatLon, heat_path: &str) -> Vec<PossibleLink> {
    let services = calculators::services_in_range(pos);
    let mut links = calculators::evaluate_wireless_services(pos, &services, heat_path, SURVEY_HEIGHT_M);
    sort_links(&mut links);
    links
}

fn sparkline(p: &clearshot::PathProfile) -> String {
    const W: f64 = 300.0;
    const H: f64 = 40.0;
    let (lo, hi) = p.samples.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), s|
        (lo.min(s.ground_m), hi.max(s.surface_m).max(s.line_m + s.fresnel60_m)));
    let (lo, hi) = (lo - 2.0, hi + 2.0);
    let x = |s: f64| s / p.d_m * W;
    let y = |h: f64| H - (h - lo) / (hi - lo) * H;
    let mut ground = String::new();
    let mut surface = String::new();
    let mut blocked = String::new();
    for b in buckets(&p.samples, W as usize) {
        let _ = write!(ground, "{:.1},{:.1} ", x(b.s_m), y(b.ground_m));
        let _ = write!(surface, "{:.1},{:.1} ", x(b.s_m), y(b.surface_m));
        if b.blocked { let _ = write!(blocked, "M{:.1},{:.1}v-3 ", x(b.s_m), y(b.surface_m)); }
    }
    let (first, last) = (p.samples.first().unwrap(), p.samples.last().unwrap());
    format!(concat!("<svg class='spark' viewBox='0 0 {w} {h}' preserveAspectRatio='none' width='100%' height='{h}'>",
        "<polygon class='sp-surface' points='0,{h} {surface}{w},{h}'/>",
        "<polygon class='sp-ground' points='0,{h} {ground}{w},{h}'/>",
        "<line class='sp-los' x1='0' y1='{y0:.1}' x2='{w}' y2='{y1:.1}'/>",
        "<path class='sp-blocked' d='{blocked}'/></svg>"),
        w = W, h = H, surface = surface, ground = ground, blocked = blocked,
        y0 = y(first.line_m), y1 = y(last.line_m))
}

/// Downsample to about `n` points, keeping each bucket's highest surface (so
/// a single tree survives) and marking it blocked if any sample in it was.
fn buckets(samples: &[clearshot::ProfileSample], n: usize) -> Vec<clearshot::ProfileSample> {
    let per = (samples.len() / n.max(1)).max(1);
    samples.chunks(per).map(|c| {
        let top = *c.iter().max_by(|a, b| a.surface_m.total_cmp(&b.surface_m)).unwrap();
        clearshot::ProfileSample { blocked: c.iter().any(|s| s.blocked), ..top }
    }).collect()
}

fn profile_for(l: &PossibleLink, towers: &[Tower], pos: &LatLon, heat_path: &str) -> Option<clearshot::PathProfile> {
    let (t, ap) = find_ap(towers, &l.tower, &l.name)?;
    clearshot::path_profile(&l.tower_pos, ap.height_meters.unwrap_or(t.height_meters), ap.frequency_ghz, pos, heat_path)
}

fn verdict(l: &PossibleLink, cat: &Catalog, tech: &str) -> String {
    let what = format!("{} ({}, {} mi).", esc(&full_name(l)), esc(&tech_name(cat, tech)), mi(l.range_km));
    let mount = mount_m(l).map(|m| format!(" Mount about {}.", m_ft(m))).unwrap_or_default();
    match (l.disposition, l.roof) {
        (Disposition::Clear, _) => format!("<b>Sellable.</b> {} Standard install.", what),
        (Disposition::CheckMount, Some(clearshot::Roof::Clear)) => format!("<b>Sellable as survey-install: roof mount.</b> {}{}", what, mount),
        (Disposition::CheckMount, Some(clearshot::Roof::NoBuilding)) => format!("<b>Sellable as survey-install: yard pole.</b> {}{}", what, mount),
        (Disposition::CheckMount, Some(clearshot::Roof::Blocked)) => format!("<b>Quote a pole before selling.</b> {}{}", what, mount),
        (Disposition::CheckMount, None) => format!("<b>Sellable as survey-install.</b> {}{}", what, mount),
        (Disposition::Unverified, _) => format!("<b>Survey before promising.</b> {} Trees and buildings not checked here.", what),
        (Disposition::Obstructed, _) => format!("<b>Not sellable without a technician survey.</b> Best path: {}", what),
    }
}

/// Install group of an option: grade, and for check mount where the antenna goes.
#[derive(Clone, Copy, PartialEq)]
enum Group { Clear, Roof, Yard, Pole, CheckSurvey, NoLidar, Obstructed }

fn group_of(l: &PossibleLink) -> Group {
    match (l.disposition, l.roof) {
        (Disposition::Clear, _) => Group::Clear,
        (Disposition::CheckMount, Some(clearshot::Roof::Clear)) => Group::Roof,
        (Disposition::CheckMount, Some(clearshot::Roof::NoBuilding)) => Group::Yard,
        (Disposition::CheckMount, Some(clearshot::Roof::Blocked)) => Group::Pole,
        (Disposition::CheckMount, None) => Group::CheckSurvey,
        (Disposition::Unverified, _) => Group::NoLidar,
        (Disposition::Obstructed, _) => Group::Obstructed,
    }
}

/// Group heading; `m` is the mount most of the group shares.
fn group_heading(g: Group, m: Option<f64>) -> String {
    let about = |what: &str| match m { Some(m) => format!("{}, about {}", what, m_ft(m)), None => what.to_string() };
    match g {
        Group::Clear => "Clear".into(),
        Group::Roof => format!("Check mount: {}", about("roof mount")),
        Group::Yard => format!("Check mount: {}", about("yard pole")),
        Group::Pole => format!("Pole likely: {}", about("pole")),
        Group::CheckSurvey => "Check mount: survey".into(),
        Group::NoLidar => "No LiDAR: survey".into(),
        Group::Obstructed => "Obstructed: technician survey".into(),
    }
}

/// Plan minimum signals that apply to this option (its technology, and within
/// each plan's range): (minimum dBm, plan names), lowest minimum first.
fn plan_minima(cat: &Catalog, tech: &str, l: &PossibleLink) -> Vec<(f64, Vec<String>)> {
    let mut out: Vec<(f64, Vec<String>)> = Vec::new();
    for p in &cat.packages {
        for r in p.rules.iter().filter(|r| r.tech == tech && r.max_km.map_or(true, |m| l.range_km <= m)) {
            match out.iter_mut().find(|(v, _)| *v == r.min_rssi_dbm) {
                Some((_, names)) => names.push(p.name.clone()),
                None => out.push((r.min_rssi_dbm, vec![p.name.clone()])),
            }
        }
    }
    out.sort_by(|a, b| a.0.total_cmp(&b.0));
    out
}

// The shared signal scale: ticks at -80..-50 dBm, room either side.
const SIG_LO: f64 = -85.0;
const SIG_HI: f64 = -40.0;
const SIG_W: f64 = 150.0;
fn sig_x(v: f64) -> f64 { (v.clamp(SIG_LO, SIG_HI) - SIG_LO) / (SIG_HI - SIG_LO) * SIG_W }

fn signal_axis() -> String {
    let mut s = format!("<svg class='sig' width='{w}' height='14' viewBox='0 0 {w} 14'>", w = SIG_W);
    for v in [-80.0, -70.0, -60.0, -50.0] {
        let _ = write!(s, "<text x='{:.1}' y='11' text-anchor='middle'>{}{}</text>", sig_x(v), "\u{2212}", -v as i32);
    }
    s + "</svg>"
}

fn signal_dot(l: &PossibleLink, minima: &[(f64, Vec<String>)]) -> String {
    let mut s = format!("<svg class='sig' width='{w}' height='12' viewBox='0 0 {w} 12'>", w = SIG_W);
    for v in [-80.0, -70.0, -60.0, -50.0] {
        let _ = write!(s, "<line class='grid' x1='{x:.1}' x2='{x:.1}' y1='0' y2='12'/>", x = sig_x(v));
    }
    for (v, plans) in minima {
        let _ = write!(s, "<line class='min' x1='{x:.1}' x2='{x:.1}' y1='1' y2='11'><title>Minimum for {}: {}</title></line>",
            esc(&plans.join(", ")), dbm(*v), x = sig_x(*v));
    }
    let _ = write!(s, "<circle class='dot sw-{}' cx='{:.1}' cy='6' r='3.5'/></svg>", grade_kind(l), sig_x(l.signal));
    s
}

/// "Other options", grouped: grade (and install) heading, tower with its
/// distance, then each AP with its signal on a shared dBm scale against the
/// plan minimums for its technology.
fn options_table(links: &[&PossibleLink], minima: &dyn Fn(&PossibleLink) -> Vec<(f64, Vec<String>)>) -> String {
    let rounded = |l: &PossibleLink| mount_m(l).map(|m| m.round() as i64);
    let mut h = format!("<table class='options'><caption>Other options</caption><tr><th></th><th class='sig-axis'>{}</th><th class='num'>dBm</th></tr>", signal_axis());
    let mut groups: Vec<Group> = Vec::new();
    for l in links { let g = group_of(l); if !groups.contains(&g) { groups.push(g); } }
    for g in groups {
        let members: Vec<&&PossibleLink> = links.iter().filter(|l| group_of(l) == g).collect();
        // The mount most of the group shares goes in the heading; rows that differ say their own.
        let mut counts: Vec<(Option<i64>, usize)> = Vec::new();
        for l in &members {
            let r = rounded(l);
            match counts.iter_mut().find(|c| c.0 == r) { Some(c) => c.1 += 1, None => counts.push((r, 1)) }
        }
        let common = counts.iter().max_by_key(|c| c.1).and_then(|c| c.0);
        let shows_mount = !matches!(g, Group::Clear | Group::CheckSurvey | Group::NoLidar | Group::Obstructed);
        let _ = write!(h, "<tr class='grp'><td colspan='3'><span class='sw sw-{}'></span>{}</td></tr>",
            grade_kind(members[0]), group_heading(g, if shows_mount { common.map(|m| m as f64) } else { None }));
        let mut towers: Vec<&str> = Vec::new();
        for l in &members { if !towers.contains(&l.tower.as_str()) { towers.push(&l.tower); } }
        for t in towers {
            let aps: Vec<&&&PossibleLink> = members.iter().filter(|l| l.tower == t).collect();
            let _ = write!(h, "<tr class='twr'><td colspan='3'>{} · {} mi</td></tr>", esc(t), mi(aps[0].range_km));
            for l in aps {
                let own = if shows_mount && rounded(l) != common {
                    mount_m(l).map(|m| format!(" <span class='own'>about {}</span>", m_ft(m))).unwrap_or_default()
                } else { String::new() };
                let _ = write!(h, "<tr class='ap'><td>{}{}</td><td>{}</td>{}</tr>", esc(&l.name), own, signal_dot(l, &minima(l)), signal_cell(l));
            }
        }
    }
    h + "</table>"
}

fn signal_cell(l: &PossibleLink) -> String {
    let est = matches!(l.rssi_basis, "free_space_estimate" | "vband_channel_unknown");
    let title = match (est, l.rain_fade_db) {
        (true, Some(r)) => format!(" title='Free-space estimate; in rain {} ({}% of the year).'", dbm(l.signal - r), calculators::wave_availability_pct()),
        (true, None) => " title='Free-space estimate.'".to_string(),
        (false, Some(r)) => format!(" title='In rain {} ({}% of the year).'", dbm(l.signal - r), calculators::wave_availability_pct()),
        _ => String::new(),
    };
    let v = l.signal.round();
    format!("<td class='num'{}>{}{}</td>", title, if v < 0.0 { "\u{2212}" } else { "" }, v.abs())
}

/// The address panel for a point. `label` (a search result or business name)
/// heads it when given, else the nearest surveyed address, else the coordinates.
pub fn address_panel(lat: f64, lon: f64, plan: Option<&str>, label: Option<&str>, heat_path: &str) -> String {
    let pos = LatLon::new(lat, lon);
    let cat = crate::catalog::current();
    let pkg = plan.and_then(|id| cat.packages.iter().find(|p| p.id == id));
    let all = survey(&pos, heat_path);
    let towers = WISP.read().towers.clone();
    let tech_of = |l: &PossibleLink| find_ap(&towers, &l.tower, &l.name).map_or_else(|| "other".to_string(), |(_, a)| cat.tech_of(a).to_string());
    let links: Vec<&PossibleLink> = all.iter().filter(|l| pkg.map_or(true, |p| qualifies(p, &tech_of(l), l))).collect();

    let mut h = String::new();
    let header = label.map(str::to_string)
        .or_else(|| address_layer::address_near(lat, lon, ADDRESS_RADIUS_M))
        .unwrap_or_else(|| format!("{:.5}, {:.5}", lat, lon));
    let _ = write!(h, "<h2>{}</h2>", esc(&header));

    for a in accounts::near(lat, lon, CUSTOMER_RADIUS_M, 4) {
        let status = match (a.status, a.plan.starts_with("none")) {
            ("active", true) => "Active, no internet plan",
            ("active", _) => "Active",
            ("suspended", _) => "Suspended",
            _ => "Inactive",
        };
        let plan = if a.plan.is_empty() || a.plan.starts_with("none") { "no current plan".to_string() } else { a.plan.clone() };
        let _ = write!(h, "<div class='acct acct-{kind}'><div>{name} · {system} {id}</div><div>{status} · {plan}</div>",
            kind = a.status, name = esc(&a.name), system = esc(&site::crm_name()), id = esc(&a.id), status = status, plan = esc(&plan));
        if let Some(url) = site::account_url() {
            let _ = write!(h, "<a class='btn' href='{}' target='_blank' rel='noopener'>Open in {}</a>", esc(&url.replace("{id}", &a.id)), esc(&site::crm_name()));
        }
        h.push_str("</div>");
    }

    let mut lines = Vec::new();
    match links.first() {
        None if pkg.is_some() && !all.is_empty() => {
            let _ = write!(h, "<p class='verdict v-none'><b>Nothing qualifies for {} here.</b> {} AP(s) reach it on other plans.</p>",
                esc(&pkg.unwrap().name), all.len());
        }
        None => {
            h.push_str("<p class='verdict v-none'><b>No AP reaches this address.</b> Not proof of no service; book a site survey if the customer is keen.</p>");
        }
        Some(best) => {
            let tech = tech_of(best);
            let _ = write!(h, "<p class='verdict v-{}'>{}</p>", grade_kind(best), verdict(best, &cat, &tech));
            let plans: Vec<String> = cat.packages.iter().filter(|p| qualifies(p, &tech, best)).map(|p| esc(&p.name)).collect();
            if plans.is_empty() {
                h.push_str("<p class='plans'>Plans: none meet the minimum signal</p>");
            } else {
                let _ = write!(h, "<p class='plans'>Plans: {}</p>", plans.join(", "));
            }
            if best.disposition != Disposition::Clear {
                if let Some(n) = nearby_better_m(best) {
                    let _ = write!(h, "<p class='plans'>A clear spot exists within 15 m (50 ft) at about {}.</p>", m_ft(n));
                }
            }
            if links.len() > 1 {
                let minima = |l: &PossibleLink| plan_minima(&cat, &tech_of(l), l);
                h.push_str(&options_table(&links[1..], &minima));
            }
            for l in links.iter().take(MAX_SPARKLINES) {
                let Some(p) = profile_for(l, &towers, &pos, heat_path) else { continue };
                let caption = match p.first_blocked_m() {
                    None => format!("Path to {}: clear", esc(&full_name(l))),
                    Some(s) => format!("Path to {}: trees or buildings in the way at {} mi", esc(&full_name(l)), mi(s / 1000.0)),
                };
                let _ = write!(h, "<div class='path'><div class='cap'>{}</div>{}<a href='#' class='full-profile' data-tower='{}' data-ap='{}'>Full profile</a></div>",
                    caption, sparkline(&p), esc(&l.tower), esc(&l.name));
            }
        }
    }
    // One survey line per tower, its best option first.
    for l in &links {
        if lines.iter().any(|x: &serde_json::Value| x["tower"] == l.tower.as_str()) { continue; }
        let k = grade_kind(l);
        lines.push(json!({ "tower": l.tower, "lat": l.tower_pos.lat(), "lon": l.tower_pos.lon(), "grade": k,
                           "label": format!("{} · {}", l.name, grade_name(k)) }));
    }
    h.push_str("<p class='actions'><button class='btn copy-link'>Copy link</button></p>");
    let _ = write!(h, "<script type='application/json' class='panel-lines'>{}</script>",
        serde_json::to_string(&lines).unwrap_or_default().replace("</", "<\\/"));
    h
}

/// The tower panel: every AP on it with the inputs the planner uses.
pub fn tower_panel(index: usize) -> Option<String> {
    let w = WISP.read();
    let t = w.towers.get(index)?;
    let cat = crate::catalog::current();
    let mut aps: Vec<&AP> = t.access_points.iter().collect();
    aps.sort_by(|a, b| a.azimuth.unwrap_or(999.0).total_cmp(&b.azimuth.unwrap_or(999.0)).then(a.name.cmp(&b.name)));
    let height = |a: &AP| a.height_meters.unwrap_or(t.height_meters);
    let num = |v: Option<f64>, d: usize, unit: &str| v.map_or("&ndash;".to_string(), |v| format!("{:.*}{}", d, v, unit));
    // Columns with one value for every AP go to the header instead (not AP, Technology, Model, Freq, Budget, pattern, ID).
    let cols: [(&str, bool, Box<dyn Fn(&AP) -> String>); 6] = [
        ("Width", true, Box::new(|a: &AP| a.channel_width_mhz.map_or("&ndash;".to_string(), |w| format!("{:.0} MHz", w)))),
        ("Height", true, Box::new(|a: &AP| format!("{:.1} m ({:.0} ft){}", height(a), height(a) * FT_PER_M, if a.height_meters.is_some() { "" } else { " *" }))),
        ("Azimuth", false, Box::new(|a: &AP| num(a.azimuth, 0, "&deg;"))),
        ("Tilt", true, Box::new(|a: &AP| num(a.downtilt, 1, "&deg;"))),
        ("Beam", true, Box::new(|a: &AP| num(a.beamwidth, 0, "&deg;"))),
        ("Range cap", true, Box::new(|a: &AP| format!("{} mi", mi(a.max_range_km)))),
    ];
    let constant: Vec<bool> = cols.iter().map(|(_, movable, f)| *movable && aps.len() > 1 && aps.iter().all(|a| f(a) == f(aps[0]))).collect();
    let mut h = String::new();
    let _ = write!(h, "<h2>{} · {} APs", esc(&t.name), aps.len());
    for ((name, _, f), c) in cols.iter().zip(&constant) {
        if *c { let _ = write!(h, " · {} {} on all APs", name, f(aps[0])); }
    }
    h.push_str("</h2><div class='wide'><table class='aps'><tr><th>AP</th><th>Technology</th><th>Model</th><th>Freq (MHz)</th>");
    for ((name, _, _), c) in cols.iter().zip(&constant) {
        if !*c { let _ = write!(h, "<th>{}</th>", name); }
    }
    h.push_str("<th>Budget (dB)</th><th>Antenna pattern</th><th>ID</th></tr>");
    for a in &aps {
        let _ = write!(h, "<tr><td>{}</td><td>{}</td><td>{}</td><td class='num'>{:.0}</td>",
            esc(&a.name), esc(&tech_name(&cat, cat.tech_of(a))), esc(&a.model), a.frequency_ghz * 1000.0);
        for ((name, _, f), c) in cols.iter().zip(&constant) {
            if *c { continue; }
            let title = match (*name, a.height_meters.is_some()) {
                ("Height", true) => " title='AP inventory height (unverified)'",
                ("Height", false) => " title='tower height used; no AP height on record'",
                _ => "",
            };
            let _ = write!(h, "<td class='num'{}>{}</td>", title, f(a));
        }
        let snmp = a.budget_source.starts_with("snmp");
        let _ = write!(h, "<td class='num' title='{}'>{:.0}{}</td><td>{}</td><td>{}</td></tr>",
            esc(&a.budget_source), a.link_budget, if snmp { "" } else { " *" },
            esc(a.pattern.as_deref().unwrap_or("none (omni)")), esc(a.equipment_id.as_deref().unwrap_or("")));
    }
    h.push_str("</table></div><p class='note'>Frequency, width and transmit power come from SNMP where available; height, azimuth and tilt are inventory records. * = assumed (tower height, or a family link budget rather than SNMP power).</p>");
    Some(h)
}

/// Round step for axis ticks: 1, 2 or 5 x 10^n giving about `n` ticks.
fn nice_step(range: f64, n: f64) -> f64 {
    let raw = range / n;
    let p = 10f64.powf(raw.log10().floor());
    [1.0, 2.0, 5.0, 10.0].iter().map(|m| m * p).find(|s| *s >= raw).unwrap_or(10.0 * p)
}

/// The full path profile from one AP to a point.
pub fn profile_panel(lat: f64, lon: f64, tower: &str, ap: &str, heat_path: &str) -> Option<String> {
    let pos = LatLon::new(lat, lon);
    let links = survey(&pos, heat_path);
    let l = links.iter().find(|l| l.tower == tower && l.name == ap)?;
    let towers = WISP.read().towers.clone();
    let p = profile_for(l, &towers, &pos, heat_path)?;
    const W: f64 = 1000.0;
    const H: f64 = 320.0;
    const L: f64 = 60.0; // left margin for height labels
    const B: f64 = 36.0; // bottom margin for distance labels
    const T: f64 = 26.0; // top margin for end labels
    let ft = |m: f64| m * FT_PER_M;
    let (lo, hi) = p.samples.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), s|
        (lo.min(ft(s.ground_m)), hi.max(ft(s.surface_m)).max(ft(s.line_m + s.fresnel60_m))));
    let pad = ((hi - lo) * 0.08).max(10.0);
    let (lo, hi) = (lo - pad, hi + pad);
    let d_mi = p.d_m / 1000.0 / KM_PER_MI;
    let x = |s_m: f64| L + s_m / p.d_m * (W - L - 10.0);
    let y = |h_ft: f64| T + (1.0 - (h_ft - lo) / (hi - lo)) * (H - T - B);
    // Vertical exaggeration: drawn pixels per metre up, over pixels per metre along.
    let exag = ((H - T - B) / ((hi - lo) / FT_PER_M)) / ((W - L - 10.0) / p.d_m);
    let bs = buckets(&p.samples, 900);
    let pts = |f: &dyn Fn(&clearshot::ProfileSample) -> f64| bs.iter().map(|b| format!("{:.1},{:.1}", x(b.s_m), y(ft(f(b))))).collect::<Vec<_>>().join(" ");
    let base = y(lo);
    let mut svg = String::new();
    let _ = write!(svg, "<svg class='profile' viewBox='0 0 {W} {H}' width='100%'>");
    // Axes: heights every nice step, distance every nice step.
    let hs = nice_step(hi - lo, 5.0);
    let mut v = (lo / hs).ceil() * hs;
    while v <= hi {
        let _ = write!(svg, "<line class='tick' x1='{L}' x2='{:.0}' y1='{y:.1}' y2='{y:.1}'/><text class='lbl' x='{:.0}' y='{:.1}' text-anchor='end'>{:.0}</text>",
            W - 10.0, L - 6.0, y(v) + 4.0, v, y = y(v));
        v += hs;
    }
    let ds = nice_step(d_mi, 6.0);
    let mut v = 0.0;
    while v <= d_mi + 1e-9 {
        let xv = x(v * KM_PER_MI * 1000.0);
        let _ = write!(svg, "<text class='lbl' x='{:.1}' y='{:.0}' text-anchor='middle'>{}</text>", xv, H - B + 16.0,
            if ds < 0.1 { format!("{:.2}", v) } else { format!("{:.1}", v) });
        v += ds;
    }
    let _ = write!(svg, "<text class='axis' x='{:.0}' y='{:.0}' text-anchor='middle'>Distance (mi)</text>", (L + W) / 2.0, H - 4.0);
    let _ = write!(svg, "<text class='axis' x='12' y='{:.0}' transform='rotate(-90 12 {:.0})' text-anchor='middle'>Height above sea level (ft)</text>",
        (T + H - B) / 2.0, (T + H - B) / 2.0);
    // Clearance zone, ground, trees/buildings, line of sight, blocked spans.
    let upper = bs.iter().map(|b| format!("{:.1},{:.1}", x(b.s_m), y(ft(b.line_m + b.fresnel60_m))));
    let lower = bs.iter().rev().map(|b| format!("{:.1},{:.1}", x(b.s_m), y(ft(b.line_m - b.fresnel60_m))));
    let _ = write!(svg, "<polygon class='zone' points='{}'/>", upper.chain(lower).collect::<Vec<_>>().join(" "));
    let _ = write!(svg, "<polygon class='surface' points='{:.1},{base:.1} {} {:.1},{base:.1}'/>", x(0.0), pts(&|b| b.surface_m), x(p.d_m), base = base);
    let _ = write!(svg, "<polygon class='ground' points='{:.1},{base:.1} {} {:.1},{base:.1}'/>", x(0.0), pts(&|b| b.ground_m), x(p.d_m), base = base);
    let (first, last) = (p.samples.first()?, p.samples.last()?);
    let _ = write!(svg, "<line class='los' x1='{:.1}' y1='{:.1}' x2='{:.1}' y2='{:.1}'/>", x(0.0), y(ft(first.line_m)), x(p.d_m), y(ft(last.line_m)));
    let mut blocked_label = None;
    for b in bs.iter().filter(|b| b.blocked) {
        let _ = write!(svg, "<line class='blocked' x1='{:.1}' x2='{:.1}' y1='{:.1}' y2='{:.1}'/>", x(b.s_m), x(b.s_m), y(ft(b.surface_m)), y(ft(b.surface_m)) - 6.0);
        blocked_label.get_or_insert((x(b.s_m), y(ft(b.surface_m)) - 10.0));
    }
    if let Some((bx, by)) = blocked_label {
        let _ = write!(svg, "<text class='blocked-lbl' x='{:.1}' y='{:.1}' text-anchor='middle'>Blocked</text>", bx, by);
    }
    // Series labels on the lines, at a quarter of the way along.
    let q = &bs[bs.len() / 4];
    let _ = write!(svg, "<text class='series' x='{:.1}' y='{:.1}'>Line of sight</text>", x(q.s_m), y(ft(q.line_m)) - 4.0);
    let _ = write!(svg, "<text class='series zone-lbl' x='{:.1}' y='{:.1}'>60% clearance zone</text>", x(q.s_m), y(ft(q.line_m - q.fresnel60_m)) + 12.0);
    let g = &bs[bs.len() * 3 / 5];
    let _ = write!(svg, "<text class='series' x='{:.1}' y='{:.1}'>Ground</text>", x(g.s_m), y(ft(g.ground_m)) + 14.0);
    if let Some(t) = bs.iter().filter(|b| b.surface_m - b.ground_m > 3.0).max_by(|a, b| (a.surface_m - a.ground_m).total_cmp(&(b.surface_m - b.ground_m))) {
        let _ = write!(svg, "<text class='series' x='{:.1}' y='{:.1}' text-anchor='middle'>Trees and buildings (LiDAR)</text>", x(t.s_m), y(ft(t.surface_m)) - 22.0);
    }
    let _ = write!(svg, "<text class='end' x='{:.1}' y='{:.0}'>{}, {:.0} ft up</text>", x(0.0), T - 8.0, esc(&full_name(l)), ft(p.tx_agl_m));
    let _ = write!(svg, "<text class='end' x='{:.1}' y='{:.0}' text-anchor='end'>Address, mount {:.0} ft</text>", x(p.d_m), T - 8.0, ft(p.rx_agl_m));
    svg.push_str("</svg>");
    let k = grade_kind(l);
    Some(format!(concat!("<div class='profile-head'><h2>Path from {name} to this address</h2><button class='btn close-profile'>Close</button></div>",
        "<p class='readout'>{d} mi · predicted signal {sig} · {g}</p>{svg}<p class='note'>Heights exaggerated {x:.0}×</p>"),
        name = esc(&full_name(l)), d = mi(l.range_km), sig = dbm(l.signal), g = grade_name(k), svg = svg, x = exag.max(1.0)))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn formats() {
        assert_eq!(dbm(-58.58), "\u{2212}59 dBm");
        assert_eq!(mi(12.7), "7.9");
        assert_eq!(m_ft(3.0), "3 m (10 ft)");
        assert_eq!(nice_step(237.0, 5.0), 50.0);
        assert_eq!(esc("<a href='x'>"), "&lt;a href=&#39;x&#39;&gt;");
    }
}
