#![cfg(feature = "derive")]

use dolfin_form_ir::derive::derive_form_turtle;
use dolfin_form_ir::{owned_nodes, Field, FormSpec, Path, ValueKind};
use std::collections::HashSet;

const EX: &str = "http://example.org/ns#";

fn objs<'a>(t: &'a [(&'a str, &'a str, &'a str)]) -> impl Fn(&str, &str) -> Vec<String> + 'a {
    move |s, p| t.iter().filter(|x| x.0 == s && x.1 == p).map(|x| x.2.to_string()).collect()
}

fn nested_f(p: &str, inner: FormSpec) -> Field {
    Field {
        id: p.into(),
        path: Path::Predicate { iri: p.into(), inverse: false },
        value_kind: ValueKind::Nested { spec: Box::new(inner) },
        ..Default::default()
    }
}

/// The shipping field has `sh:class` + `sh:node` (a Reference, picked), billing has
/// `sh:node` alone (Nested, owned). On the derived spec with absolute IRIs only
/// the billing object is owned. A hand-built spec cannot prove this.
#[test]
fn owned_nodes_on_derived_spec() {
    let ttl = include_str!("shapes/nested-node.ttl");
    let spec = derive_form_turtle(ttl, &format!("{EX}OrderShape")).unwrap();
    let ship = format!("{EX}shippingAddress");
    let bill = format!("{EX}billingAddress");
    let t = [("urn:o", ship.as_str(), "urn:ship"), ("urn:o", bill.as_str(), "urn:bill")];
    let got = owned_nodes(&spec, "urn:o", 4, &objs(&t));
    assert_eq!(got, HashSet::from(["urn:bill".to_string()]));
}

/// Owned two levels down is found; `max_depth` caps the walk.
#[test]
fn owned_nodes_recurses_and_caps_depth() {
    let leaf = FormSpec::default();
    let mid = FormSpec { fields: vec![nested_f("urn:p2", leaf)], ..Default::default() };
    let root = FormSpec { fields: vec![nested_f("urn:p1", mid)], ..Default::default() };
    let t = [("r", "urn:p1", "a"), ("a", "urn:p2", "b")];
    assert_eq!(owned_nodes(&root, "r", 4, &objs(&t)), HashSet::from(["a".into(), "b".into()]));
    assert_eq!(owned_nodes(&root, "r", 1, &objs(&t)), HashSet::from(["a".into()]));
}

/// Inverse Nested, Union-with-Nested-arm and Reference fields own nothing; a node
/// reachable under two parents is returned once.
#[test]
fn owned_nodes_skips_inverse_union_reference() {
    let mut inv = nested_f("urn:p", FormSpec::default());
    inv.path = Path::Predicate { iri: "urn:p".into(), inverse: true };
    let uni = Field {
        id: "u".into(),
        path: Path::Predicate { iri: "urn:u".into(), inverse: false },
        value_kind: ValueKind::union(vec![ValueKind::Nested { spec: Box::new(FormSpec::default()) }]),
        ..Default::default()
    };
    let rf = Field {
        id: "r".into(),
        path: Path::Predicate { iri: "urn:r".into(), inverse: false },
        value_kind: ValueKind::Reference { class: "urn:C".into() },
        ..Default::default()
    };
    let root = FormSpec { fields: vec![inv, uni, rf], ..Default::default() };
    let t = [("r", "urn:p", "x"), ("r", "urn:u", "y"), ("r", "urn:r", "z")];
    assert!(owned_nodes(&root, "r", 4, &objs(&t)).is_empty());

    let two = FormSpec {
        fields: vec![nested_f("urn:a", FormSpec::default()), nested_f("urn:b", FormSpec::default())],
        ..Default::default()
    };
    let t = [("r", "urn:a", "x"), ("r", "urn:b", "x")];
    assert_eq!(owned_nodes(&two, "r", 4, &objs(&t)), HashSet::from(["x".to_string()]));
}
