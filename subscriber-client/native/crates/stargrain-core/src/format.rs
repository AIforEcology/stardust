//! Display rules shared by every shell: badge text and colors, number formats, energy-source
//! wording and the Token Cost Calculator's comparisons. Mirrors the extension's `src/format.ts`,
//! including JavaScript's `toFixed` and `toPrecision` rounding, so a shell shows exactly what the
//! popup shows for the same event.

use crate::context::js_round;
use crate::types::EnrichedEvent;

fn esc_name(code: &str) -> Option<&'static str> {
    Some(match code {
        "NGP" => "natural gas",
        "RNG" => "renewable natural gas",
        "OPP" => "oil",
        "NPP" => "nuclear",
        "SMR" => "small modular reactor",
        "WEC" => "wave/marine",
        "HYD" => "hydro",
        "SPP" => "solar",
        "WPP" => "wind",
        "GPP" => "geothermal",
        "FPP" => "fossil, type unresolved",
        "ZEP" => "zero-emission, type unresolved",
        "REP" => "renewable, type unresolved",
        "UNK" => "unknown source",
        _ => return None,
    })
}

/// The event fields the energy-source wording needs.
#[derive(Debug, Clone)]
pub struct EnergySource<'a> {
    pub energy_source_code: &'a str,
    pub grid_style: &'a str,
    pub grid_majority_share_pct: Option<f64>,
    pub grid_diversified: bool,
}

impl<'a> From<&'a EnrichedEvent> for EnergySource<'a> {
    fn from(e: &'a EnrichedEvent) -> Self {
        Self {
            energy_source_code: &e.energy_source_code,
            grid_style: &e.grid_style,
            grid_majority_share_pct: e.grid_majority_share_pct,
            grid_diversified: e.grid_diversified,
        }
    }
}

/// Energy-source wording that never overstates a plurality source (spec §5.3.3).
pub fn energy_source_label(e: &EnergySource<'_>) -> String {
    let code = e.energy_source_code;
    let name = esc_name(code).unwrap_or(code);
    if code == "UNK" {
        return "Unknown source".into();
    }
    if e.grid_style == "dedicated" {
        return format!("{code} ({name})");
    }
    if e.grid_diversified {
        return "Mixed grid, no dominant source".into();
    }
    let share = e
        .grid_majority_share_pct
        .map_or(String::new(), |p| format!("{}% ", js_round(p)));
    format!("Grid blend: {share}{code} ({name})")
}

/// Badges fit about four characters: grade + cost tier (`B2-M` → `B2`). The panel shows the full code.
pub fn badge_text(code: &str) -> String {
    code.split('-').next().unwrap_or("").to_owned()
}

/// Badge background color for an indicator code's grade letter.
pub fn grade_color(grade: char) -> Option<&'static str> {
    Some(match grade {
        'A' => "#1f9d55",
        'B' => "#4AE87A",
        'C' => "#c9b200",
        'D' => "#e08a00",
        'E' => "#d35400",
        'F' => "#c0392b",
        _ => return None,
    })
}

/// A quantity with its unit, as the popup shows it: whole numbers from 100, two decimals from 1,
/// otherwise `digits` significant figures.
pub fn fmt(n: Option<f64>, unit: &str) -> String {
    fmt_digits(n, unit, 3)
}

pub fn fmt_digits(n: Option<f64>, unit: &str, digits: usize) -> String {
    let Some(n) = n else { return "unknown".into() };
    if n == 0.0 {
        return format!("0 {unit}");
    }
    let abs = n.abs();
    let s = if abs >= 100.0 {
        to_fixed(n, 0)
    } else if abs >= 1.0 {
        to_fixed(n, 2)
    } else {
        to_precision(n, digits)
    };
    format!("{s} {unit}")
}

pub fn fmt_usd(n: Option<f64>) -> String {
    match n {
        None => "unknown".into(),
        Some(n) if n >= 0.01 => format!("${}", to_fixed(n, 2)),
        Some(n) => format!("${}", to_precision(n, 2)),
    }
}

fn grade_words(grade: char) -> Option<&'static str> {
    Some(match grade {
        'A' => "very low",
        'B' => "low",
        'C' => "moderate",
        'D' => "high",
        'E' => "very high",
        'F' => "severe",
        _ => return None,
    })
}

/// Spells out an indicator code such as `C4-M`: impact grade, cost tier, size (spec §5.1).
pub fn code_parts(code: &str) -> String {
    let mut split = code.split('-');
    let head = split.next().unwrap_or("");
    let size = split.next().unwrap_or("?");
    let mut chars = head.chars();
    let grade = chars.next();
    let tier: String = chars.collect();
    let tier = if tier.is_empty() {
        "?".to_owned()
    } else {
        tier
    };
    let grade_s = grade.map_or("?".to_owned(), |g| g.to_string());
    let words = grade
        .and_then(grade_words)
        .map_or(String::new(), |w| format!(" ({w})"));
    let tier = if tier == "X" {
        "X (unknown)".to_owned()
    } else {
        tier
    };
    format!("Impact {grade_s}{words} · Cost tier {tier} · Size {size}")
}

/// kg CO₂ per kWh if the electricity came entirely from one fuel. U.S. EIA (2023),
/// eia.gov/tools/faqs/faq.php?id=74.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fuel {
    Gas,
    Coal,
    Oil,
}

impl Fuel {
    pub fn kg_co2_per_kwh(self) -> f64 {
        match self {
            Fuel::Gas => 0.44,
            Fuel::Coal => 1.05,
            Fuel::Oil => 1.12,
        }
    }
}

/// Grams of CO₂ for `energy_wh` generated entirely from `fuel` (Wh × kg/kWh = g).
pub fn fossil_co2_g(energy_wh: f64, fuel: Fuel) -> f64 {
    energy_wh * fuel.kg_co2_per_kwh()
}

/// Young Pacific Northwest conifer forest: ≈0.55 kg CO₂ per m² per year (Gray, Whittier & Harmon,
/// Ecosphere 7(1):e01224, 2016). Excludes soil carbon and varies widely by site.
pub const FOREST_KG_CO2_PER_M2_YR: f64 = 0.55;
pub const M2_PER_TREE_ICON: f64 = 0.1;

/// Square meters of young forest needed for a year to absorb `co2e_g`.
pub fn forest_m2(co2e_g: f64) -> f64 {
    co2e_g / 1000.0 / FOREST_KG_CO2_PER_M2_YR
}

pub fn fmt_area(m2: f64) -> String {
    if m2 < 0.01 {
        return format!("{} cm²", js_round(m2 * 10000.0).max(1.0));
    }
    format!("{} m²", to_fixed(m2, if m2 < 10.0 { 2 } else { 1 }))
}

/// Tree icons for the forest row: one per ~0.1 m², at least 1, at most 10.
pub fn tree_icons(m2: f64) -> u32 {
    js_round(m2 / M2_PER_TREE_ICON).clamp(1.0, 10.0) as u32
}

// ---- Panel rows ---------------------------------------------------------------------------------
//
// The rows the extension popup shows (`popup.ts`), with the same labels and wording, so every
// shell presents the same thing. Shells choose the layout; the text comes from here.

/// One labelled value. `sub` rows are indented under the preceding `heading`.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum Row {
    Value { label: String, value: String },
    Heading { text: String },
    Sub { label: String, value: String },
    Note { text: String },
}

fn value(label: &str, v: String) -> Row {
    Row::Value {
        label: label.into(),
        value: v,
    }
}

fn sub(label: &str, v: String) -> Row {
    Row::Sub {
        label: label.into(),
        value: v,
    }
}

/// Figures for the **More detail** section.
#[derive(Debug, Clone, Default)]
pub struct Figures<'a> {
    pub code: Option<&'a str>,
    pub energy_wh: f64,
    pub co2e_g: f64,
    pub water_onsite_ml: Option<f64>,
    pub water_offsite_ml: Option<f64>,
    /// Water Core recorded before splitting it by source.
    pub water_unsplit_ml: Option<f64>,
}

/// The **More detail** rows: code spelled out, water split, fossil comparison, young-forest area.
pub fn more_detail(f: &Figures<'_>) -> Vec<Row> {
    let mut rows = Vec::new();
    if let Some(code) = f.code {
        rows.push(Row::Note {
            text: code_parts(code),
        });
    }
    if let (Some(on), Some(off)) = (f.water_onsite_ml, f.water_offsite_ml) {
        rows.push(Row::Heading {
            text: "Water".into(),
        });
        rows.push(sub("Data-center cooling", fmt(Some(on), "mL")));
        rows.push(sub("Power generation", fmt(Some(off), "mL")));
        if let Some(u) = f.water_unsplit_ml.filter(|u| *u != 0.0) {
            rows.push(sub("Not split (older events)", fmt(Some(u), "mL")));
        }
    }
    rows.push(Row::Heading {
        text: "Same electricity, if generated entirely from:".into(),
    });
    rows.push(sub(
        "Natural gas",
        fmt(Some(fossil_co2_g(f.energy_wh, Fuel::Gas)), "g CO₂"),
    ));
    rows.push(sub(
        "Coal",
        fmt(Some(fossil_co2_g(f.energy_wh, Fuel::Coal)), "g CO₂"),
    ));
    rows.push(sub(
        "Oil",
        fmt(Some(fossil_co2_g(f.energy_wh, Fuel::Oil)), "g CO₂"),
    ));
    let m2 = forest_m2(f.co2e_g);
    rows.push(Row::Heading {
        text: "Young Pacific Northwest conifer forest needed to absorb this CO₂e:".into(),
    });
    rows.push(sub(
        &"🌲".repeat(tree_icons(m2) as usize),
        format!("{} · 1 yr", fmt_area(m2)),
    ));
    rows.push(Row::Note {
        text: "Fossil figures: U.S. EIA (2023). Forest: Gray, Whittier & Harmon, Ecosphere (2016); excludes soil carbon. Same method as the Token Cost Calculator (aifore.org/#calculator).".into(),
    });
    rows
}

/// The **Last reply** rows for an enriched event (the popup's main rows).
pub fn event_rows(e: &EnrichedEvent) -> Vec<Row> {
    let unknown_model = e.model == "unknown";
    let tokens = |n: Option<u64>| n.map_or("?".to_owned(), |n| n.to_string());
    vec![
        value(
            "Model",
            if unknown_model {
                "not detected in this app".into()
            } else {
                e.model.clone()
            },
        ),
        value(
            "Tokens in / out",
            format!(
                "{} / {}{}",
                tokens(e.tokens_in),
                tokens(e.tokens_out),
                if e.tokens_estimated { " (est.)" } else { "" }
            ),
        ),
        value(
            "Cost",
            match e.cost_usd {
                Some(c) => fmt_usd(Some(c)),
                None if unknown_model => "unknown (no model to price)".into(),
                None => "unknown (model not priced yet)".into(),
            },
        ),
        value("Electricity", fmt(Some(e.energy_wh), "Wh")),
        value("CO₂e", fmt(Some(e.co2e_g), "g")),
        value("Water", fmt(Some(e.water_ml), "mL")),
        value(
            "Heat released",
            fmt(Some(e.heat_rejected_wh.unwrap_or(e.energy_wh)), "Wh"),
        ),
        value("Energy source", energy_source_label(&EnergySource::from(e))),
        value(
            "Confidence",
            serde_json::to_value(e.confidence_tier)
                .ok()
                .and_then(|v| v.as_str().map(str::to_owned))
                .unwrap_or_default(),
        ),
    ]
}

/// The **More detail** rows under an event.
pub fn event_more(e: &EnrichedEvent) -> Vec<Row> {
    more_detail(&Figures {
        code: Some(&e.indicator_code),
        energy_wh: e.energy_wh,
        co2e_g: e.co2e_g,
        water_onsite_ml: e.water_onsite_ml,
        water_offsite_ml: e.water_offsite_ml,
        water_unsplit_ml: None,
    })
}

/// The **Your total** rows for a summary (the popup's main rows).
pub fn summary_rows(s: &crate::types::Summary) -> Vec<Row> {
    vec![
        value("Operations", s.events.to_string()),
        value(
            "Overall code",
            s.indicator_code.clone().unwrap_or_else(|| "–".into()),
        ),
        value(
            "Cost",
            if s.cost_unknown_events > 0 {
                format!(
                    "{} + {} unpriced",
                    fmt_usd(Some(s.cost_usd)),
                    s.cost_unknown_events
                )
            } else {
                fmt_usd(Some(s.cost_usd))
            },
        ),
        value("Electricity", fmt(Some(s.energy_wh), "Wh")),
        value("CO₂e", fmt(Some(s.co2e_g), "g")),
        value("Water", fmt(Some(s.water_ml), "mL")),
        value(
            "Heat released",
            fmt(Some(s.heat_rejected_wh.unwrap_or(s.energy_wh)), "Wh"),
        ),
    ]
}

/// The **More detail** rows under the totals.
pub fn summary_more(s: &crate::types::Summary) -> Vec<Row> {
    more_detail(&Figures {
        code: s.indicator_code.as_deref(),
        energy_wh: s.energy_wh,
        co2e_g: s.co2e_g,
        water_onsite_ml: s.water_onsite_ml,
        water_offsite_ml: s.water_offsite_ml,
        water_unsplit_ml: s.water_unsplit_ml,
    })
}

/// Plain-text rendering of rows, for the CLI and logs.
pub fn rows_to_text(rows: &[Row]) -> String {
    let mut out = String::new();
    for r in rows {
        match r {
            Row::Value { label, value } => out.push_str(&format!("  {label:<16} {value}\n")),
            Row::Heading { text } => out.push_str(&format!("  {text}\n")),
            Row::Sub { label, value } => out.push_str(&format!("    {label:<20} {value}\n")),
            Row::Note { text } => out.push_str(&format!("  ({text})\n")),
        }
    }
    out
}

// ---- JavaScript number formatting -------------------------------------------------------------
//
// `Number.prototype.toFixed` and `toPrecision` round the exact binary value half up, while Rust's
// formatter rounds exact ties to even (102.5 → "102" in Rust, "103" in JavaScript). These work
// from the exact decimal expansion, which Rust's formatter gives at high precision.

/// Exact decimal digits of a finite, non-negative `x`: (digits without leading zeros, number of
/// digits before the decimal point). `0.0123` → ("123", -1).
fn exact_digits(x: f64) -> (Vec<u8>, i32) {
    let s = format!("{x:.1100}");
    let (int, frac) = s.split_once('.').unwrap_or((&s, ""));
    let mut digits: Vec<u8> = int.bytes().chain(frac.bytes()).map(|b| b - b'0').collect();
    let mut point = int.len() as i32;
    let lead = digits.iter().take_while(|d| **d == 0).count();
    digits.drain(..lead);
    point -= lead as i32;
    while digits.last() == Some(&0) {
        digits.pop();
    }
    (digits, point)
}

/// Keep `keep` leading digits, rounding half up; returns the new digits and whether a carry added a digit.
fn round_digits(digits: &[u8], keep: usize) -> (Vec<u8>, bool) {
    let mut out: Vec<u8> = digits.iter().copied().take(keep).collect();
    out.resize(keep, 0);
    if digits.get(keep).is_some_and(|d| *d >= 5) {
        let mut i = keep;
        loop {
            if i == 0 {
                out.insert(0, 1);
                return (out, true);
            }
            i -= 1;
            if out[i] == 9 {
                out[i] = 0;
            } else {
                out[i] += 1;
                break;
            }
        }
    }
    (out, false)
}

fn digits_str(d: &[u8]) -> String {
    d.iter().map(|d| char::from(b'0' + d)).collect()
}

/// JavaScript's `x.toFixed(fraction_digits)` for |x| < 1e21.
pub fn to_fixed(x: f64, fraction_digits: usize) -> String {
    let sign = if x < 0.0 { "-" } else { "" };
    let (digits, point) = exact_digits(x.abs());
    // Pad so the digit list starts at the units place or earlier.
    let (mut all, int_len) = if point <= 0 {
        let mut v = vec![0u8; (1 - point) as usize];
        v.extend(&digits);
        (v, 1usize)
    } else {
        (digits, point as usize)
    };
    if all.len() < int_len {
        all.resize(int_len, 0);
    }
    let (rounded, carried) = round_digits(&all, int_len + fraction_digits);
    let int_len = int_len + usize::from(carried);
    let int_part = digits_str(&rounded[..int_len]);
    let int_part = int_part.trim_start_matches('0');
    let int_part = if int_part.is_empty() { "0" } else { int_part };
    if fraction_digits == 0 {
        format!("{sign}{int_part}")
    } else {
        format!("{sign}{int_part}.{}", digits_str(&rounded[int_len..]))
    }
}

/// JavaScript's `x.toPrecision(precision)` for finite x with |x| < 1e21.
pub fn to_precision(x: f64, precision: usize) -> String {
    let sign = if x < 0.0 { "-" } else { "" };
    if x == 0.0 {
        let zeros = "0".repeat(precision.saturating_sub(1));
        return if precision > 1 {
            format!("{sign}0.{zeros}")
        } else {
            format!("{sign}0")
        };
    }
    let (digits, point) = exact_digits(x.abs());
    let (rounded, carried) = round_digits(&digits, precision);
    let rounded = &rounded[..precision];
    // e: exponent of the first significant digit (x = d.ddd × 10^e).
    let e = point - 1 + i32::from(carried);
    let p = precision as i32;
    let m = digits_str(rounded);
    if e < -6 || e >= p {
        let (head, tail) = m.split_at(1);
        let mantissa = if tail.is_empty() {
            head.to_owned()
        } else {
            format!("{head}.{tail}")
        };
        let esign = if e >= 0 { "+" } else { "-" };
        return format!("{sign}{mantissa}e{esign}{}", e.abs());
    }
    if e == p - 1 {
        return format!("{sign}{m}");
    }
    if e >= 0 {
        let (a, b) = m.split_at((e + 1) as usize);
        return format!("{sign}{a}.{b}");
    }
    format!("{sign}0.{}{m}", "0".repeat((-(e + 1)) as usize))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn js_rounding_matches() {
        assert_eq!(to_fixed(102.5, 0), "103");
        assert_eq!(to_fixed(0.125, 2), "0.13");
        assert_eq!(to_fixed(1.005, 2), "1.00"); // 1.005 is just below in binary
        assert_eq!(to_fixed(-0.001, 2), "-0.00");
        assert_eq!(to_fixed(99.999, 2), "100.00");
        assert_eq!(to_fixed(0.0, 2), "0.00");
        assert_eq!(to_precision(0.000123456, 3), "0.000123");
        assert_eq!(to_precision(0.0009995, 3), "0.000999"); // 0.0009995 is just below in binary
        assert_eq!(to_precision(0.99951, 3), "1.00");
        assert_eq!(to_precision(1.23e-7, 3), "1.23e-7");
        assert_eq!(to_precision(0.5, 3), "0.500");
        assert_eq!(to_precision(0.0, 2), "0.0");
        assert_eq!(to_precision(123.0, 2), "1.2e+2");
    }
}
