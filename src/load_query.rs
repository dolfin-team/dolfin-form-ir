//! Shape-driven step 5, flow 1 ("Load"): one [`FormSpec`] → one SPARQL
//! `CONSTRUCT` that fetches what the form shows of one instance.
//!
//! - Decision 5.2: only the triples the spec lists are fetched: the focus
//!   node's `rdf:type`, one pattern per field (plus the cells of a list
//!   field), owned nested nodes
//!   ([`ValueKind::Nested`], recursively, with their `rdf:type`), and the
//!   `rdf:type` + `rdfs:label` (every language) of referenced nodes
//!   ([`ValueKind::Reference`] and the reference arms of
//!   [`ValueKind::Union`]). Never `DESCRIBE`, never `?s ?p ?o`.
//! - Labels: `rdfs:label` plus the class's display predicate, the one
//!   Formol's reference picker labels instances with. [`ValueKind::Reference`]
//!   carries only the class, so the caller maps class → predicate
//!   ([`DisplayOf`]); the IR stays as is.
//! - Every pattern sits in an `OPTIONAL`, and sibling branches are joined
//!   with `UNION`, not chained: chained OPTIONALs join as a cross product (5
//!   fields of 10 values = 10⁵ rows), a union costs the sum. A nested node's
//!   patterns sit inside the OPTIONAL that binds it. Unbound template triples
//!   are dropped by SPARQL, so no `FILTER(BOUND())`.
//! - Paths: a non-predicate path ([`Path::Sequence`]) is skipped, the same
//!   rule as the deriver, which gives such a property no field.
//! - Lists: a [`crate::Field`] with `list` (Raft `list of T`) also fetches
//!   its `rdf:List` cells, `?v rdf:rest* ?c . ?c rdf:first ?e . ?c rdf:rest
//!   ?n`, inside the field's OPTIONAL. The `first` and `rest` triples go to
//!   the template (the path does not), so order can be rebuilt from the
//!   `rdf:rest` chain. `?e` takes the field's kind (a reference's type and
//!   label, a nested node's patterns). `rdf:nil` matches `rdf:rest*` but
//!   binds no `rdf:first`. A list marker on an inverse path is ignored.
//! - Decision 5.4: nested nodes are expected to have minted IRIs. Legacy
//!   blank-node nested data still loads, but blank node ids are not stable
//!   across loads, so such nodes cannot be diffed.
//! - Authorization (Step 10 item 1, Formol-Plan §3.4): [`load_query_for`]
//!   takes an [`Access`]; a guarded one adds the `canSee` guard on the focus
//!   (hidden = empty graph, "not found"), on each owned nested node (hidden =
//!   field value and subtree dropped) and on each referenced node (hidden =
//!   link kept, type, label and a union's nested arm gone: the widget shows
//!   the local name; dropping the link would make an edit diff delete it).
//! - Variables come from a counter (`?t0`, `?v1`, ...), never from IRIs;
//!   full IRIs, no `PREFIX` lines: the output is deterministic. No I/O.

use std::collections::HashSet;
use std::fmt;

use dolfin_ir::access::{Access, Restriction};

use crate::{FormSpec, MAX_NESTING, Path, ValueKind, rdf, rdfs};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LoadQueryError {
    /// The focus or a path IRI is not an absolute IRI (or would break out of
    /// a SPARQL `IRIREF`).
    InvalidIri { iri: String, reason: String },
    /// Nesting deeper than [`MAX_NESTING`] (also what a cyclic hand-built
    /// spec runs into).
    TooDeep,
}

impl fmt::Display for LoadQueryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            LoadQueryError::InvalidIri { iri, reason } => write!(f, "invalid IRI {iri:?}: {reason}"),
            LoadQueryError::TooDeep => write!(f, "form nests deeper than {MAX_NESTING} levels"),
        }
    }
}

impl std::error::Error for LoadQueryError {}

/// SPARQL `IRIREF` safety gate: `<s>` when `s` passes the workspace's one
/// absolute-IRI gate, [`dolfin_ir::iri::parse_absolute_iri`]. Every IRI
/// interpolated into the query passes here first. Formol (`subject_id`,
/// `review`) and Agrafe's public forms call it too, and `dolfin_ir`'s
/// `iri_ref_ok` shares the same gate, so their rules cannot drift apart.
pub fn sparql_iri(s: &str) -> Result<String, LoadQueryError> {
    dolfin_ir::iri::parse_absolute_iri(s)
        .map(|()| format!("<{s}>"))
        .map_err(|reason| LoadQueryError::InvalidIri { iri: s.into(), reason })
}

/// Class IRI → the display predicate IRI the reference picker labels that
/// class's instances with, or `None`. A closure keeps this crate free of the
/// deployment IR (dolfin-form-widgets owns the mapping).
pub type DisplayOf<'a> = &'a dyn Fn(&str) -> Option<String>;

fn type_iri() -> String {
    format!("<{}>", rdf::TYPE)
}

fn label_iri() -> String {
    format!("<{}>", rdfs::LABEL)
}

struct Gen<'a> {
    n: usize,
    template: Vec<String>,
    display_of: DisplayOf<'a>,
    /// `None`: nothing to guard (open access), never "nobody checked".
    guard: Option<&'a Restriction<'a>>,
}

impl Gen<'_> {
    /// `body` plus the `canSee` guard on `node` (same group, so `node` is bound).
    fn guarded(&self, node: &str, body: String) -> String {
        match self.guard {
            Some(r) => format!("{body} {}", r.node_guard(node)),
            None => body,
        }
    }

    fn var(&mut self, prefix: char) -> String {
        self.n += 1;
        format!("?{prefix}{}", self.n - 1)
    }

    /// `s p ?x` as a template triple; returns it as a branch body.
    fn triple(&mut self, s: &str, p: &str, o: &str) -> String {
        let t = format!("{s} {p} {o}");
        self.template.push(t.clone());
        t
    }

    /// Branches of one subject: its `rdf:type`, then one per field in spec
    /// order (no dedup by path: two fields on one path get two variables).
    fn node(&mut self, subj: &str, spec: &FormSpec, depth: usize) -> Result<Vec<String>, LoadQueryError> {
        if depth > MAX_NESTING {
            return Err(LoadQueryError::TooDeep);
        }
        let t = self.var('t');
        let mut out = vec![self.triple(subj, &type_iri(), &t)];
        for field in &spec.fields {
            // ponytail: Path::Sequence skipped, same rule as the deriver (no field is derived)
            let Path::Predicate { iri: p, inverse } = &field.path else { continue };
            let p = sparql_iri(p)?;
            let v = self.var('v');
            let head = if *inverse { self.triple(&v, &p, subj) } else { self.triple(subj, &p, &v) };
            // An inverse list field is meaningless: fetched as a plain field.
            // The head is a blank list node: no guard on it, the cells guard
            // their elements.
            if field.list && !*inverse {
                let cells = self.list_cells(&v, &field.value_kind, depth)?;
                out.push(format!("{head} . OPTIONAL {{ {cells} }}"));
                continue;
            }
            let inner = self.kind(&v, &field.value_kind, depth)?;
            out.push(match self.guard {
                _ if inner.is_empty() => head,
                // An owned node's guard sits with its link: hidden drops both.
                Some(_) if matches!(field.value_kind, ValueKind::Nested { .. }) => {
                    self.guarded(&v, format!("{head} . {}", union_of(&inner)))
                }
                // Referenced node (or union arms): the guard is the condition
                // of an OPTIONAL bound to the link, so hidden drops the type,
                // label and nested arm but keeps the link. A FILTER inside each
                // branch would not: those branches are evaluated before `?v`
                // is bound, and the link row is lost once another node passes.
                Some(_) => format!("{head} . OPTIONAL {{ {} }}", self.guarded(&v, union_of(&inner))),
                None => format!("{head} . {}", union_of(&inner)),
            });
        }
        Ok(out)
    }

    /// Cells of the `rdf:List` headed by `v`, as one body. `rdf:rest*` is
    /// zero-or-more, so the head is the first cell; `rdf:nil` matches too but
    /// binds no `rdf:first`. The path stays in WHERE only (a template holds no
    /// paths); the first/rest triples go to the template so order can be
    /// rebuilt from the chain. A guarded element is handled like a reference
    /// even when nested: hidden drops its subtree but keeps the cell, else
    /// the chain breaks.
    fn list_cells(&mut self, v: &str, k: &ValueKind, depth: usize) -> Result<String, LoadQueryError> {
        let (c, e, n) = (self.var('c'), self.var('e'), self.var('n'));
        let (first, rest) = (format!("<{}>", rdf::FIRST), format!("<{}>", rdf::REST));
        let walk = format!("{v} {rest}* {c}");
        let fst = self.triple(&c, &first, &e);
        let nxt = self.triple(&c, &rest, &n);
        let cell = format!("{walk} . {fst} . {nxt}");
        let elem = self.kind(&e, k, depth)?;
        Ok(match self.guard {
            _ if elem.is_empty() => cell,
            Some(_) => format!("{cell} . OPTIONAL {{ {} }}", self.guarded(&e, union_of(&elem))),
            None => format!("{cell} . {}", union_of(&elem)),
        })
    }

    /// Branches about the value `v` of a field of kind `k`.
    fn kind(&mut self, v: &str, k: &ValueKind, depth: usize) -> Result<Vec<String>, LoadQueryError> {
        match k {
            ValueKind::Reference { class } => self.reference(v, &[class.as_str()]),
            ValueKind::Nested { spec } => self.node(v, spec, depth + 1),
            ValueKind::Union { kinds, .. } => {
                // Reference arms share one type + label fetch; literal / enum
                // arms add nothing (the value triple is already there). A
                // Nested arm fetches the type again under its own variable:
                // redundant, harmless. A union costs no level (as in the
                // deriver); its Nested arm's `node` adds the one level.
                let classes: Vec<&str> = kinds
                    .iter()
                    .filter_map(|k| match k {
                        ValueKind::Reference { class } => Some(class.as_str()),
                        _ => None,
                    })
                    .collect();
                let mut out = if classes.is_empty() { Vec::new() } else { self.reference(v, &classes)? };
                for k in kinds.iter().filter(|k| !matches!(k, ValueKind::Reference { .. })) {
                    out.extend(self.kind(v, k, depth)?);
                }
                Ok(out)
            }
            ValueKind::Literal { .. } | ValueKind::Enum { .. } | ValueKind::Unspecified => Ok(Vec::new()),
        }
    }

    /// A referenced node: `rdf:type`, `rdfs:label`, then one branch per
    /// distinct display predicate of `classes` (arm order; `rdfs:label`
    /// skipped). A bad display predicate fails the load: a broken IR must show.
    fn reference(&mut self, v: &str, classes: &[&str]) -> Result<Vec<String>, LoadQueryError> {
        let (t, l) = (self.var('t'), self.var('l'));
        let mut out = vec![
            self.triple(v, &type_iri(), &t),
            self.triple(v, &label_iri(), &l),
        ];
        let mut seen: Vec<String> = Vec::new();
        for d in classes.iter().filter_map(|c| (self.display_of)(c)) {
            if d != rdfs::LABEL && !seen.contains(&d) {
                let (p, l) = (sparql_iri(&d)?, self.var('l'));
                out.push(self.triple(v, &p, &l));
                seen.push(d);
            }
        }
        Ok(out)
    }
}

/// One body: `OPTIONAL { b }`; more: `{ OPTIONAL { b1 } } UNION { ... }`.
fn union_of(bodies: &[String]) -> String {
    match bodies {
        [b] => format!("OPTIONAL {{ {b} }}"),
        _ => bodies.iter().map(|b| format!("{{ OPTIONAL {{ {b} }} }}")).collect::<Vec<_>>().join(" UNION "),
    }
}

/// The `CONSTRUCT` loading `focus` for `spec` (module doc) as the user of
/// `access` may see it; `display_of` gives referenced classes' display
/// predicates ([`DisplayOf`]).
pub fn load_query_for(
    spec: &FormSpec,
    focus: &str,
    display_of: DisplayOf<'_>,
    access: &Access<'_>,
) -> Result<String, LoadQueryError> {
    build(spec, focus, display_of, access.restriction())
}

/// Unguarded: crate-internal (tests), never for an authenticated caller.
#[cfg(test)]
pub(crate) fn load_query(spec: &FormSpec, focus: &str, display_of: DisplayOf<'_>) -> Result<String, LoadQueryError> {
    build(spec, focus, display_of, None)
}

fn build(
    spec: &FormSpec,
    focus: &str,
    display_of: DisplayOf<'_>,
    guard: Option<&Restriction<'_>>,
) -> Result<String, LoadQueryError> {
    let focus = sparql_iri(focus)?;
    let mut g = Gen { n: 0, template: Vec::new(), display_of, guard };
    let top = g.node(&focus, spec, 0)?;
    let template: String = g.template.iter().map(|t| format!("  {t} .\n")).collect();
    let body = g.guarded(&focus, union_of(&top));
    Ok(format!("CONSTRUCT {{\n{template}}} WHERE {{\n  {body}\n}}"))
}

/// Predicates of the root-level single inverse fields of `spec`, deduplicated,
/// in field order: what [`inverse_query`] reads.
pub fn inverse_predicates(spec: &FormSpec) -> Vec<&str> {
    let mut preds: Vec<&str> = Vec::new();
    for p in spec.fields.iter().filter_map(|f| f.path.single_inverse()) {
        if !preds.contains(&p) {
            preds.push(p);
        }
    }
    preds
}

/// `SELECT DISTINCT ?p ?s ?g`: the IRI subjects pointing at `focus` through each
/// root-level single inverse field of `spec` (`?s p <focus>`), in any graph
/// but `exclude_graph` (the inferred graph: view shows asserted edges). `?g`
/// is the graph, so the caller can lock fixed-graph (snapshot, mapped) values.
/// `Ok(None)` when the spec has no such field. Every IRI goes through the
/// [`sparql_iri`] gate; the predicates come from the served spec, never client input.
/// Pattern from [`graph_pattern`], like Formol's delete `incoming_query`; with
/// `default_graph` there is no `?g`, so no exclusion filter (Live has none).
pub fn inverse_query(
    spec: &FormSpec,
    focus: &str,
    exclude_graph: Option<&str>,
    limit: usize,
    default_graph: bool,
) -> Result<Option<String>, LoadQueryError> {
    let preds = inverse_predicates(spec);
    if preds.is_empty() {
        return Ok(None);
    }
    let values = preds.iter().map(|p| sparql_iri(p)).collect::<Result<Vec<_>, _>>()?.join(" ");
    let focus = sparql_iri(focus)?;
    let excl = exclude_graph.map(sparql_iri).transpose()?.filter(|_| !default_graph);
    let excl = excl.map(|g| format!(" FILTER(?g != {g})")).unwrap_or_default();
    let pattern = graph_pattern(default_graph, &format!("?s ?p {focus}"));
    Ok(Some(format!(
        "SELECT DISTINCT ?p ?s ?g WHERE {{ VALUES ?p {{ {values} }} {pattern} FILTER(isIRI(?s)){excl} }} LIMIT {limit}"
    )))
}

/// `body` bound to its named graph `?g` (deployment), or as is (Live).
/// Live keeps asserted data in the default graph; its only named graph is the
/// inferred mirror, so `GRAPH ?g` there sees no stored triple.
/// Binds nothing itself: callers that project `?g` get it unbound on Live.
pub fn graph_pattern(default_graph: bool, body: &str) -> String {
    match default_graph {
        true => body.to_string(),
        false => format!("GRAPH ?g {{ {body} }}"),
    }
}

/// Nodes `root` owns through `spec` (plan decision 7.1: `sh:node` without
/// `sh:class`, which the deriver serves as [`ValueKind::Nested`]; `sh:class`
/// is checked first in `derive.rs::value_kind`, so a shape with both is a
/// Reference). Walks each forward-predicate `Nested` field: `objects(subject,
/// predicate)` gives its IRI objects (list members included; the caller
/// filters invalid IRIs), then walks their inner spec, `max_depth` levels.
/// Reference, Union, inverse and Sequence fields own nothing, so neither does
/// a node reached only through one. A node reached under two parents is
/// expanded under the first inner spec only (first-seen wins).
///
/// formol-web's IR-driven loader (`next_level_subjects`) uses the same depth
/// cap and object walk; its caller intersects the two, so a mismatch can only
/// KEEP a node, never over-delete.
pub fn owned_nodes(
    spec: &FormSpec,
    root: &str,
    max_depth: u32,
    objects: &dyn Fn(&str, &str) -> Vec<String>,
) -> HashSet<String> {
    let mut out = HashSet::new();
    let mut level: Vec<(String, &FormSpec)> = vec![(root.to_string(), spec)];
    for _ in 0..max_depth {
        let mut next = Vec::new();
        for (s, spec) in &level {
            for f in &spec.fields {
                let (Path::Predicate { iri: p, inverse: false }, ValueKind::Nested { spec: inner }) =
                    (&f.path, &f.value_kind)
                else {
                    continue;
                };
                for o in objects(s, p) {
                    if out.insert(o.clone()) {
                        next.push((o, &**inner));
                    }
                }
            }
        }
        level = next;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Field, FormSpec, Path, ValueKind, MAX_NESTING};

    const NS: &str = "http://ex.org/";
    const FOCUS: &str = "http://ex.org/i/1";
    const TYPE: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#type";
    const LABEL: &str = "http://www.w3.org/2000/01/rdf-schema#label";

    fn f(id: &str, iri: &str, kind: ValueKind) -> Field {
        Field {
            id: id.into(),
            path: Path::Predicate { iri: iri.into(), inverse: false },
            value_kind: kind,
            ..Default::default()
        }
    }
    fn lit() -> ValueKind {
        ValueKind::Literal { datatype: crate::xsd::STRING.into(), units: Vec::new() }
    }
    fn reference() -> ValueKind {
        ValueKind::Reference { class: format!("{NS}C") }
    }
    fn spec(fields: Vec<Field>) -> FormSpec {
        FormSpec { fields, ..Default::default() }
    }
    fn parses(q: &str) {
        spargebra::SparqlParser::new().parse_query(q).unwrap_or_else(|e| panic!("{e}\n{q}"));
    }
    fn ok(s: &FormSpec) -> String {
        let q = load_query(s, FOCUS, &|_| None).unwrap();
        parses(&q);
        q
    }
    /// chain of `levels` nested specs below the root.
    fn chain(levels: usize) -> FormSpec {
        let mut s = spec(vec![f("leaf", &format!("{NS}leaf"), lit())]);
        for _ in 0..levels {
            s = spec(vec![f("n", &format!("{NS}n"), ValueKind::Nested { spec: Box::new(s) })]);
        }
        s
    }

    #[test]
    fn load_query_flat_literals() {
        let s = spec(vec![
            f("a", &format!("{NS}a"), lit()),
            f("b", &format!("{NS}b"), lit()),
            f("c", &format!("{NS}c"), lit()),
        ]);
        let q = ok(&s);
        let (tmpl, wh) = q.split_once("} WHERE {").unwrap();
        // template: type + 3 fields
        assert_eq!(tmpl.lines().filter(|l| l.trim_end().ends_with(" .")).count(), 4, "{q}");
        // one OPTIONAL per pattern
        assert_eq!(wh.matches("OPTIONAL {").count(), 4, "{q}");
        for p in ["a", "b", "c"] {
            assert!(tmpl.contains(&format!("<{FOCUS}> <{NS}{p}> ?v")), "{q}");
            assert!(wh.contains(&format!("<{FOCUS}> <{NS}{p}> ?v")), "{q}");
        }
        assert!(!q.contains("DESCRIBE") && !q.contains("?s ?p ?o") && !q.contains("FILTER"));
    }

    #[test]
    fn load_query_reference_adds_type_and_label() {
        let q = ok(&spec(vec![f("r", &format!("{NS}r"), reference())]));
        let (tmpl, wh) = q.split_once("} WHERE {").unwrap();
        for part in [tmpl, wh] {
            assert!(part.contains(&format!("<{TYPE}> ?t")), "{q}");
            assert!(part.contains(&format!("<{LABEL}> ?l")), "{q}");
        }
    }

    #[test]
    fn load_query_nested_inside_outer_optional() {
        let inner = spec(vec![f("r", &format!("{NS}r"), lit())]);
        let q = ok(&spec(vec![f("n", &format!("{NS}n"), ValueKind::Nested { spec: Box::new(inner) })]));
        assert_eq!(
            q,
            format!(
                "CONSTRUCT {{\n  <{FOCUS}> <{TYPE}> ?t0 .\n  <{FOCUS}> <{NS}n> ?v1 .\n  ?v1 <{TYPE}> ?t2 .\n  ?v1 <{NS}r> ?v3 .\n}} WHERE {{\n  \
                 {{ OPTIONAL {{ <{FOCUS}> <{TYPE}> ?t0 }} }} UNION {{ OPTIONAL {{ <{FOCUS}> <{NS}n> ?v1 . \
                 {{ OPTIONAL {{ ?v1 <{TYPE}> ?t2 }} }} UNION {{ OPTIONAL {{ ?v1 <{NS}r> ?v3 }} }} }} }}\n}}"
            )
        );
        let wh = q.split_once("} WHERE {").unwrap().1;
        let open = wh.find(&format!("OPTIONAL {{ <{FOCUS}> <{NS}n> ?v")).expect(&q);
        // walk braces from the outer OPTIONAL's `{`; inner `<r>` must occur at depth >= 1
        let brace = open + "OPTIONAL ".len();
        let mut depth = 0i32;
        let mut close = None;
        for (i, c) in wh[brace..].char_indices() {
            match c {
                '{' => depth += 1,
                '}' => {
                    depth -= 1;
                    if depth == 0 {
                        close = Some(brace + i);
                        break;
                    }
                }
                _ => {}
            }
        }
        let close = close.expect("unbalanced");
        let inner_at = wh.find(&format!("<{NS}r> ?v")).expect(&q);
        assert!(inner_at > brace && inner_at < close, "inner pattern outside outer OPTIONAL:\n{q}");
        // nested node type is fetched too
        assert!(wh[brace..close].contains(&format!("<{TYPE}> ?t")), "{q}");
    }

    #[test]
    fn load_query_union_labels_reference_arms_only() {
        let q = ok(&spec(vec![f("u", &format!("{NS}u"), ValueKind::union(vec![lit(), reference()]))]));
        assert_eq!(q.matches(&format!("<{NS}u> ?v")).count(), 2, "value triple once in template, once in WHERE: {q}");
        assert_eq!(q.matches(LABEL).count(), 2, "{q}"); // template + WHERE
        let q2 = ok(&spec(vec![f("u", &format!("{NS}u"), ValueKind::union(vec![lit(), lit()]))]));
        assert!(!q2.contains(LABEL), "{q2}");
        assert!(q2.contains(&format!("<{NS}u> ?v")));
    }

    #[test]
    fn load_query_same_path_twice_distinct_vars() {
        let q = ok(&spec(vec![f("a", &format!("{NS}p"), lit()), f("b", &format!("{NS}p"), lit())]));
        let wh = q.split_once("} WHERE {").unwrap().1;
        assert_eq!(wh.matches(&format!("<{NS}p> ?v")).count(), 2, "{q}");
        let vars: std::collections::BTreeSet<_> =
            wh.split(|c: char| !(c.is_alphanumeric() || c == '?')).filter(|t| t.starts_with("?v")).collect();
        assert_eq!(vars.len(), 2, "{q}");
    }

    /// Also the recursive-shape case: FormSpec nests via Box, so a real cycle
    /// can't be built; a deep clone chain is what a cyclic hand-built spec hits.
    #[test]
    fn load_query_too_deep() {
        assert!(load_query(&chain(MAX_NESTING), FOCUS, &|_| None).is_ok());
        assert_eq!(load_query(&chain(MAX_NESTING + 1), FOCUS, &|_| None), Err(LoadQueryError::TooDeep));
    }

    /// A union costs no level: its Nested arm counts once, as in the deriver.
    #[test]
    fn load_query_union_nested_counts_one_level() {
        let leaf = spec(vec![f("leaf", &format!("{NS}leaf"), lit())]);
        let mut s = spec(vec![f(
            "u",
            &format!("{NS}u"),
            ValueKind::union(vec![lit(), ValueKind::Nested { spec: Box::new(leaf) }]),
        )]);
        // the union's nested spec sits at level MAX_NESTING
        for _ in 0..MAX_NESTING - 1 {
            s = spec(vec![f("n", &format!("{NS}n"), ValueKind::Nested { spec: Box::new(s) })]);
        }
        assert!(load_query(&s, FOCUS, &|_| None).is_ok());
        let over = spec(vec![f("n", &format!("{NS}n"), ValueKind::Nested { spec: Box::new(s) })]);
        assert_eq!(load_query(&over, FOCUS, &|_| None), Err(LoadQueryError::TooDeep));
    }

    #[test]
    fn load_query_repeated_field_same_as_single() {
        let mut one = f("a", &format!("{NS}a"), lit());
        let mut many = one.clone();
        one.max_count = Some(1);
        many.max_count = Some(5);
        assert_eq!(ok(&spec(vec![one])), ok(&spec(vec![many])));
    }

    #[test]
    fn sparql_iri_rejects_and_accepts() {
        assert_eq!(sparql_iri("http://ex.org/a").unwrap(), "<http://ex.org/a>");
        assert!(matches!(sparql_iri("http://ex.org/a>"), Err(LoadQueryError::InvalidIri { .. })));
    }

    /// Decision 5.2 against real data: exactly the shown triples come back,
    /// neither the focus's unrelated property nor the referenced node's other ones.
    #[test]
    fn load_query_runs_against_store() {
        use oxigraph::io::RdfFormat;
        use oxigraph::sparql::{QueryResults, SparqlEvaluator};
        use oxigraph::store::Store;
        let store = Store::new().unwrap();
        let data = format!(
            "<{FOCUS}> <{TYPE}> <{NS}Thing> .\n\
             <{FOCUS}> <{NS}a> \"x\" .\n\
             <{FOCUS}> <{NS}m> \"1\" .\n<{FOCUS}> <{NS}m> \"2\" .\n\
             <{FOCUS}> <{NS}r> <{NS}ref1> .\n\
             <{NS}ref1> <{TYPE}> <{NS}C> .\n<{NS}ref1> <{LABEL}> \"Ref one\" .\n\
             <{NS}ref1> <{NS}secret> \"no\" .\n\
             <{FOCUS}> <{NS}u> <{NS}ref2> .\n\
             <{NS}ref2> <{TYPE}> <{NS}C> .\n<{NS}ref2> <{LABEL}> \"Ref two\" .\n\
             <{FOCUS}> <{NS}n> <{NS}i/n1> .\n\
             <{NS}i/n1> <{TYPE}> <{NS}N> .\n<{NS}i/n1> <{NS}x> \"nx\" .\n\
             <{FOCUS}> <{NS}unrelated> \"drop me\" .\n"
        );
        store.load_from_reader(RdfFormat::NTriples, data.as_bytes()).unwrap();
        let s = spec(vec![
            f("a", &format!("{NS}a"), lit()),
            f("m", &format!("{NS}m"), lit()),
            f("r", &format!("{NS}r"), reference()),
            f("u", &format!("{NS}u"), ValueKind::union(vec![lit(), reference()])),
            f("n", &format!("{NS}n"), ValueKind::Nested { spec: Box::new(spec(vec![f("x", &format!("{NS}x"), lit())])) }),
        ]);
        let q = ok(&s);
        let QueryResults::Graph(it) = SparqlEvaluator::new().parse_query(&q).unwrap().on_store(&store).execute().unwrap()
        else {
            panic!("not a graph result")
        };
        let got: std::collections::BTreeSet<String> = it.map(|t| t.unwrap().to_string()).collect();
        // every data line but `unrelated` and `secret`
        let want: std::collections::BTreeSet<String> = data
            .lines()
            .filter(|l| !l.contains("unrelated") && !l.contains("secret"))
            .map(|l| l.trim_end_matches(" .").to_string())
            .collect();
        assert_eq!(got, want);
        assert_eq!(got.len(), 13);
    }

    /// The list fetch returns every cell (first + rest, so the chain is
    /// whole) and each referenced member's label.
    #[test]
    fn load_query_list_runs_against_store() {
        use oxigraph::io::RdfFormat;
        use oxigraph::sparql::{QueryResults, SparqlEvaluator};
        use oxigraph::store::Store;
        let store = Store::new().unwrap();
        let data = format!(
            "<{FOCUS}> <{NS}l> ( <{NS}a> <{NS}b> <{NS}c> ) .\n\
             <{NS}a> <{LABEL}> \"A\" .\n<{NS}c> <{LABEL}> \"C\" .\n"
        );
        store.load_from_reader(RdfFormat::Turtle, data.as_bytes()).unwrap();
        let q = ok(&spec(vec![lf("l", &format!("{NS}l"), reference())]));
        let QueryResults::Graph(it) = SparqlEvaluator::new().parse_query(&q).unwrap().on_store(&store).execute().unwrap()
        else {
            panic!("not a graph result")
        };
        // A CONSTRUCT repeats a triple once per row: count distinct ones.
        let got: std::collections::BTreeSet<String> = it.map(|t| t.unwrap().to_string()).collect();
        let n = |p: &str| got.iter().filter(|t| t.contains(p)).count();
        assert_eq!((n("rdf-syntax-ns#first"), n("rdf-syntax-ns#rest")), (3, 3), "{got:#?}");
        assert_eq!(n(LABEL), 2, "{got:#?}");
        assert_eq!(n(&format!("<{FOCUS}> <{NS}l>")), 1, "{got:#?}");
    }

    #[test]
    fn load_query_rejects_hostile_iri() {
        let s = spec(vec![f("a", &format!("{NS}a"), lit())]);
        for c in ['<', '>', ' ', '"', '{', '}', '|', '^', '`', '\\', '\u{1}', '\n'] {
            let bad = format!("http://e/a{c}b");
            assert!(matches!(load_query(&s, &bad, &|_| None), Err(LoadQueryError::InvalidIri { .. })), "focus {c:?}");
            let sp = spec(vec![f("a", &bad, lit())]);
            assert!(matches!(load_query(&sp, FOCUS, &|_| None), Err(LoadQueryError::InvalidIri { .. })), "path {c:?}");
        }
        for bad in ["", "name"] {
            assert!(matches!(load_query(&s, bad, &|_| None), Err(LoadQueryError::InvalidIri { .. })), "focus {bad:?}");
            let sp = spec(vec![f("a", bad, lit())]);
            assert!(matches!(load_query(&sp, FOCUS, &|_| None), Err(LoadQueryError::InvalidIri { .. })), "path {bad:?}");
        }
    }

    /// Same rule as the deriver: a non-predicate path gives no field, so it
    /// fetches nothing.
    #[test]
    fn load_query_sequence_path_skipped() {
        let mut fld = f("s", &format!("{NS}s"), lit());
        fld.path = Path::Sequence { steps: vec![Path::Predicate { iri: format!("{NS}a"), inverse: false }] };
        let q = ok(&spec(vec![fld, f("b", &format!("{NS}b"), lit())]));
        assert!(!q.contains(&format!("<{NS}a>")) && q.contains(&format!("<{NS}b>")), "{q}");
    }

    fn lf(id: &str, iri: &str, kind: ValueKind) -> Field {
        Field { list: true, ..f(id, iri, kind) }
    }

    #[test]
    fn load_query_list_field_fetches_elements() {
        let q = ok(&spec(vec![lf("l", &format!("{NS}l"), lit())]));
        let (first, rest) = (format!("<{}>", crate::rdf::FIRST), format!("<{}>", crate::rdf::REST));
        assert_eq!(
            q,
            format!(
                "CONSTRUCT {{\n  <{FOCUS}> <{TYPE}> ?t0 .\n  <{FOCUS}> <{NS}l> ?v1 .\n  ?c2 {first} ?e3 .\n  ?c2 {rest} ?n4 .\n}} WHERE {{\n  \
                 {{ OPTIONAL {{ <{FOCUS}> <{TYPE}> ?t0 }} }} UNION {{ OPTIONAL {{ <{FOCUS}> <{NS}l> ?v1 . \
                 OPTIONAL {{ ?v1 {rest}* ?c2 . ?c2 {first} ?e3 . ?c2 {rest} ?n4 }} }} }}\n}}"
            )
        );
    }

    #[test]
    fn load_query_non_list_field_unchanged() {
        let q = ok(&spec(vec![f("l", &format!("{NS}l"), lit())]));
        assert!(!q.contains("rdf-syntax-ns#rest") && !q.contains("rdf-syntax-ns#first"), "{q}");
        assert!(q.contains(&format!("<{FOCUS}> <{NS}l> ?v")));
    }

    #[test]
    fn load_query_list_of_references() {
        let q = ok(&spec(vec![lf("r", &format!("{NS}r"), reference())]));
        let (tmpl, wh) = q.split_once("} WHERE {").unwrap();
        assert!(tmpl.contains("rdf-syntax-ns#first") && tmpl.contains("rdf-syntax-ns#rest"), "{q}");
        for part in [tmpl, wh] {
            assert!(part.contains(&format!("?e3 <{TYPE}> ?t")), "{q}");
            assert!(part.contains(&format!("?e3 <{LABEL}> ?l")), "{q}");
        }
    }

    #[test]
    fn load_query_inverse_list_is_plain() {
        let mk = |list: bool| {
            let mut fld = f("i", &format!("{NS}i"), lit());
            fld.path = Path::Predicate { iri: format!("{NS}i"), inverse: true };
            fld.list = list;
            ok(&spec(vec![fld]))
        };
        let a = mk(true);
        assert_eq!(a, mk(false));
        assert!(!a.contains("rdf-syntax-ns#rest") && !a.contains("rdf-syntax-ns#first"), "{a}");
    }

    #[test]
    fn load_query_list_of_nested_and_union() {
        let q = ok(&spec(vec![lf("n", &format!("{NS}n"), nested_spec())]));
        assert!(q.contains(&format!("?e3 <{TYPE}>")) && q.contains(&format!("<{NS}x>")), "{q}");
        ok(&spec(vec![lf("u", &format!("{NS}u"), union(vec![lit(), reference()]))]));
    }

    /// A guarded list element keeps its cell (the chain stays whole); the
    /// guard is on `?e`, never on the blank head.
    #[test]
    fn load_query_list_guard_on_element() {
        let (c, u) = guard_parts();
        let a = access(&c, Some(&u)).unwrap();
        for k in [reference(), nested_spec()] {
            let q = load_query_for(&spec(vec![lf("l", &format!("{NS}l"), k)]), FOCUS, &|_| None, &a).unwrap();
            parses(&q);
            let wh = q.split_once("} WHERE {").unwrap().1;
            assert!(wh.contains("?e3 ?_gp ?_user") && !wh.contains("?v1 ?_gp"), "{q}");
            let cells = optional_body(wh, wh.find("OPTIONAL { ?v1").unwrap());
            let inner_at = cells.find("OPTIONAL").unwrap();
            assert!(!cells[..inner_at].contains("?_gp"), "{cells}");
        }
    }

    #[test]
    fn load_query_deterministic() {
        let s = spec(vec![
            f("a", &format!("{NS}a"), reference()),
            f(
                "n",
                &format!("{NS}n"),
                ValueKind::Nested { spec: Box::new(spec(vec![f("x", &format!("{NS}x"), lit())])) },
            ),
            lf("l", &format!("{NS}l"), reference()),
        ]);
        let q1 = load_query(&s, FOCUS, &|_| None).unwrap();
        assert_eq!(q1, load_query(&s, FOCUS, &|_| None).unwrap());
        let rt: FormSpec = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
        assert_eq!(q1, load_query(&rt, FOCUS, &|_| None).unwrap());
    }

    #[test]
    fn load_query_inverse_path() {
        let mut fld = f("i", &format!("{NS}i"), lit());
        fld.path = Path::Predicate { iri: format!("{NS}i"), inverse: true };
        let q = ok(&spec(vec![fld]));
        assert!(q.contains(&format!("?v1 <{NS}i> <{FOCUS}>")), "{q}");
        assert!(!q.contains(&format!("<{FOCUS}> <{NS}i>")), "{q}");
    }

    /// An inverse reference's values (`?v p focus` subjects) get their type
    /// and label, as forward referenced nodes do.
    #[test]
    fn load_query_inverse_reference_label_and_type() {
        let mut fld = f("e", &format!("{NS}worksFor"), reference());
        fld.path = Path::Predicate { iri: format!("{NS}worksFor"), inverse: true };
        let q = ok(&spec(vec![fld]));
        assert!(q.contains(&format!("?v1 <{NS}worksFor> <{FOCUS}>")), "{q}");
        assert!(q.contains(&format!("?v1 <{}> ?t", rdf::TYPE)), "{q}");
        assert!(q.contains(&format!("?v1 <{}> ?l", rdfs::LABEL)), "{q}");
    }

    fn ok_with(s: &FormSpec, d: DisplayOf<'_>) -> String {
        let q = load_query(s, FOCUS, d).unwrap();
        parses(&q);
        q
    }

    #[test]
    fn load_query_reference_display_predicate() {
        let title = format!("{NS}title");
        let d = |c: &str| (c == format!("{NS}C")).then(|| title.clone());
        let q = ok_with(&spec(vec![f("r", &format!("{NS}r"), reference())]), &d);
        let (tmpl, wh) = q.split_once("} WHERE {").unwrap();
        for part in [tmpl, wh] {
            assert!(part.contains(&format!("<{title}> ?l")), "{q}");
            assert!(part.contains(&format!("<{LABEL}> ?l")), "rdfs:label stays: {q}");
            assert!(part.contains(&format!("<{TYPE}> ?t")), "{q}");
        }
        // no display predicate known: no third branch
        let q0 = ok_with(&spec(vec![f("r", &format!("{NS}r"), reference())]), &|_| None);
        assert!(!q0.contains("title"), "{q0}");
    }

    #[test]
    fn load_query_display_predicate_equal_to_label_not_duplicated() {
        let d = |_: &str| Some(LABEL.to_string());
        let q = ok_with(&spec(vec![f("r", &format!("{NS}r"), reference())]), &d);
        assert_eq!(q.matches(LABEL).count(), 2, "template + WHERE once each: {q}");
    }

    #[test]
    fn load_query_union_dedups_display_predicates() {
        let u = || {
            spec(vec![f(
                "u",
                &format!("{NS}u"),
                ValueKind::union(["A", "B", "C"].iter().map(|c| ValueKind::Reference { class: format!("{NS}{c}") }).collect()),
            )])
        };
        // A and B share a display predicate, C has its own, in arm order.
        let d = |cls: &str| match cls.strip_prefix(NS) {
            Some("A" | "B") => Some(format!("{NS}name")),
            Some("C") => Some(format!("{NS}title")),
            _ => None,
        };
        let q = ok_with(&u(), &d);
        assert_eq!(q.matches(&format!("<{NS}name> ?l")).count(), 2, "once in template, once in WHERE: {q}");
        assert_eq!(q.matches(&format!("<{NS}title> ?l")).count(), 2, "{q}");
        assert!(q.find(&format!("<{NS}name>")).unwrap() < q.find(&format!("<{NS}title>")).unwrap(), "arm order: {q}");
        assert_eq!(q, ok_with(&u(), &d), "deterministic");
    }

    #[test]
    fn load_query_hostile_display_predicate_fails_loudly() {
        let d = |_: &str| Some("http://e/p> } . DROP ALL #".to_string());
        let r = load_query(&spec(vec![f("r", &format!("{NS}r"), reference())]), FOCUS, &d);
        assert!(matches!(r, Err(LoadQueryError::InvalidIri { .. })), "{r:?}");
    }

    #[test]
    fn load_query_nested_two_levels() {
        let q = ok(&chain(2)); // root -n-> -n-> leaf
        let (tmpl, wh) = q.split_once("} WHERE {").unwrap();
        for part in [tmpl, wh] {
            assert!(part.contains(&format!("<{NS}leaf> ?v")), "{q}");
            // focus type + 2 nested node types
            assert_eq!(part.matches(&format!("<{TYPE}> ?t")).count(), 3, "{q}");
        }
    }

    /// String check that every OPTIONAL body holds one field's pattern, so a
    /// missing `b` can't drop `a` (data-level check: `load_query_runs_against_store`).
    #[test]
    fn load_query_optional_missing_keeps_others() {
        let q = ok(&spec(vec![f("a", &format!("{NS}a"), lit()), f("b", &format!("{NS}b"), lit())]));
        let wh = q.split_once("} WHERE {").unwrap().1;
        for chunk in wh.split("OPTIONAL {").skip(1) {
            let body = chunk.split('}').next().unwrap();
            assert!(!(body.contains(&format!("<{NS}a>")) && body.contains(&format!("<{NS}b>"))), "{q}");
        }
        assert!(wh.contains(&format!("OPTIONAL {{ <{FOCUS}> <{NS}b> ?v")), "{q}");
    }

    fn inv(iri: &str) -> Field {
        Field { id: format!("^{iri}"), path: Path::Predicate { iri: iri.into(), inverse: true }, value_kind: reference(), ..Default::default() }
    }

    #[test]
    fn inverse_query_none_without_inverse_field() {
        assert_eq!(inverse_query(&spec(vec![f("a", &format!("{NS}a"), lit())]), FOCUS, None, 10, false), Ok(None));
    }

    #[test]
    fn inverse_query_lists_predicates_and_excludes_graph() {
        let (p, q) = (format!("{NS}worksFor"), format!("{NS}knows"));
        let s = spec(vec![inv(&p), f("a", &format!("{NS}a"), lit()), inv(&q), inv(&p)]);
        let out = inverse_query(&s, FOCUS, Some("http://ex.org/g/inf"), 51, false).unwrap().unwrap();
        parses(&out);
        assert!(out.starts_with("SELECT DISTINCT ?p ?s ?g"), "{out}");
        assert!(out.contains(&format!("VALUES ?p {{ <{p}> <{q}> }}")), "{out}");
        assert!(out.contains(&format!("?s ?p <{FOCUS}>")), "{out}");
        assert!(out.contains("FILTER(?g != <http://ex.org/g/inf>)") && out.ends_with("LIMIT 51"), "{out}");
        assert!(!out.contains(&format!("{NS}a>")), "{out}");
        let no_excl = inverse_query(&s, FOCUS, None, 5, false).unwrap().unwrap();
        parses(&no_excl);
        assert!(!no_excl.contains("?g !="));
    }

    #[test]
    fn inverse_query_rejects_hostile_iri() {
        let s = spec(vec![inv(&format!("{NS}p"))]);
        assert!(inverse_query(&s, "x> } DROP ALL", None, 5, false).is_err());
        assert!(inverse_query(&spec(vec![inv("http://ex.org/p> } DROP")]), FOCUS, None, 5, false).is_err());
        assert!(inverse_query(&s, FOCUS, Some("bad graph"), 5, false).is_err());
    }

    #[test]
    fn graph_pattern_wraps_only_for_deployment() {
        assert_eq!(graph_pattern(false, "?s ?p ?o"), "GRAPH ?g { ?s ?p ?o }");
        assert_eq!(graph_pattern(true, "?s ?p ?o"), "?s ?p ?o");
    }

    #[test]
    fn inverse_query_default_graph_has_no_graph_or_filter() {
        let s = spec(vec![inv(&format!("{NS}p"))]);
        let out = inverse_query(&s, FOCUS, Some("http://ex.org/g/inf"), 5, true).unwrap().unwrap();
        parses(&out);
        assert!(!out.contains("GRAPH") && !out.contains("FILTER(?g"), "{out}");
        assert!(out.contains(&format!("?s ?p <{FOCUS}>")), "{out}");
        assert!(inverse_query(&s, "x> } DROP ALL", None, 5, true).is_err());
        assert!(inverse_query(&s, FOCUS, Some("bad graph"), 5, true).is_err());
        let dep = inverse_query(&s, FOCUS, None, 5, false).unwrap().unwrap();
        assert!(dep.contains("GRAPH ?g {"), "{dep}");
    }

    // ── canSee guard (Step 10 item 1) ──

    use dolfin_ir::access::{access, fixture, AccessContract, AuthContext};

    fn guard_parts() -> (AccessContract, AuthContext) {
        (AccessContract::from_ir(&fixture::ir()), AuthContext::new("urn:user:u1").unwrap())
    }
    fn union(kinds: Vec<ValueKind>) -> ValueKind {
        ValueKind::Union { kinds, exclusive: false, labels: Vec::new() }
    }
    fn nested_spec() -> ValueKind {
        ValueKind::Nested { spec: Box::new(spec(vec![f("x", &format!("{NS}x"), lit())])) }
    }
    /// The body of the `OPTIONAL { … }` starting at `at` in `q`.
    fn optional_body(q: &str, at: usize) -> &str {
        let brace = at + "OPTIONAL ".len();
        let mut depth = 0i32;
        for (i, c) in q[brace..].char_indices() {
            match c {
                '{' => depth += 1,
                '}' => {
                    depth -= 1;
                    if depth == 0 {
                        return &q[brace..brace + i + 1];
                    }
                }
                _ => {}
            }
        }
        panic!("unbalanced: {q}")
    }

    #[test]
    fn load_query_open_is_identical() {
        let c = AccessContract::from_ir(&dolfin_ir::DolfinIR::default());
        let u = AuthContext::new("urn:user:u1").unwrap();
        let a = access(&c, Some(&u)).unwrap();
        for s in [chain(2), spec(vec![f("r", &format!("{NS}r"), reference())]), spec(vec![f("u", &format!("{NS}u"), union(vec![reference(), nested_spec()]))])] {
            assert_eq!(load_query_for(&s, FOCUS, &|_| None, &a).unwrap(), load_query(&s, FOCUS, &|_| None).unwrap());
        }
    }

    #[test]
    fn load_query_restricted_parses_and_guards() {
        let (c, u) = guard_parts();
        let a = access(&c, Some(&u)).unwrap();
        let s = spec(vec![f("n", &format!("{NS}n"), nested_spec()), f("r", &format!("{NS}r"), reference())]);
        let q = load_query_for(&s, FOCUS, &|_| None, &a).unwrap();
        parses(&q);
        let wh = q.split_once("} WHERE {").unwrap().1;
        assert!(q.contains("VALUES ?_user { <urn:user:u1> }"), "{q}");
        // Focus guard at the top level (after the outer union).
        let focus_guard = wh.find(&format!("<{FOCUS}> a ?_gt")).expect(&q);
        assert!(focus_guard > wh.rfind("OPTIONAL").unwrap(), "{q}");
        // Nested node guard inside its field's OPTIONAL, with the link.
        let n = optional_body(wh, wh.find(&format!("OPTIONAL {{ <{FOCUS}> <{NS}n> ?v")).unwrap());
        assert!(n.contains("?v1 ?_gp ?_user"), "{n}");
        // Reference: the link is outside the guarded OPTIONAL holding type and label.
        let link = optional_body(wh, wh.find(&format!("OPTIONAL {{ <{FOCUS}> <{NS}r> ?v")).unwrap());
        let inner_at = link.find("OPTIONAL").unwrap();
        assert!(!link[..inner_at].contains("?_gp"), "{link}");
        let fetch = optional_body(link, inner_at);
        let v = link.split_whitespace().nth(3).unwrap();
        assert!(fetch.contains(&format!("{v} <{TYPE}>")) && fetch.contains(&format!("{v} <{LABEL}>")), "{fetch}");
        assert!(fetch.trim_end_matches(['}', ' ']).ends_with(&format!("{v} ?_gp ?_user")), "guard ends the group: {fetch}");
    }

    #[test]
    fn load_query_union_guards_nested_arm_only() {
        let (c, u) = guard_parts();
        let a = access(&c, Some(&u)).unwrap();
        let s = spec(vec![f("u", &format!("{NS}u"), union(vec![reference(), nested_spec()]))]);
        let q = load_query_for(&s, FOCUS, &|_| None, &a).unwrap();
        parses(&q);
        let wh = q.split_once("} WHERE {").unwrap().1;
        let field = optional_body(wh, wh.find(&format!("OPTIONAL {{ <{FOCUS}> <{NS}u> ?v1")).unwrap());
        // The link is unguarded; the arms (reference and nested) sit in one guarded OPTIONAL.
        let inner_at = field.find("OPTIONAL").unwrap();
        assert!(!field[..inner_at].contains("?_gp"), "{field}");
        let arms = optional_body(field, inner_at);
        assert!(arms.contains(&format!("?v1 <{NS}x>")) && arms.contains(&format!("?v1 <{LABEL}>")), "{arms}");
        assert!(arms.contains("?v1 ?_gp ?_user"), "{arms}");
    }
}
