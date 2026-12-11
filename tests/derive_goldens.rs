//! Deriver output for every sample of `tests/shapes/` (README "Snapshots"):
//! - `tests/golden/<stem>.json`: the full `Vec<FormSpec>` Agrafe serves
//!   (capabilities, `Field.shapes`, `origin_*` included), regenerated with
//!   `UPDATE_SNAPSHOTS=1`;
//! - `tests/golden/<stem>.conflicts.txt`: the merge conflicts (build errors);
//! - the reviewed hand spec `<stem>.ir.json`, compared key by key, with every
//!   known difference listed in [`SPEC_DIFFS`].
#![cfg(feature = "derive")]

use dolfin_form_ir::derive::{derive_for_class_in, merge_conflicts_turtle, subclass_index};
use dolfin_form_ir::FormSpec;
use oxrdf::{NamedNodeRef, TermRef};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

const SH: &str = "http://www.w3.org/ns/shacl#";
/// Pseudo json key of a field id present a different number of times.
const KEY_COUNT: &str = "<count>";
/// Field column of a spec-level key.
const SPEC_LEVEL: &str = "*";
/// Keys the hand goldens leave out (README: capability report and its flag, `Field.shapes`
/// as `_:{path}[k]`, derive bookkeeping). The snapshot covers them.
const SPEC_ONLY_KEYS: &[&str] = &["capabilities", "server_validated_only"];
const FIELD_ONLY_KEYS: &[&str] = &["shapes", "origin_shape", "origin_class"];

/// (stem, class local name, field id local name or `*`, json key, reason).
/// The test fails both ways: an unlisted difference, or a listed one that is gone.
/// Reasons starting with `bug:` are deriver bugs left open (reported).
const SPEC_DIFFS: &[(&str, &str, &str, &str, &str)] = &[
    ("crm-person-org-address", "Person", "fullName", "editable", "deliberate: ex:computed is a hand-only example flag, no deriver rule (README gap 14)"),
    ("crm-person-org-address", "Person", "homeAddress", "value_kind", "open: deriver checks sh:class before sh:node (derive.rs header), README 6a1 puts a named sh:node first: the nested subform is lost"),
    ("formol-quantity", "C", "ds", "max_count", "deliberate: Raft list-of idiom is multi-valued in the deriver (derive.rs header); the shape's sh:maxCount 1 counts the rdf:List node"),
    ("literals", "Literals", "motto", "constraints", "deliberate: no `other` constraints except a check node's sh:sparql; sh:flags/languageIn/uniqueLang go to the capability report (decision 2.3), README 6c predates it"),
    ("literals", "Literals", "name", "constraints", "deliberate: no `other` constraints except a check node's sh:sparql; sh:flags/languageIn/uniqueLang go to the capability report (decision 2.3), README 6c predates it"),
    ("nested-node", "Order", "shippingAddress", "value_kind", "open: deriver checks sh:class before sh:node (derive.rs header), README 6a1 puts a named sh:node first: the nested subform is lost"),
    ("same-path-two-shapes", "Person", SPEC_LEVEL, "shapes", "deliberate: shapes sorted by IRI, not ttl order (PersonContactShape block first: email 0, phone 1, name 2)"),
    ("same-path-two-shapes", "Person", "name", "order", "deliberate: shapes sorted by IRI, not ttl order (PersonContactShape block first: email 0, phone 1, name 2)"),
    ("same-path-two-shapes", "Person", "phone", "order", "deliberate: shapes sorted by IRI, not ttl order (PersonContactShape block first: email 0, phone 1, name 2)"),
];

fn dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests")
}

/// Hand-rolled snapshot check, same convention as
/// `radeau-init-drawio/tests/inventory.rs`.
fn check(rel: &str, got: &str) -> Result<(), String> {
    let path = dir().join(rel);
    if std::env::var_os("UPDATE_SNAPSHOTS").is_some() {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, got).unwrap();
    }
    let want = std::fs::read_to_string(&path).unwrap_or_default();
    if got == want {
        Ok(())
    } else {
        Err(format!("{} differs (UPDATE_SNAPSHOTS=1 to regenerate):\n{got}", path.display()))
    }
}

/// oxrdf mints random blank labels (`_:` + alphanumerics) for blank node shapes
/// (`Capability.shape`, `origin_shape`): rename them `_:b0`, `_:b1`… by first
/// appearance. The deriver's own `_:{path}[k]` ids hold `:` or `/` and stay.
fn normalise(v: &mut Value, ids: &mut BTreeMap<String, String>) {
    match v {
        Value::String(s) => {
            if let Some(l) = s.strip_prefix("_:")
                && !l.is_empty()
                && l.chars().all(|c| c.is_ascii_alphanumeric())
            {
                let n = ids.len();
                *s = ids.entry(s.clone()).or_insert_with(|| format!("_:b{n}")).clone();
            }
        }
        Value::Array(a) => a.iter_mut().for_each(|x| normalise(x, ids)),
        Value::Object(o) => o.values_mut().for_each(|x| normalise(x, ids)),
        _ => {}
    }
}

/// Drop what the hand goldens leave out, nested specs included.
fn project(v: &mut Value) {
    match v {
        Value::Array(a) => a.iter_mut().for_each(project),
        Value::Object(o) => {
            if o.contains_key("target_class") {
                SPEC_ONLY_KEYS.iter().for_each(|k| _ = o.remove(*k));
                // README §5: a golden omits `label` when it is just {"": title}.
                if o.get("label") == Some(&serde_json::json!({ "": o["title"] })) {
                    o.remove("label");
                }
            }
            if o.contains_key("path") && o.contains_key("id") {
                FIELD_ONLY_KEYS.iter().for_each(|k| _ = o.remove(*k));
            }
            o.values_mut().for_each(project);
        }
        _ => {}
    }
}

fn local(iri: &str) -> &str {
    iri.rsplit(['#', '/']).next().unwrap_or(iri)
}

/// Top-level `*.ttl` stems (the `formol-src/` tree is not a sample).
fn stems() -> BTreeSet<String> {
    std::fs::read_dir(dir().join("shapes"))
        .unwrap()
        .map(|e| e.unwrap())
        .filter(|e| e.file_type().unwrap().is_file())
        .filter_map(|e| e.file_name().into_string().unwrap().strip_suffix(".ttl").map(str::to_owned))
        .collect()
}

/// Classes targeted by a node shape that has `sh:property` and no `sh:in`
/// (README §1: the specs a golden lists). Property-less shapes are left out.
fn spec_classes(g: &oxrdf::Graph) -> BTreeSet<String> {
    let p = |l: &str| oxrdf::NamedNode::new(format!("{SH}{l}")).unwrap();
    let (target, property, in_) = (p("targetClass"), p("property"), p("in"));
    g.triples_for_predicate(&target)
        .filter(|t| g.object_for_subject_predicate(t.subject, &property).is_some())
        .filter(|t| g.object_for_subject_predicate(t.subject, &in_).is_none())
        .filter_map(|t| match t.object {
            TermRef::NamedNode(n) => Some(n.as_str().to_owned()),
            _ => None,
        })
        .collect()
}

/// Differences of one derived spec from its hand spec, as
/// (field id local name or `*`, json key). Fields pair by id, then by rank
/// among the fields with that id (a derived spec may repeat an id).
fn spec_diffs(derived: &Value, hand: &Value) -> BTreeSet<(String, String)> {
    let mut out = BTreeSet::new();
    let obj = |v: &Value| v.as_object().cloned().unwrap_or_default();
    let (d, h) = (obj(derived), obj(hand));
    for k in d.keys().chain(h.keys()).filter(|k| *k != "fields") {
        if d.get(k) != h.get(k) {
            out.insert((SPEC_LEVEL.to_owned(), k.clone()));
        }
    }
    let by_id = |o: &serde_json::Map<String, Value>| {
        let mut m: BTreeMap<String, Vec<serde_json::Map<String, Value>>> = BTreeMap::new();
        for f in o.get("fields").and_then(Value::as_array).into_iter().flatten() {
            m.entry(f["id"].as_str().unwrap().to_owned()).or_default().push(obj(f));
        }
        m
    };
    let (df, hf) = (by_id(&d), by_id(&h));
    for id in df.keys().chain(hf.keys()).collect::<BTreeSet<_>>() {
        let (a, b) = (df.get(id).map_or(&[][..], |v| v), hf.get(id).map_or(&[][..], |v| v));
        if a.len() != b.len() {
            out.insert((local(id).to_owned(), KEY_COUNT.to_owned()));
        }
        for (x, y) in a.iter().zip(b) {
            for k in x.keys().chain(y.keys()) {
                if x.get(k) != y.get(k) {
                    out.insert((local(id).to_owned(), k.clone()));
                }
            }
        }
    }
    out
}

#[test]
fn derive_goldens() {
    run(None)
}

#[test]
fn union_golden_matches_derive() {
    run(Some("union-or-xone"))
}

#[test]
fn qualified_goldens_match_derive() {
    for stem in ["qualified-disjoint", "qualified-not-disjoint", "qualified-min-over-max", "qualified-remainder"] {
        run(Some(stem));
    }
}

#[test]
fn variant_golden_matches_derive() {
    run(Some("node-xone-variants"))
}

/// Check every sample, or only `only`.
fn run(only: Option<&str>) {
    let stems: Vec<String> = stems().into_iter().filter(|s| only.is_none_or(|o| o == s)).collect();
    assert!(only.is_none() || !stems.is_empty(), "no sample {only:?}");
    let mut failures: Vec<String> = Vec::new();
    let mut actual: BTreeSet<(String, String, String, String)> = BTreeSet::new();
    let mut details: BTreeMap<(String, String), (Value, Value)> = BTreeMap::new();
    for stem in &stems {
        let ttl = std::fs::read_to_string(dir().join(format!("shapes/{stem}.ttl"))).unwrap();
        let hand: Value = serde_json::from_str(
            &std::fs::read_to_string(dir().join(format!("shapes/{stem}.ir.json"))).unwrap(),
        )
        .unwrap_or_else(|e| panic!("{stem}.ir.json: {e}"));
        let hand = hand.as_array().unwrap_or_else(|| panic!("{stem}.ir.json: not an array"));
        // README §1: .ttl declaration order, which a Graph cannot give.
        let classes: Vec<&str> = hand.iter().map(|s| s["target_class"].as_str().unwrap()).collect();

        let g = shacl::parse_turtle(&ttl).unwrap_or_else(|e| panic!("{stem}: {e}"));
        let want: BTreeSet<String> = classes.iter().map(|c| c.to_string()).collect();
        assert_eq!(want, spec_classes(&g), "{stem}: .ir.json classes vs shapes with sh:property");
        let idx = subclass_index(&g);
        let specs: Vec<FormSpec> = classes
            .iter()
            .map(|c| {
                derive_for_class_in(&g, &idx, NamedNodeRef::new(c).unwrap())
                    .unwrap_or_else(|e| panic!("{stem} {c}: {e}"))
                    .unwrap_or_else(|| panic!("{stem} {c}: no spec"))
            })
            .collect();

        let mut v = serde_json::to_value(&specs).unwrap();
        normalise(&mut v, &mut BTreeMap::new());
        let got = serde_json::to_string_pretty(&v).unwrap() + "\n";
        failures.extend(check(&format!("golden/{stem}.json"), &got).err());
        let back: Vec<FormSpec> = serde_json::from_str(&got).unwrap();
        assert_eq!(serde_json::to_value(&back).unwrap(), v, "{stem}: serde round trip");

        let conflicts: Vec<String> =
            merge_conflicts_turtle(&ttl).unwrap().iter().map(ToString::to_string).collect();
        let rel = format!("golden/{stem}.conflicts.txt");
        if conflicts.is_empty() {
            assert!(!dir().join(&rel).exists(), "{rel}: stale, {stem} has no conflict");
        } else {
            failures.extend(check(&rel, &(conflicts.join("\n") + "\n")).err());
        }

        project(&mut v);
        for (i, c) in classes.iter().enumerate() {
            let (d, h) = (&v[i], &hand[i]);
            for (f, k) in spec_diffs(d, h) {
                actual.insert((stem.clone(), local(c).to_owned(), f, k));
            }
            details.insert((stem.clone(), local(c).to_owned()), (d.clone(), h.clone()));
        }
    }
    let listed: BTreeSet<(String, String, String, String)> = SPEC_DIFFS
        .iter()
        .filter(|(s, ..)| stems.iter().any(|x| x == s))
        .map(|(s, c, f, k, _)| (s.to_string(), c.to_string(), f.to_string(), k.to_string()))
        .collect();
    for d in actual.difference(&listed) {
        let (dv, hv) = &details[&(d.0.clone(), d.1.clone())];
        failures.push(format!(
            "unlisted spec diff {d:?}\nderived: {}\nhand: {}",
            serde_json::to_string(dv).unwrap(),
            serde_json::to_string(hv).unwrap()
        ));
    }
    for d in listed.difference(&actual) {
        failures.push(format!("{d:?} no longer differs: remove from SPEC_DIFFS"));
    }
    assert!(failures.is_empty(), "{}", failures.join("\n\n"));
}
