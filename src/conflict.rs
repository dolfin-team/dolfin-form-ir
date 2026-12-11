//! Unsatisfiable merges (plan §Step 2, work item 2): property shapes merged on
//! one form field whose constraints admit no value. Shape-author errors,
//! reported alongside the IR (the field gets `Field::unsatisfiable`), never a
//! derivation failure. Pure: crate types in, conflicts out.

use std::fmt;

use dolfin_ir::{IrConcept, IrValueType};

use crate::{Constraint, Field, Term, xsd};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ConflictKind {
    /// The `sh:in` lists have an empty intersection.
    DisjointIn,
    /// Merged `minCount` > merged `maxCount` (one shape or several).
    MinOverMax,
    /// Two `sh:datatype` values that [`datatype_compatible`] rejects.
    Datatype,
    /// A `sh:hasValue` value outside the merged `sh:in` list.
    HasValueNotInList,
    /// More distinct `sh:hasValue` values than a merged `maxCount` ≤ 1 allows.
    HasValueOverMax,
    /// A literal on one side, a reference (IRI) on the other ([`value_kind_conflict`]).
    ValueKind,
    /// Two predicates share one form field name ([`der_conflict`]). Form-only:
    /// the SHACL side keys fields by path, so it never meets this.
    NameClash,
    /// Qualified slot minimums (`sh:qualifiedMinCount`) admit no value: their
    /// sum exceeds the field `maxCount`, or one exceeds its own
    /// `sh:qualifiedMaxCount` (`derive::slots`).
    QualifiedMinOverMax,
}

impl ConflictKind {
    /// One source of wording per kind.
    pub fn label(self) -> &'static str {
        match self {
            Self::DisjointIn => "sh:in lists have no common member",
            Self::MinOverMax => "minCount exceeds maxCount",
            Self::Datatype => "incompatible datatypes",
            Self::HasValueNotInList => "sh:hasValue not in sh:in",
            Self::HasValueOverMax => "more sh:hasValue values than maxCount",
            Self::ValueKind => "incompatible value kinds",
            Self::NameClash => "two predicates share one field name",
            Self::QualifiedMinOverMax => "qualified minimums exceed the maximum count",
        }
    }
}

/// One conflict per (node shape, path, kind).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct MergeConflict {
    pub kind: ConflictKind,
    /// Node shape whose form holds the field (IRI or `_:id`).
    pub node_shape: String,
    /// Field path IRI (`Field.id`).
    pub path: String,
    /// Each part of the conflict: (shape id as in `Field.shapes`, what it
    /// says, e.g. `minCount 3`). A self-contradictory shape appears twice.
    // Source map (later todo): a Dolfin span per part goes here. Not built.
    pub parts: Vec<(String, String)>,
}

impl MergeConflict {
    /// Contributing shape ids, deduplicated, in order.
    pub fn shapes(&self) -> Vec<&str> {
        let mut v: Vec<&str> = Vec::new();
        for (s, _) in &self.parts {
            if !v.contains(&s.as_str()) {
                v.push(s);
            }
        }
        v
    }

    /// `name` shortens ids (path and shapes) for display.
    pub fn message(&self, name: impl Fn(&str) -> String) -> String {
        let part = |(s, w): &(String, String)| format!("{w} ({})", name(s));
        let head = format!("field {}", name(&self.path));
        match (self.kind, self.parts.as_slice()) {
            (ConflictKind::MinOverMax, [a, b]) => format!("{head}: {} exceeds {}", part(a), part(b)),
            (k, ps) => {
                let ps: Vec<_> = ps.iter().map(part).collect();
                format!("{head}: {}: {}", k.label(), ps.join(", "))
            }
        }
    }
}

impl fmt::Display for MergeConflict {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message(|s| s.to_owned()))
    }
}

/// The one datatype compatibility table: `a == b`, or one is an XSD ancestor
/// of the other (`xsd:int` vs `xsd:integer`). This leniency is the form's
/// choice, not SHACL's (under SHACL both can never hold); keep it here only.
/// Anything else is a conflict (`int` vs `unsignedInt`, `rdf:langString` vs
/// `xsd:string`).
pub fn datatype_compatible(a: &str, b: &str) -> bool {
    let up = |x: &str, y: &str| {
        let (Some(mut x), Some(y)) = (x.strip_prefix(xsd::NS), y.strip_prefix(xsd::NS)) else {
            return false;
        };
        while let Some(p) = xsd_parent(x) {
            if p == y {
                return true;
            }
            x = p;
        }
        false
    };
    a == b || up(a, b) || up(b, a)
}

/// Derived-type parent of an XSD local name (XSD 1.1 Part 2 §3.4).
fn xsd_parent(local: &str) -> Option<&'static str> {
    Some(match local {
        "byte" => "short",
        "short" => "int",
        "int" => "long",
        "long" => "integer",
        "integer" => "decimal",
        "unsignedByte" => "unsignedShort",
        "unsignedShort" => "unsignedInt",
        "unsignedInt" => "unsignedLong",
        "unsignedLong" => "nonNegativeInteger",
        "positiveInteger" => "nonNegativeInteger",
        "nonNegativeInteger" => "integer",
        "negativeInteger" => "nonPositiveInteger",
        "nonPositiveInteger" => "integer",
        "language" | "Name" | "NMTOKEN" => "token",
        "token" => "normalizedString",
        "normalizedString" => "string",
        "NCName" => "Name",
        "dateTimeStamp" => "dateTime",
        _ => return None,
    })
}

/// `cs`: per-contributor fields of one path in merge order, each with its
/// final shape id (as in the merged `Field.shapes`); `sh:sparql` contributors
/// already removed. At most one conflict per kind.
pub(crate) fn detect(node_shape: &str, path: &str, cs: &[(&str, &Field)]) -> Vec<MergeConflict> {
    let mut out = Vec::new();
    let mut push = |kind, parts: Vec<(String, String)>| {
        out.push(MergeConflict {
            kind,
            node_shape: node_shape.to_owned(),
            path: path.to_owned(),
            parts,
        })
    };
    let own = |s: &str, w: String| (s.to_owned(), w);

    // Strictest wins ([`strictest`]); here with the contributor holding each bound.
    let min = cs.iter().max_by_key(|(_, f)| f.min_count).filter(|(_, f)| f.min_count > 0);
    let max = cs
        .iter()
        .filter_map(|(s, f)| f.max_count.map(|m| (*s, m)))
        .reduce(|a, b| if b.1 < a.1 { b } else { a });
    if let (Some((smin, fmin)), Some((smax, m))) = (min, max)
        && fmin.min_count > m
    {
        push(
            ConflictKind::MinOverMax,
            vec![own(smin, format!("minCount {}", fmin.min_count)), own(smax, format!("maxCount {m}"))],
        );
    }

    fn of<'a, T: ?Sized>(
        cs: &[(&'a str, &'a Field)],
        pick: fn(&'a Constraint) -> Option<&'a T>,
    ) -> Vec<(&'a str, &'a T)> {
        cs.iter()
            .flat_map(|(s, f)| f.constraints.iter().filter_map(pick).map(move |x| (*s, x)))
            .collect()
    }
    let ins: Vec<(&str, &Vec<Term>)> = of(cs, |c| match c {
        Constraint::In(v) => Some(v),
        _ => None,
    });
    let in_parts = || -> Vec<(String, String)> {
        ins.iter()
            .map(|(s, v)| own(s, format!("sh:in ({})", v.iter().map(crate::term_turtle).collect::<Vec<_>>().join(" "))))
            .collect()
    };
    // Intersection with `Term ==`: value + datatype + lang, so "1"^^xsd:integer != "1".
    // ponytail: lexical, not value, equality ("01"^^xsd:integer != "1"^^xsd:integer);
    // canonicalise numeric literals if a real shape trips on it.
    let common: Option<Vec<&Term>> = ins.split_first().map(|((_, first), rest)| {
        first.iter().filter(|t| rest.iter().all(|(_, v)| v.contains(t))).collect()
    });
    if ins.len() >= 2 && common.as_ref().is_some_and(Vec::is_empty) {
        push(ConflictKind::DisjointIn, in_parts());
    }

    // ponytail: constraints() keeps one sh:datatype per shape (the smallest), so
    // a single shape with two incompatible datatypes is not seen; read iris() there to fix.
    let dts: Vec<(&str, &String)> = of(cs, |c| match c {
        Constraint::Datatype(d) => Some(d),
        _ => None,
    });
    let bad: Vec<_> = dts
        .iter()
        .filter(|(_, a)| dts.iter().any(|(_, b)| !datatype_compatible(a, b)))
        .map(|(s, d)| own(s, format!("sh:datatype <{d}>")))
        .collect();
    if !bad.is_empty() {
        push(ConflictKind::Datatype, bad);
    }

    let hvs: Vec<(&str, &Term)> = of(cs, |c| match c {
        Constraint::HasValue(t) => Some(t),
        _ => None,
    });
    let hv_part = |(s, t): &(&str, &Term)| own(s, format!("sh:hasValue {}", crate::term_turtle(t)));
    // An empty intersection is already DisjointIn; one sh:in list is its own intersection.
    if let Some(common) = common.filter(|c| !c.is_empty()) {
        let outside: Vec<_> = hvs.iter().filter(|(_, t)| !common.contains(t)).collect();
        if !outside.is_empty() {
            let mut parts: Vec<_> = outside.into_iter().map(hv_part).collect();
            parts.extend(in_parts());
            push(ConflictKind::HasValueNotInList, parts);
        }
    }

    // Only maxCount <= 1 is checked (task scope); maxCount 0 with one
    // sh:hasValue is unsatisfiable too and reported.
    let mut distinct: Vec<&Term> = hvs.iter().map(|(_, t)| *t).collect();
    distinct.sort_by_key(|t| crate::term_turtle(t));
    distinct.dedup();
    if let Some((smax, m)) = max
        && m <= 1
        && distinct.len() as u64 > u64::from(m)
    {
        let mut parts: Vec<_> = hvs.iter().map(hv_part).collect();
        parts.push(own(smax, format!("maxCount {m}")));
        push(ConflictKind::HasValueOverMax, parts);
    }
    out
}

/// The one cardinality rule: max of the `min_count`s (absent = 0), min of the
/// present `max_count`s (absent = unbounded). Both sides use it: the SHACL
/// merge (`derive::merge_path`) and the form union (`dolfin-form-widgets`
/// `multi_type_sections`); [`detect`] reports the pair it names.
pub fn strictest(cs: &[(u32, Option<u32>)]) -> (u32, Option<u32>) {
    let min = cs.iter().map(|c| c.0).max().unwrap_or(0);
    (min, cs.iter().filter_map(|c| c.1).min())
}

/// Value kind of one side of a merge, for [`value_kind_conflict`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ValueKindOf {
    /// Datatype IRI (SHACL side) or IR primitive name (`IrValueType::primitive_name`).
    Literal(String),
    Reference,
}

impl ValueKindOf {
    /// `None`: a kind with nothing to compare (quantity, unknown).
    pub fn of_ir(v: &IrValueType) -> Option<Self> {
        match v {
            IrValueType::Reference { .. } | IrValueType::ClassExpr { .. } => Some(Self::Reference),
            _ => v.primitive_name().map(|n| Self::Literal(n.to_owned())),
        }
    }

    /// The part label: `value int`, `value <xsd iri>`, `value reference`.
    pub fn part(&self) -> String {
        match self {
            Self::Literal(n) => format!("value {n}"),
            Self::Reference => "value reference".to_owned(),
        }
    }
}

/// Part label of a field name owned by `pred` ([`ConflictKind::NameClash`]).
pub fn name_part(pred: &str) -> String {
    format!("name <{pred}>")
}

/// The one value-kind rule. Two incompatible literals ([`datatype_compatible`],
/// equal names for IR primitives): `Datatype`. A literal and a reference:
/// `ValueKind`. Two references: never (a node can be an instance of both).
/// `a`/`b`: (contributor id, its kind).
pub fn value_kind_conflict(
    path: &str,
    node_shape: &str,
    a: (&str, ValueKindOf),
    b: (&str, ValueKindOf),
) -> Option<MergeConflict> {
    let kind = match (&a.1, &b.1) {
        (ValueKindOf::Literal(x), ValueKindOf::Literal(y)) if !datatype_compatible(x, y) => ConflictKind::Datatype,
        (ValueKindOf::Literal(_), ValueKindOf::Reference) | (ValueKindOf::Reference, ValueKindOf::Literal(_)) => {
            ConflictKind::ValueKind
        }
        _ => return None,
    };
    Some(MergeConflict {
        kind,
        node_shape: node_shape.to_owned(),
        path: path.to_owned(),
        parts: vec![(a.0.to_owned(), a.1.part()), (b.0.to_owned(), b.1.part())],
    })
}

/// Cross-class conflicts of two concepts a node can have together (decision
/// 2.4, IR side; SHACL side: `derive::derive_form_for_types`). Per property of
/// `a` matched in `b`: same predicate gives cardinality via [`detect`] and
/// value kind via [`value_kind_conflict`]; same name with another predicate
/// gives `NameClash` (path: `a`'s predicate). `node_shape` is `a.iri`; parts
/// name the classes. Two references to different classes are not a conflict
/// (the IR has no disjointness).
// ponytail: form values are keyed by property name; key them by predicate IRI
// if a real ontology hits NameClash.
pub fn der_conflict(a: &IrConcept, b: &IrConcept) -> Vec<MergeConflict> {
    let mut out = Vec::new();
    for p in &a.properties {
        if let Some(q) = b.properties.iter().find(|q| q.predicate_iri == p.predicate_iri) {
            let f = |min_count, max_count| Field { min_count, max_count, ..Default::default() };
            let (fa, fb) = (f(p.min_count, p.max_count), f(q.min_count, q.max_count));
            out.extend(detect(&a.iri, &p.predicate_iri, &[(a.iri.as_str(), &fa), (b.iri.as_str(), &fb)]));
            if let (Some(x), Some(y)) = (ValueKindOf::of_ir(&p.value_type), ValueKindOf::of_ir(&q.value_type)) {
                out.extend(value_kind_conflict(&p.predicate_iri, &a.iri, (&a.iri, x), (&b.iri, y)));
            }
        } else if let Some(q) = b.properties.iter().find(|q| q.name == p.name) {
            out.push(MergeConflict {
                kind: ConflictKind::NameClash,
                node_shape: a.iri.clone(),
                path: p.predicate_iri.clone(),
                parts: vec![(a.iri.clone(), name_part(&p.predicate_iri)), (b.iri.clone(), name_part(&q.predicate_iri))],
            });
        }
    }
    out.sort();
    out.dedup();
    out
}

#[cfg(test)]
mod der_tests {
    use super::*;
    use dolfin_ir::IrProperty;

    const EX: &str = "http://ex.org/";

    fn prop(name: &str, pred: &str, min: u32, max: Option<u32>, t: IrValueType) -> IrProperty {
        IrProperty {
            name: name.into(),
            predicate_iri: format!("{EX}{pred}"),
            min_count: min,
            max_count: max,
            required: min >= 1,
            value_type: t,
            list: false,
            quantity: None,
        }
    }

    fn concept(name: &str, props: Vec<IrProperty>) -> IrConcept {
        IrConcept { name: name.into(), iri: format!("{EX}{name}"), properties: props, ..Default::default() }
    }

    fn kinds(c: &[MergeConflict]) -> Vec<(ConflictKind, &str)> {
        c.iter().map(|c| (c.kind, c.path.as_str())).collect()
    }

    #[test]
    fn strictest_takes_max_min_and_min_max() {
        assert_eq!(strictest(&[(1, Some(5)), (2, Some(3)), (0, None)]), (2, Some(3)));
        assert_eq!(strictest(&[(0, None), (0, None)]), (0, None));
    }

    #[test]
    fn strictest_tie_break_keeps_first_minimum() {
        let a = Field { min_count: 0, max_count: Some(1), ..Default::default() };
        let b = Field { min_count: 2, max_count: Some(1), ..Default::default() };
        let c = Field { min_count: 3, max_count: Some(1), ..Default::default() };
        let out = detect("S", "P", &[("a", &a), ("b", &b), ("c", &c)]);
        let mo = out.iter().find(|c| c.kind == ConflictKind::MinOverMax).unwrap();
        assert_eq!(mo.parts[1].0, "a");
        assert_eq!(mo.parts[0].0, "c");
    }

    #[test]
    fn der_conflict_lang_string_vs_lang_string_ok() {
        let a = concept("A", vec![prop("x", "x", 0, Some(1), IrValueType::LangString)]);
        let b = concept("B", vec![prop("x", "x", 0, Some(1), IrValueType::LangString)]);
        assert!(der_conflict(&a, &b).is_empty());
    }

    /// Pinned on purpose: a Named `rdf:langString` field maps to the same
    /// `IrValueType`, and the SHACL side compares the IRIs the same way.
    #[test]
    fn der_conflict_lang_string_vs_string_is_datatype() {
        let a = concept("A", vec![prop("x", "x", 0, Some(1), IrValueType::LangString)]);
        let b = concept("B", vec![prop("x", "x", 0, Some(1), IrValueType::String)]);
        assert_eq!(kinds(&der_conflict(&a, &b)), [(ConflictKind::Datatype, "http://ex.org/x")]);
    }

    #[test]
    fn der_conflict_min_over_max() {
        let a = concept("A", vec![prop("x", "x", 2, None, IrValueType::String)]);
        let b = concept("B", vec![prop("x", "x", 0, Some(1), IrValueType::String)]);
        let out = der_conflict(&a, &b);
        assert_eq!(kinds(&out), [(ConflictKind::MinOverMax, "http://ex.org/x")]);
        assert_eq!(out[0].node_shape, a.iri);
        assert_eq!(out[0].shapes(), [a.iri.as_str(), b.iri.as_str()]);
    }

    #[test]
    fn der_conflict_required_vs_forbidden() {
        let a = concept("A", vec![prop("x", "x", 1, None, IrValueType::String)]);
        let b = concept("B", vec![prop("x", "x", 0, Some(0), IrValueType::String)]);
        assert_eq!(kinds(&der_conflict(&a, &b)), [(ConflictKind::MinOverMax, "http://ex.org/x")]);
    }

    #[test]
    fn der_conflict_datatype_both_literal() {
        let a = concept("A", vec![prop("x", "x", 0, Some(1), IrValueType::Int)]);
        let b = concept("B", vec![prop("x", "x", 0, Some(1), IrValueType::String)]);
        assert_eq!(kinds(&der_conflict(&a, &b)), [(ConflictKind::Datatype, "http://ex.org/x")]);
    }

    #[test]
    fn der_conflict_literal_vs_reference() {
        let a = concept("A", vec![prop("x", "x", 0, Some(1), IrValueType::String)]);
        let r = IrValueType::Reference { concept_iri: format!("{EX}C") };
        let b = concept("B", vec![prop("x", "x", 0, Some(1), r)]);
        let out = der_conflict(&a, &b);
        assert_eq!(kinds(&out), [(ConflictKind::ValueKind, "http://ex.org/x")]);
        assert_eq!(out[0].parts[1].1, "value reference");
    }

    #[test]
    fn der_conflict_name_clash() {
        let a = concept("A", vec![prop("x", "x", 0, Some(1), IrValueType::String)]);
        let b = concept("B", vec![prop("x", "y", 0, Some(1), IrValueType::String)]);
        let out = der_conflict(&a, &b);
        assert_eq!(kinds(&out), [(ConflictKind::NameClash, "http://ex.org/x")]);
        assert_eq!(out[0].parts[1].1, name_part("http://ex.org/y"));
    }

    #[test]
    fn der_conflict_compatible_is_empty() {
        let a = concept("A", vec![prop("x", "x", 0, Some(1), IrValueType::String)]);
        let b = concept("B", vec![prop("x", "x", 0, Some(1), IrValueType::String)]);
        assert!(der_conflict(&a, &b).is_empty());
    }
}
