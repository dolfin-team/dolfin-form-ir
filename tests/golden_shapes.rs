//! Golden Form IR for sample SHACL shapes (`tests/shapes/`, conventions in its
//! README). Checks shape only: no Turtle parsing, no deriver.

use dolfin_form_ir::{Editability, Field, FieldValue, FieldValues, FormSpec, Group, Origin, Path, ValueKind};
use serde::{de::DeserializeOwned, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path as FsPath, PathBuf};

const MIN_SAMPLES: usize = 10;
const MIN_FORMOL_SAMPLES: usize = 3;
const FORMOL_PREFIX: &str = "formol-";

fn dir() -> PathBuf {
    FsPath::new(env!("CARGO_MANIFEST_DIR")).join("tests/shapes")
}

/// Deserialize, then require re-serialization to give the same JSON: catches
/// unknown/misspelled keys and explicit defaults (the types are lenient).
fn strict<T: DeserializeOwned + Serialize + PartialEq + std::fmt::Debug>(p: &FsPath) -> T {
    let text = std::fs::read_to_string(p).unwrap();
    let v: serde_json::Value = serde_json::from_str(&text).unwrap_or_else(|e| panic!("{}: {e}", p.display()));
    let t: T = serde_json::from_value(v.clone()).unwrap_or_else(|e| panic!("{}: {e}", p.display()));
    let back = serde_json::to_value(&t).unwrap();
    assert_eq!(v, back, "{}: not canonical (unknown key or explicit default)", p.display());
    assert_eq!(serde_json::from_value::<T>(back).unwrap(), t);
    t
}

fn check_spec(s: &FormSpec, f: &str) {
    assert!(s.target_class.starts_with("http"), "{f}: target_class {}", s.target_class);
    assert!(!s.title.is_empty(), "{f}: {} has no title", s.target_class);
    assert!(!s.fields.is_empty(), "{f}: {} has no fields", s.target_class);
    check_fields(&s.fields, &s.groups, f);
    // plan Step 8: a single sh:hasValue fixes the field.
    for x in s.fields.iter().filter(|x| s.fixed_value(&x.id).is_some()) {
        assert_eq!(x.editable, Editability::ReadOnly, "{f}: fixed {} not read-only", x.id);
    }
    for v in s.variants.iter().flat_map(|vs| &vs.variants) {
        assert!(!v.label.is_empty(), "{f}: {} has a variant with no label", s.target_class);
        assert!(!v.fields.is_empty(), "{f}: {} has a variant with no fields", s.target_class);
        check_fields(&v.fields, &v.groups, f);
    }
}

/// Field list checks shared by a spec and its variants (ids unique within the list).
fn check_fields(fields: &[Field], groups: &[Group], f: &str) {
    for (i, x) in fields.iter().enumerate() {
        assert!(x.id.contains("://") && !x.id.starts_with("_:"), "{f}: id {}", x.id);
        if let Path::Predicate { .. } = &x.path {
            assert_eq!(x.id, x.path.key(), "{f}");
        }
        assert!(!x.label.is_empty(), "{f}: {} has no label", x.id);
        assert_eq!(x.order as usize, i, "{f}: {} order is not its rank", x.id);
        assert!(fields[..i].iter().all(|y| y.id != x.id), "{f}: duplicate {}", x.id);
        if let Some(g) = &x.group {
            assert!(groups.iter().any(|h| &h.id == g), "{f}: group {g}");
        }
        check_kind(&x.value_kind, f);
        // Qualified slots: labelled; at most one "other" (no shape), and last.
        assert!(x.slots.iter().all(|s| !s.label.is_empty()), "{f}: {} has a slot with no label", x.id);
        let others: Vec<usize> = (0..x.slots.len()).filter(|&i| x.slots[i].shape.is_none()).collect();
        assert!(others.is_empty() || others == [x.slots.len() - 1], "{f}: {} other slot not single and last", x.id);
    }
    for (i, g) in groups.iter().enumerate() {
        assert_eq!(g.order as usize, i, "{f}: group {} order is not its rank", g.id);
    }
}

fn check_kind(k: &ValueKind, f: &str) {
    match k {
        ValueKind::Nested { spec } => check_spec(spec, f),
        ValueKind::Union { kinds, .. } => kinds.iter().for_each(|k| check_kind(k, f)),
        _ => {}
    }
}

/// Field keys must be field ids of `spec`; drafts of a class with a spec in the
/// same file are checked the same way.
fn check_values(vals: &FieldValues, spec: &FormSpec, specs: &[FormSpec], f: &str, seen: &mut Vec<Origin>) {
    for (id, vs) in vals {
        assert!(spec.fields.iter().any(|x| &x.id == id), "{f}: {id} is not a field of {}", spec.target_class);
        for v in vs {
            match v {
                FieldValue::Term { origin, .. } => {
                    seen.push(*origin);
                }
                FieldValue::Draft { class, values } => {
                    if let Some(s) = specs.iter().find(|s| &s.target_class == class) {
                        check_values(values, s, specs, f, seen);
                    }
                }
            }
        }
    }
}

fn stems(files: &[String], ext: &str) -> BTreeSet<String> {
    files.iter().filter_map(|n| n.strip_suffix(ext)).map(str::to_owned).collect()
}

#[test]
fn goldens() {
    let files: Vec<String> = std::fs::read_dir(dir())
        .unwrap()
        .map(|e| e.unwrap())
        .filter(|e| e.file_type().unwrap().is_file())
        .map(|e| e.file_name().into_string().unwrap())
        .collect();
    let ttl = stems(&files, ".ttl");
    let ir = stems(&files, ".ir.json");
    let values = stems(&files, ".values.json");
    assert_eq!(ttl, ir, ".ttl and .ir.json stems differ");
    assert!(values.is_subset(&ttl), "values without .ttl: {:?}", values.difference(&ttl).collect::<Vec<_>>());
    assert!(ttl.len() >= MIN_SAMPLES, "only {} samples", ttl.len());
    let formol = ttl.iter().filter(|s| s.starts_with(FORMOL_PREFIX)).count();
    assert!(formol >= MIN_FORMOL_SAMPLES, "only {formol} formol samples");

    let mut seen = Vec::new();
    for stem in &ttl {
        let specs: Vec<FormSpec> = strict(&dir().join(format!("{stem}.ir.json")));
        assert!(!specs.is_empty(), "{stem}: empty golden");
        for s in &specs {
            check_spec(s, stem);
        }
        if values.contains(stem) {
            let vals: BTreeMap<String, FieldValues> = strict(&dir().join(format!("{stem}.values.json")));
            for (class, fv) in &vals {
                let spec = specs
                    .iter()
                    .find(|s| &s.target_class == class)
                    .unwrap_or_else(|| panic!("{stem}: values for {class}, which has no spec"));
                check_values(fv, spec, &specs, stem, &mut seen);
            }
        }
    }
    for o in [Origin::Inferred, Origin::Default] {
        assert!(seen.contains(&o), "no {o:?} value in any values file");
    }
}

#[test]
fn strict_rejects_unknown_key() {
    let v = serde_json::json!([{"target_class":"http://x/A","title":"A","bogus":1}]);
    let t: Vec<FormSpec> = serde_json::from_value(v.clone()).unwrap();
    assert_ne!(v, serde_json::to_value(&t).unwrap());
}

#[test]
fn strict_rejects_explicit_default() {
    let v = serde_json::json!([{"target_class":"http://x/A","title":"A","fields":
        [{"id":"http://x/p","path":{"kind":"predicate","iri":"http://x/p"},"order":0,"min_count":0}]}]);
    let t: Vec<FormSpec> = serde_json::from_value(v.clone()).unwrap();
    assert_ne!(v, serde_json::to_value(&t).unwrap());
}
