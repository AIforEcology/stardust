//! The shared vectors in `subscriber-client/conformance/`: the extension and the JS SDK pass the
//! same files, so the native core can't drift from them (native-clients.md §10.2).

use std::path::PathBuf;

use serde_json::Value;
use stargrain_core::adapters::parse_model;
use stargrain_core::context::{account_turn, fingerprint, hidden_chars_estimate, ContextTotals};
use stargrain_core::estimate::estimate_tokens;
use stargrain_core::extract::{extract, Provider};
use stargrain_core::format::{self, EnergySource, Fuel};
use stargrain_core::tracker::{ReplyTracker, Turn, TurnKind};

fn vectors(name: &str) -> Value {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../../conformance")
        .join(name);
    serde_json::from_slice(
        &std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display())),
    )
    .unwrap()
}

fn arr<'a>(v: &'a Value, key: &str) -> &'a Vec<Value> {
    v[key]
        .as_array()
        .unwrap_or_else(|| panic!("{key} is an array"))
}

fn f(v: &Value) -> f64 {
    v.as_f64().unwrap()
}

fn u(v: &Value) -> u64 {
    v.as_u64().unwrap()
}

fn s(v: &Value) -> &str {
    v.as_str().unwrap()
}

#[test]
fn model_labels() {
    for c in arr(&vectors("model-labels.json"), "cases") {
        let got = parse_model(s(&c["parser"]), s(&c["input"]));
        assert_eq!(got.as_deref(), c["expected"].as_str(), "{c}");
    }
}

#[test]
fn context_and_estimates() {
    let v = vectors("context.json");
    for c in arr(&v, "fingerprint") {
        assert_eq!(
            fingerprint(s(&c["text"])),
            s(&c["expected"]),
            "{}",
            s(&c["text"])
        );
    }
    for c in arr(&v, "account_turn") {
        let t = account_turn(u(&c["prior"]), u(&c["user"]), u(&c["reply"]));
        assert_eq!(t.input_chars, u(&c["expected"]["inputChars"]), "{c}");
        assert_eq!(
            t.next_context_chars,
            u(&c["expected"]["nextContextChars"]),
            "{c}"
        );
    }
    for c in arr(&v, "hidden_chars_estimate") {
        let got = hidden_chars_estimate(
            f(&c["spacer_px"]),
            f(&c["rendered_chars"]),
            f(&c["rendered_px"]),
        );
        assert_eq!(got, u(&c["expected"]), "{c}");
    }
    for c in arr(&v, "remember") {
        let entries = |x: &Value| -> Vec<(String, u64)> {
            x.as_array()
                .unwrap()
                .iter()
                .map(|p| (s(&p[0]).to_owned(), u(&p[1])))
                .collect()
        };
        let mut t = ContextTotals::from_entries(entries(&c["totals"]));
        t.remember(s(&c["key"]), u(&c["value"]), u(&c["max"]) as usize);
        assert_eq!(t.entries(), entries(&c["expected"]).as_slice(), "{c}");
    }
    for c in arr(&v, "estimate_tokens") {
        assert_eq!(estimate_tokens(u(&c["chars"])), u(&c["expected"]), "{c}");
    }
}

#[test]
fn formatting() {
    let v = vectors("format.json");
    for c in arr(&v, "badge_text") {
        assert_eq!(format::badge_text(s(&c["code"])), s(&c["expected"]), "{c}");
    }
    for c in arr(&v, "grade_color") {
        assert_eq!(
            format::grade_color(s(&c["grade"]).chars().next().unwrap()),
            c["expected"].as_str(),
            "{c}"
        );
    }
    for c in arr(&v, "fmt") {
        assert_eq!(
            format::fmt(c["n"].as_f64(), s(&c["unit"])),
            s(&c["expected"]),
            "{c}"
        );
    }
    for c in arr(&v, "fmt_usd") {
        assert_eq!(format::fmt_usd(c["n"].as_f64()), s(&c["expected"]), "{c}");
    }
    for c in arr(&v, "code_parts") {
        assert_eq!(format::code_parts(s(&c["code"])), s(&c["expected"]), "{c}");
    }
    for c in arr(&v, "energy_source_label") {
        let i = &c["input"];
        let src = EnergySource {
            energy_source_code: s(&i["energy_source_code"]),
            grid_style: s(&i["grid_style"]),
            grid_majority_share_pct: i["grid_majority_share_pct"].as_f64(),
            grid_diversified: i["grid_diversified"].as_bool().unwrap(),
        };
        assert_eq!(format::energy_source_label(&src), s(&c["expected"]), "{c}");
    }
    for c in arr(&v, "fossil_co2_g") {
        let fuel = match s(&c["fuel"]) {
            "gas" => Fuel::Gas,
            "coal" => Fuel::Coal,
            _ => Fuel::Oil,
        };
        let got = format::fossil_co2_g(f(&c["energy_wh"]), fuel);
        assert!((got - f(&c["expected"])).abs() < 1e-12, "{c}: {got}");
    }
    for c in arr(&v, "forest_m2") {
        let got = format::forest_m2(f(&c["co2e_g"]));
        assert!((got - f(&c["expected"])).abs() < 1e-12, "{c}: {got}");
    }
    for c in arr(&v, "fmt_area") {
        assert_eq!(format::fmt_area(f(&c["m2"])), s(&c["expected"]), "{c}");
    }
    for c in arr(&v, "tree_icons") {
        assert_eq!(
            u64::from(format::tree_icons(f(&c["m2"]))),
            u(&c["expected"]),
            "{c}"
        );
    }
}

#[test]
fn tracker_decisions() {
    for sc in arr(&vectors("tracker.json"), "scenarios") {
        let name = s(&sc["name"]);
        let mut t = ReplyTracker::<String>::new(sc["stable_polls"].as_u64().unwrap_or(2) as u32);
        for (step, expected) in arr(sc, "steps").iter().zip(arr(sc, "expected")) {
            let turns: Vec<Turn<String>> = arr(step, "turns")
                .iter()
                .map(|x| Turn {
                    id: s(&x["id"]).to_owned(),
                    kind: if s(&x["kind"]) == "user" {
                        TurnKind::User
                    } else {
                        TurnKind::Reply
                    },
                    chars: u(&x["chars"]),
                    streaming: x["streaming"].as_bool().unwrap_or(false),
                })
                .collect();
            let mut got = Vec::new();
            for _ in 0..step["repeat"].as_u64().unwrap_or(1) {
                for fin in t.observe(&turns) {
                    got.push(serde_json::json!({
                        "reply": fin.reply.id, "chars": fin.reply.chars, "user": fin.user.map(|x| x.id),
                    }));
                }
            }
            assert_eq!(&Value::Array(got), expected, "{name}");
        }
    }
}

#[test]
fn api_usage_extraction() {
    for c in arr(&vectors("extract.json"), "cases") {
        let provider = c["provider"].as_str().and_then(Provider::parse);
        let got = extract(&c["response"], provider, c["model"].as_str());
        let got = got.map(|g| {
            serde_json::json!({
                "provider": g.provider.slug(), "model": g.model, "tokens_in": g.tokens_in,
                "tokens_out": g.tokens_out, "tokens_cached_in": g.tokens_cached_in,
            })
        });
        assert_eq!(
            got.unwrap_or(Value::Null),
            c["expected"],
            "{}",
            s(&c["name"])
        );
    }
}
