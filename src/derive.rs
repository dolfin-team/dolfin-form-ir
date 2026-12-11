//! SHACL → [`FormSpec`] deriver (plan §Step 2, decision 2.1). One node shape
//! in, one `FormSpec` out ([`derive_form`]): property shapes on one path are
//! merged; no target resolution.
//!
//! [`derive_for_class`]: every active node shape targeting a class
//! (`sh:targetClass` or implicit class target) or any `rdfs:subClassOf`
//! ancestor of it, with node-level `sh:node` / `sh:and` members flattened in,
//! fields merged by path across those shapes ([`merge_fields`]). Field order
//! is per origin block (own shapes first, then ancestors nearest first, each
//! block by `sh:order` then id); a merged field sits at its first
//! contribution, and `Field.origin_shape` / `origin_class` say which.
//!
//! [`derive_form_for_types`] (decision 2.4): a node with several classes gets
//! the union of every class's shapes, each shape once (first class wins),
//! merged across shapes by path, conflicts returned beside the spec. Groups:
//! one class section per input class in input order, then the
//! `sh:PropertyGroup`s (`Field.property_group`); fields class-major. The
//! section label is the class label; the form title is the first class's
//! [`derive_for_class`] title.
//!
//! Reads the shapes graph directly with oxrdf accessors; it does not load a
//! `shacl::ShapesGraph` (that parses SPARQL and rules, which a form does not
//! need and which would fail on unrelated invalid shapes).
//!
//! - One [`Field`] per active `sh:property` with a `sh:path`. Only predicate
//!   paths, single inverse steps `[ sh:inversePath p ]` (`Path::Predicate {
//!   inverse: true }`; editable only for a reference value kind, else
//!   read-only with an `sh:inversePath` entry), plus Raft's `list of T` idiom
//!   (below). Any other path (sequence, alternative, `*`, `+`, `?`, nested
//!   `^`) is view only (decision 7.4): a read-only field with a
//!   `ReadOnlyField` entry, `Field.id` its SPARQL form, no intermediate node
//!   inferred ([`ir_path`]). The read route for edit/view modes is the later
//!   read-model todo. `Field.id` of a step is [`Path::key`], so `p` and `^p`
//!   are two fields.
//! - Merge ([`merge_fields`], decision 1.3): property shapes on one path give
//!   one field. Contributors sorted by `sh:order` (none last, tie by shape id);
//!   `min_count` max, `max_count` min of the present ones; constraints unioned;
//!   kind, labels (per language), group and DASH hints from the first
//!   contributor that has them; severity the strictest. `Field.shapes` lists
//!   the contributors: IRI, or `_:{path}[k]` for blank shapes.
//! - Field order: numeric `sh:order` (minimum over contributors), then field
//!   id; unordered fields last, by field id. A `Graph` has no input order, so
//!   the field id is the deterministic tie-break. `Field.order` is the rank
//!   after merging.
//! - Groups: ranked by their `sh:order`, then by first use.
//! - Value kind, first match wins: `sh:in` (on the shape, or on the node
//!   shape targeting its single `sh:class`: a closed concept, README 6a5) →
//!   enum, `sh:datatype` → literal, `sh:class` → reference, a blank `sh:node`
//!   holding only `sh:sparql` (Raft's quantity check, `check_node`) →
//!   unspecified plus an `other` `sparql` constraint `{"message":…}` (README
//!   6a4/6c), `sh:node` → nested, `sh:or` / `sh:xone` → union
//!   (`sh:or` wins if both; a non-exclusive union inside `sh:or` is flattened,
//!   a nested union inside `sh:xone` is not, since xone is not associative;
//!   one member collapses to its kind; an unsupported member degrades the
//!   field: `Unspecified`, read-only + `ReadOnlyField`, decision 2.3, so
//!   Raft's `string or Length` is read-only),
//!   `sh:nodeKind sh:IRI`/`sh:BlankNodeOrIRI` → reference with no class,
//!   otherwise unspecified. Constraints are read independently of the kind;
//!   `sparql` is the only `other` constraint the deriver emits.
//! - Raft `list of T` (`sh:node [ sh:property [ sh:path ( [sh:zeroOrMorePath
//!   rdf:rest] rdf:first ) ; T ] ]`): the field keeps its predicate, takes the
//!   kind and constraints of `T`, is multi-valued, and is marked `list` (the
//!   stored value is an `rdf:List`; `load_query` fetches its cells). The form
//!   value is a plain multi-value: list order is lost there, not in the IR.
//! - `sh:defaultValue` → `Field.default_value` (all objects, sorted; blank
//!   nodes skipped; first contributor wins on merge; a `list of T` takes the
//!   outer shape's, else `T`'s).
//! - DASH hints are kept raw (`widget`, `viewer`, `single_line`, `composite`;
//!   `dash:readOnly` → [`Editability::ReadOnly`]); no widget is chosen here.
//!   Table hints (DASH gaps, [`crate::ui_gap`]): `ui:tableOrder` on a property
//!   shape → `Field.table_order` (first contributor wins on merge);
//!   `ui:titleField` on a node shape → `FormSpec.display_property` (first shape
//!   in visit order, deactivated shapes ignored).
//! - A shape that reaches itself through `sh:node` / `sh:or` / `sh:xone`: an owned nested
//!   form would be infinite, so the field closing the cycle gets
//!   `ValueKind::Unspecified`, is read-only, and has a report entry. Use
//!   `sh:class` for a self-referencing type.
//! - Capability report ([`FormSpec::capabilities`], decision 2.3): every
//!   construct the form does not render is one entry `(construct, shape,
//!   path, treatment)`; the table is `capability::treatment`. Property level
//!   (`sh:path`): `ReadOnlyField` (the field is read-only) or `ValidatedOnly`
//!   (stays editable); node level: `FormLevelCheck`, except node-level
//!   `sh:node` / `sh:and` on a class-path root whose members `class_shapes`
//!   merged (Raft's `sub`): no entry; `sh:sparql`, `sh:rule`,
//!   `sh:target`, also on shapes reached through `sh:node` etc.:
//!   `ServerValidatedOnly`. `path` is the path from the root form (nested
//!   shapes report into the top-level report). Sorted by (path, construct,
//!   shape), one entry per key (the strictest treatment wins);
//!   [`FormSpec::server_validated_only`] is set before the dedup.
//!   `shape` is the contributing node shape (merged fields: each contributor
//!   reports itself). Unknown `sh:` terms and SPARQL-based custom constraint
//!   components are reported too (`capability`). Deactivated shapes report
//!   nothing.
//! - Labels (plan decision 3.5): `skos:prefLabel` (shape node merged over the
//!   path / target-class IRI, shape wins per language), then `sh:name` (node
//!   shape: then `rdfs:label`), then the local name. Every language is kept;
//!   the language is chosen at render time with [`crate::pick_label`].
//! - Node-level `sh:or` / `sh:xone` whose members are all node shapes with
//!   `sh:property` (a blank member, or a lone `[ sh:node X ]`) →
//!   [`FormSpec::variants`] ([`node_variants`]): one variant per member, its
//!   fields derived as a node shape at the same focus, each tightened against
//!   the same-id common fields (conflicts reported). Label: the member's
//!   `skos:prefLabel` / `sh:name` / `rdfs:label`, then the `sh:node`
//!   target's, then the class label of its `sh:class` (or the `sh:node`
//!   target's local name), then "Option N". Degrades to common fields only
//!   with the `FormLevelCheck` entry kept (decision 2.3) when: members are
//!   class / datatype / nodeKind tests, members are mixed, a member has its
//!   own `sh:or` / `sh:xone`, the node has several lists, or a member reaches
//!   the shape itself (cycle). A second shape of one form with variants keeps
//!   its entry and is dropped (the first wins).
//!
//! - Qualified slots (`slots`): `sh:qualifiedValueShape` with every sibling
//!   `sh:qualifiedValueShapesDisjoint true` → `Field.slots` (one per
//!   qualified shape, then "other" for the remainder), its report entry
//!   dropped; else validation only, the entry carrying a
//!   [`crate::CapabilityReason`]. Qualified counts never enter the merged
//!   counts or constraints. Slot minimums over the field `maxCount` are a
//!   `QualifiedMinOverMax` conflict.
//! - Conflicts ([`crate::conflict`]): an unsatisfiable merge (disjoint
//!   `sh:in`, minCount > maxCount, incompatible `sh:datatype`, `sh:hasValue`
//!   outside `sh:in` or beyond maxCount ≤ 1) is reported alongside the IR
//!   ([`derive_form_checked`], [`merge_conflicts_turtle`]) and the field is
//!   marked `unsatisfiable`; `sh:sparql` property shapes are skipped.
//! - `sh:hasValue`: exactly one distinct value on the merged path
//!   ([`FormSpec::fixed_value`], IRI or literal, language tag kept) →
//!   `ReadOnly`, no report entry (the form renders it). Two different values
//!   are a value set: editable, `ValidatedOnly`. `sh:not [ sh:hasValue ]` is
//!   never read as a value. Raft's `owl:hasValue` (`C ⇒ p ∋ X`) is an
//!   `sh:rule` (`sh:order 0`), an inferred value, not a fixed one.
//!
//! All recursion is bounded ([`MAX_NESTING`], [`MAX_NODES`],
//! [`MAX_PATH_NODES`]): the input is user-written Turtle, and a stack
//! overflow aborts the server.

use std::cmp::Ordering;

use crate::BLANK_PREFIX;
use std::collections::{BTreeMap, BTreeSet, VecDeque};

use oxrdf::vocab::{rdf, rdfs};
use oxrdf::{Graph, NamedNode, NamedNodeRef, NamedOrBlankNodeRef, TermRef, TripleRef};
use rdfs_hierarchy::SubsumptionIndex;
use dolfin_ir::{IrCrossField, IrCrossKind};
use shacl::{PathLimits, vocab as sh};

mod capability;
pub use capability::is_unknown_term;
mod slots;

use crate::conflict::{self, MergeConflict, ValueKindOf};
use crate::{
    Capability, Constraint, Editability, EnumMember, Field, FormSpec, Group, LangMap, Path,
    Severity, Term, Treatment, ValueKind, Variant, VariantMode, VariantSet, dash, local_name,
    pick_label, skos, ui_gap, untagged, xsd,
};

pub use crate::MAX_NESTING;
/// Max node shapes derived per call. A diamond inlines one copy per route
/// (`Nested` owns its spec), so the cost is exponential without it.
pub const MAX_NODES: usize = 10_000;
/// Max blank nodes visited while parsing one property path.
pub const MAX_PATH_NODES: usize = 256;
/// Fallback variant label: `"{VARIANT_LABEL_PREFIX} {n}"`, `n` from 1.
const VARIANT_LABEL_PREFIX: &str = "Option";

#[derive(Debug, thiserror::Error)]
pub enum DeriveError {
    #[error("shape {0} not found")]
    ShapeNotFound(String),
    #[error("{0} is not a node shape")]
    NotNodeShape(String),
    #[error("malformed RDF list {node}: {reason}")]
    MalformedList { node: String, reason: String },
    /// A shape reaches itself through `sh:node` / `sh:or` (chain starts and
    /// ends with the same shape). Internal signal: caught by the field that
    /// closes the cycle (read-only + report entry); never returned.
    #[error("shape cycle: {}", .0.join(" -> "))]
    Cycle(Vec<String>),
    /// A `sh:or` / `sh:xone` with a member the form cannot build (decision 2.3).
    /// Internal signal like `Cycle`: caught by `degrade` in `field_body`
    /// (field read-only + report entry); never returned from `derive_*`.
    #[doc(hidden)]
    #[error("unsupported sh:or / sh:xone member")]
    UnsupportedUnion,
    /// Nesting deeper than [`MAX_NESTING`], more than [`MAX_NODES`] shapes,
    /// or a property path beyond [`MAX_NESTING`] / [`MAX_PATH_NODES`].
    #[error("shape or path nesting too deep or too large at {0}")]
    TooDeep(String),
    /// Bad value: non-numeric count, non-IRI `sh:class`, ...
    #[error("invalid {predicate} on {node}: {reason}")]
    Invalid {
        node: String,
        predicate: String,
        reason: String,
    },
    /// Turtle parse error, or a malformed (not merely unsupported) path.
    #[error(transparent)]
    Shacl(#[from] shacl::ShaclError),
}

type R<T> = Result<T, DeriveError>;

struct Ctx<'g> {
    g: &'g Graph,
    /// Shapes being derived (cycle guard; a stack, so diamonds are legal).
    stack: Vec<String>,
    nodes: usize,
    /// Path from the root form to the field being derived.
    prefix: Vec<shacl::Path>,
    /// Capability report, in derivation order ([`Ctx::take_report`] sorts it).
    caps: Vec<Capability>,
    /// SPARQL-based custom constraint components (`capability::custom_params`).
    custom: Vec<(NamedNode, NamedNode)>,
    /// Unsatisfiable merges found so far.
    conflicts: Vec<MergeConflict>,
    /// Roots whose node-level `sh:node` / `sh:and` members `class_shapes` merged
    /// into the form. Empty on the single-shape path.
    flattened: BTreeSet<String>,
}

impl<'g> Ctx<'g> {
    fn new(g: &'g Graph, flattened: BTreeSet<String>) -> Self {
        Ctx {
            g,
            stack: Vec::new(),
            nodes: 0,
            prefix: Vec::new(),
            caps: Vec::new(),
            custom: capability::custom_params(g),
            conflicts: Vec::new(),
            flattened,
        }
    }

    /// The report sorted by (path, construct, shape), one entry per key (the
    /// smallest, i.e. strictest, treatment), and whether any entry was
    /// `ServerValidatedOnly` before the dedup (so a stricter twin cannot hide
    /// it): `(spec.capabilities, spec.server_validated_only)`.
    fn take_report(&mut self) -> (Vec<Capability>, bool) {
        let mut caps = std::mem::take(&mut self.caps);
        let any_sparql = caps.iter().any(|c| c.treatment == Treatment::ServerValidatedOnly);
        caps.sort_by(|a, b| {
            (&a.path, &a.construct, &a.shape, a.treatment).cmp(&(&b.path, &b.construct, &b.shape, b.treatment))
        });
        caps.dedup_by(|b, a| (&a.path, &a.construct, &a.shape) == (&b.path, &b.construct, &b.shape));
        (caps, any_sparql)
    }
}

/// Derive the form of `node_shape`. Takes `NamedNodeRef` by value (it is `Copy`).
pub fn derive_form(shapes: &Graph, node_shape: NamedNodeRef<'_>) -> R<FormSpec> {
    derive_form_checked(shapes, node_shape).map(|(s, _)| s)
}

/// [`derive_form`], plus the unsatisfiable merges found on the way (nested
/// shapes included), sorted and deduped (a `sh:node` diamond inlines a shape
/// once per route).
pub fn derive_form_checked(
    shapes: &Graph,
    node_shape: NamedNodeRef<'_>,
) -> R<(FormSpec, Vec<MergeConflict>)> {
    if shapes.triples_for_subject(node_shape).next().is_none() {
        return Err(DeriveError::ShapeNotFound(node_shape.as_str().to_owned()));
    }
    let mut ctx = Ctx::new(shapes, BTreeSet::new());
    let mut spec = node_spec(&mut ctx, node_shape.into(), true)?;
    (spec.capabilities, spec.server_validated_only) = ctx.take_report();
    fix_values(&mut spec);
    let mut c = ctx.conflicts;
    c.sort();
    c.dedup();
    Ok((spec, c))
}

/// Predicates whose SHACL is Raft's `string` pair ([`is_text_pair`]): on the
/// property shape itself, or on a member shape of its `sh:node` (`list of
/// string`: irukame puts the member constraints under `sh:node [ sh:property
/// [ sh:path ( [sh:zeroOrMorePath rdf:rest] rdf:first ) ; … ] ]`). The write
/// gate's `rdf:langString` allow-list; the deriver still reads the pair as a
/// plain `xsd:string` field.
// ponytail: a pair nested in a union member (`string or int`) has no sh:path
// and is not collected, so that host keeps refusing tags. A Turtle-source shape
// on the same predicate with its own `sh:datatype xsd:string` is still
// collected (SHACL then refuses the tag); skip such predicates if it bites.
pub fn text_pair_predicates(turtle: &str) -> R<BTreeSet<String>> {
    let g = shacl::parse_turtle(turtle)?;
    let mut out = BTreeSet::new();
    for t in g.triples_for_predicate(sh::PATH) {
        let (s, TermRef::NamedNode(p)) = (t.subject, t.object) else { continue };
        let members = g
            .objects_for_subject_predicate(s, sh::NODE)
            .filter_map(subject)
            .flat_map(|n| g.objects_for_subject_predicate(n, sh::PROPERTY).filter_map(subject));
        for m in std::iter::once(s).chain(members) {
            if is_text_pair(&g, m)? {
                out.insert(p.as_str().to_owned());
                break;
            }
        }
    }
    Ok(out)
}

/// Parse `turtle` and report the unsatisfiable merges of every active named
/// node shape, sorted and deduped. Turtle in, so callers need no oxrdf.
pub fn merge_conflicts_turtle(turtle: &str) -> R<Vec<MergeConflict>> {
    let g = shacl::parse_turtle(turtle)?;
    // ponytail: only typed `sh:NodeShape`s; an untyped targeted source shape with its own
    // non-Raft IRI is merged at deploy but not conflict-checked. Add `sh::TARGETS` subjects if that matters.
    let mut shapes: Vec<NamedNodeRef<'_>> = g
        .subjects_for_predicate_object(rdf::TYPE, sh::NODE_SHAPE)
        .filter_map(|s| match s {
            NamedOrBlankNodeRef::NamedNode(n) => Some(n),
            _ => None,
        })
        .filter(|n| shacl::is_active_node_shape(&g, (*n).into()))
        .collect();
    shapes.sort();
    shapes.dedup();
    let mut out = Vec::new();
    for s in shapes {
        // ponytail: a shape that does not derive gives no conflicts; report
        // its DeriveError if that hides real ones.
        if let Ok((_, c)) = derive_form_checked(&g, s) {
            out.extend(c);
        }
    }
    out.sort();
    out.dedup();
    Ok(out)
}

/// Parse `turtle` and derive the form of `shape_iri`.
pub fn derive_form_turtle(turtle: &str, shape_iri: &str) -> R<FormSpec> {
    let g = shacl::parse_turtle(turtle)?;
    derive_form(&g, parse_iri(shape_iri, "shape iri")?)
}

/// Combined form of `class` ([`derive_for_class_in`]). Builds the
/// `rdfs:subClassOf` index of `shapes` per call: use [`subclass_index`] and
/// [`derive_for_class_in`] when deriving many classes.
pub fn derive_for_class(shapes: &Graph, class: NamedNodeRef<'_>) -> R<Option<FormSpec>> {
    derive_for_class_in(shapes, &subclass_index(shapes), class)
}

/// Target class → shapes ([`shacl::class_target_index`]), for [`derive_for_class_with`].
pub type ClassTargets = std::collections::HashMap<oxrdf::Term, Vec<oxrdf::Term>>;

/// `rdfs:subClassOf` index of `g` (IRI → IRI edges only), for
/// [`derive_for_class_in`]. Build once per shapes/ontology graph. Sees only
/// the edges in `g`: a caller whose `rdfs:subClassOf` triples live in another
/// graph builds the index from that graph. Blank parents (OWL restrictions)
/// are skipped, so a class reached only through one is not expanded.
// ponytail: third copy of this loop (shacl/validate.rs, mekarui recognize);
// add `SubsumptionIndex::from_subclass_of` if a fourth appears.
pub fn subclass_index(g: &Graph) -> SubsumptionIndex {
    let mut idx = SubsumptionIndex::new("subClassOf");
    for t in g.triples_for_predicate(rdfs::SUB_CLASS_OF) {
        if let (NamedOrBlankNodeRef::NamedNode(c), TermRef::NamedNode(p)) = (t.subject, t.object) {
            idx.add_direct(c.into(), p.into());
        }
    }
    idx.rebuild();
    idx
}

/// Classes a node can have together (decision 2.4, build time): per class
/// with two or more direct `rdfs:subClassOf` parents (IRIs), each unordered
/// pair of them, as `(class, p, q)` with `p < q`, sorted. A class without
/// `rdfs:subClassOf` in `g` gives nothing.
pub fn co_occurring_class_pairs(g: &Graph) -> Vec<(String, String, String)> {
    let mut parents: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for t in g.triples_for_predicate(rdfs::SUB_CLASS_OF) {
        if let (NamedOrBlankNodeRef::NamedNode(c), TermRef::NamedNode(p)) = (t.subject, t.object) {
            parents.entry(c.as_str()).or_default().insert(p.as_str());
        }
    }
    let mut out = Vec::new();
    for (c, ps) in &parents {
        for (i, p) in ps.iter().enumerate() {
            out.extend(ps.iter().skip(i + 1).map(|q| (c.to_string(), p.to_string(), q.to_string())));
        }
    }
    out
}

/// `class`, then its ancestors nearest first (BFS over direct parents, each
/// distance level sorted by IRI). Each class once: cycles end, and `class`
/// never comes back as its own ancestor.
fn lineage(idx: &SubsumptionIndex, class: NamedNodeRef<'_>) -> Vec<NamedNode> {
    let me = class.into_owned();
    // None: no parents (or only a skipped self-loop).
    if idx.ancestors(&me.clone().into()).is_none() {
        return vec![me];
    }
    // Seeded with `class`: in A ⊑ B ⊑ A, ancestors(A) contains A.
    let mut seen = BTreeSet::from([me.clone()]);
    let mut out = vec![me];
    let mut from = 0;
    while from < out.len() {
        let mut next: Vec<NamedNode> = out[from..]
            .iter()
            .flat_map(|c| idx.direct_parents(&c.clone().into()).into_iter().flatten())
            .filter_map(|p| match p {
                oxrdf::Term::NamedNode(n) => Some(n.clone()),
                _ => None,
            })
            .filter(|n| seen.insert(n.clone()))
            .collect();
        // Bare IRI, not hash order (and not `<iri>`, which orders differently).
        next.sort_by(|a, b| a.as_str().cmp(b.as_str()));
        from = out.len();
        out.extend(next);
    }
    out
}

/// Combined form of every active node shape that targets `class` or one of
/// its `rdfs:subClassOf` ancestors in `idx` (`sh:targetClass` or an implicit
/// class target, via [`shacl::class_target_shapes`]), with the fields of
/// node-level `sh:node` and `sh:and` members flattened in. One `FormSpec` per
/// class (golden README §1), not one per shape. `None`: no shape targets
/// `class` or an ancestor. Expansion is upward only: a shape on a subclass
/// never applies to its superclass.
///
/// Lineage: `class`, then ancestors by distance, ties by IRI. Origin class of
/// a shape: the nearest lineage class that targets it; otherwise the nearest
/// origin whose composition closure reaches it (composed shapes inherit their
/// composer's class). So Raft's `EmployeeShape sh:node PersonShape` leaves
/// `PersonShape` in Person's group. Each shape is visited once, so cycles
/// (shapes or classes) end.
///
/// Order: per origin in lineage order, target shapes sorted by id, then
/// composed shapes breadth-first (`sh:node` by id, then `sh:and` in list
/// order). Fields merged by path across all those shapes; a field sits in the
/// block of its first contribution (README §4) and gets that contribution's
/// `origin_shape` and `origin_class`. `Field.shapes` lists every contributor.
/// `shapes` lists the named shapes in that order. Title: label of the first
/// own target shape as [`derive_form`] resolves it; with no own shape, the
/// class label. Inactive or property-shape members are skipped. A
/// property-level `sh:node` stays a nested subform.
///
/// Same merge as [`derive_form_for_types`], minus class sections and
/// `origin_classes`. Merge conflicts mark `Field.unsatisfiable` and never fail
/// the call (they are not returned; use [`derive_form_for_types`] or
/// [`merge_conflicts_turtle`]).
pub fn derive_for_class_in(
    shapes: &Graph,
    idx: &SubsumptionIndex,
    class: NamedNodeRef<'_>,
) -> R<Option<FormSpec>> {
    derive_for_class_with(shapes, idx, &shacl::class_target_index(shapes)?, class)
}

/// [`derive_for_class_in`] with the graph's [`shacl::class_target_index`]
/// built once by the caller: deriving every class of a big project scanned
/// the shapes once per lineage class otherwise (35 s on CCO, QA 1760 item 5).
pub fn derive_for_class_with(
    shapes: &Graph,
    idx: &SubsumptionIndex,
    targets: &ClassTargets,
    class: NamedNodeRef<'_>,
) -> R<Option<FormSpec>> {
    let (visit, flattened) = class_shapes(shapes, idx, targets, class)?;
    let Some((first, origin)) = visit.first() else {
        return Ok(None);
    };
    let own = (origin.as_ref() == class).then_some(first.as_ref());
    let mut spec = FormSpec {
        target_class: class.as_str().to_owned(),
        label: class_title(shapes, class, own),
        ..Default::default()
    };
    spec.title = pick_label(&spec.label, "").to_owned();
    let mut ctx = Ctx::new(shapes, flattened);
    let m = merge_shapes(&mut ctx, visit.iter().map(|(s, c)| (s.as_ref(), c.as_ref())))?;
    (spec.shapes, spec.fields, spec.variants) = (m.shapes, m.fields, m.variants);
    spec.display_property = m.display_property;
    // m.conflicts dropped: Field.unsatisfiable marks them, and a conflict never
    // fails derivation (derive_form_for_types / merge_conflicts_turtle report them).
    rank(shapes, &mut spec)?;
    (spec.capabilities, spec.server_validated_only) = ctx.take_report();
    fix_values(&mut spec);
    Ok(Some(spec))
}

/// Fixed fields ([`FormSpec::fixed_value`], plan Step 8 `sh:hasValue`):
/// `editable = ReadOnly` (only ever set, so `dash:readOnly` is kept), and
/// their `sh:hasValue` report entry dropped since the form renders the value.
/// Nested specs (and nested union members) are walked, their entries matched
/// on the path from the root. Runs after `take_report`.
// ponytail: an `sh:or` member's own `sh:hasValue` on a fixed field loses its
// entry too; the gate still checks it. A nested field on a non-predicate path
// keeps one harmless extra entry (its rebuilt path does not match).
fn fix_values(spec: &mut FormSpec) {
    let mut caps = std::mem::take(&mut spec.capabilities);
    fix_level(spec, &mut Vec::new(), &mut caps);
    spec.capabilities = caps;
}

fn fix_level(spec: &mut FormSpec, prefix: &mut Vec<shacl::Path>, caps: &mut Vec<Capability>) {
    let fixed: BTreeSet<String> =
        spec.fields.iter().filter(|f| spec.fixed_value(&f.id).is_some()).map(|f| f.id.clone()).collect();
    let has_value = capability::curie(sh::HAS_VALUE);
    for f in &mut spec.fields {
        let step = match &f.path {
            Path::Predicate { iri, inverse } => NamedNode::new(iri.as_str()).ok().map(|n| {
                let p = shacl::Path::Predicate(n);
                if *inverse { shacl::Path::Inverse(Box::new(p)) } else { p }
            }),
            Path::Sequence { .. } => None,
        };
        let Some(step) = step else { continue };
        prefix.push(step);
        if fixed.contains(&f.id) {
            f.editable = Editability::ReadOnly;
            let at = capability::path_str(prefix);
            caps.retain(|c| !(c.construct == has_value && c.path == at));
        }
        match &mut f.value_kind {
            ValueKind::Nested { spec } => fix_level(spec, prefix, caps),
            ValueKind::Union { kinds, .. } => {
                for k in kinds {
                    if let ValueKind::Nested { spec } = k {
                        fix_level(spec, prefix, caps);
                    }
                }
            }
            _ => {}
        }
        prefix.pop();
    }
}

/// Parse `turtle` and derive the combined form of `class_iri` ([`derive_for_class`]).
pub fn derive_for_class_turtle(turtle: &str, class_iri: &str) -> R<Option<FormSpec>> {
    let g = shacl::parse_turtle(turtle)?;
    derive_for_class(&g, parse_iri(class_iri, "class iri")?)
}

/// Shapes of `class` in [`derive_for_class_in`] visit order, each with its
/// origin class (a lineage member). Empty: no shape targets `class` or an
/// ancestor. Owned: the roots come from `class_target_shapes` terms.
/// Also returns the roots whose `sh:node` / `sh:and` members were all merged
/// into the visit.
fn class_shapes(
    g: &Graph,
    idx: &SubsumptionIndex,
    targets: &ClassTargets,
    class: NamedNodeRef<'_>,
) -> R<(Vec<(oxrdf::NamedOrBlankNode, NamedNode)>, BTreeSet<String>)> {
    let classes = lineage(idx, class);
    // Targets first across the whole lineage: a shape some lineage class
    // targets keeps that class, even if a nearer shape composes it.
    let none = Vec::new();
    let ids: Vec<&Vec<oxrdf::Term>> =
        classes.iter().map(|c| targets.get(&oxrdf::Term::from(c.clone())).unwrap_or(&none)).collect();
    let mut seen: BTreeSet<String> = BTreeSet::new();
    let mut roots = Vec::with_capacity(classes.len());
    for ids in &ids {
        let mut rs: Vec<_> = ids.iter().filter_map(|t| subject(t.as_ref())).collect();
        rs.sort_by_key(|s| node_id(*s));
        rs.retain(|s| seen.insert(node_id(*s)));
        roots.push(rs);
    }
    let mut out = Vec::new();
    let mut flattened = BTreeSet::new();
    // One closure per origin, in lineage order, `seen` shared: a composed
    // shape reachable from several origins lands at the nearest.
    for (c, rs) in classes.into_iter().zip(roots) {
        let mut queue: VecDeque<_> = rs.into_iter().collect();
        while let Some(s) = queue.pop_front() {
            let mut merged = true;
            for m in composed(g, s)? {
                // ponytail: members with sh:path (property shapes) are skipped, not
                // turned into fields; error here if the silent loss bites.
                if shacl::is_active_node_shape(g, m) {
                    // An already-seen member is in the visit elsewhere: merged too.
                    if seen.insert(node_id(m)) {
                        queue.push_back(m);
                    }
                } else {
                    merged = false;
                }
            }
            if merged {
                flattened.insert(node_id(s));
            }
            out.push((s.into_owned(), c.clone()));
        }
    }
    Ok((out, flattened))
}

/// Form title of `class`: the label of its first own target shape `own`;
/// with none, the class label (an ancestor shape's `sh:name` must not title it).
fn class_title(g: &Graph, class: NamedNodeRef<'_>, own: Option<NamedOrBlankNodeRef<'_>>) -> LangMap {
    match own {
        Some(s) => resolve_label(g, s, Some(class), &[sh::NAME, rdfs::LABEL], label_local(class.as_str())),
        None => class_label(g, class),
    }
}

/// The one class label rule: `skos:prefLabel`, then `rdfs:label`, then the local name.
fn class_label(g: &Graph, class: NamedNodeRef<'_>) -> LangMap {
    resolve_label(g, class.into(), Some(class), &[rdfs::LABEL], label_local(class.as_str()))
}

/// Form of a node with several `rdf:type`s (plan decision 2.4): the union of
/// the shapes of every class in `classes`, each class resolved as in
/// [`derive_for_class`] (targets, ancestors, `sh:node` / `sh:and`).
///
/// - `classes` is deduplicated (first occurrence kept); empty gives
///   `FormSpec::default()`. `target_classes` lists them, `target_class` is
///   the first; title as [`derive_for_class`] for the first class that has a
///   shape, else the first class label.
/// - A shape reached through several classes (shared target, common
///   ancestor, `sh:node`, `sh:and`) contributes once, to the first class.
/// - Property shapes on one path merge into one field across all classes
///   ([`merge_fields`]). `origin_classes`: every class contributing to it, in
///   input order; `origin_shape` / `origin_class`: its first contribution.
/// - Groups: one class section ([`Group::class_section`]) per class that owns
///   a field, in input order, labelled by the class label (`skos:prefLabel`,
///   `rdfs:label`, local name), then the `sh:PropertyGroup`s. A field's
///   `group` is its first origin class; its `sh:group` is in `property_group`.
/// - Field order: class-major (first contribution), then within a class own
///   shapes before ancestors, then `sh:order`, then path IRI.
/// - Conflicts ([`crate::conflict`]) of the merged fields, nested shapes
///   included, sorted and deduped; `node_shape` is the field's first
///   contributing node shape. A conflict never fails the call.
pub fn derive_form_for_types(
    shapes: &Graph,
    classes: &[NamedNodeRef<'_>],
) -> R<(FormSpec, Vec<MergeConflict>)> {
    let mut cs: Vec<NamedNodeRef<'_>> = Vec::with_capacity(classes.len());
    for c in classes {
        if !cs.contains(c) {
            cs.push(*c);
        }
    }
    let Some(&first_class) = cs.first() else {
        return Ok((FormSpec::default(), Vec::new()));
    };
    let idx = subclass_index(shapes);
    let targets = shacl::class_target_index(shapes)?;
    // (shape, origin class, contributing class indexes): one entry per shape.
    let mut visit: Vec<(oxrdf::NamedOrBlankNode, NamedNode, Vec<usize>)> = Vec::new();
    let mut at: BTreeMap<String, usize> = BTreeMap::new();
    let mut title = None;
    let mut flattened = BTreeSet::new();
    for (ci, c) in cs.iter().enumerate() {
        let (v, fl) = class_shapes(shapes, &idx, &targets, *c)?;
        flattened.extend(fl);
        if title.is_none()
            && let Some((s, origin)) = v.first()
        {
            let own = (origin.as_ref() == *c).then_some(s.as_ref());
            title = Some(class_title(shapes, *c, own));
        }
        for (s, origin) in v {
            match at.get(&node_id(s.as_ref())) {
                Some(&i) => visit[i].2.push(ci),
                None => {
                    at.insert(node_id(s.as_ref()), visit.len());
                    visit.push((s, origin, vec![ci]));
                }
            }
        }
    }
    let mut spec = FormSpec {
        target_class: first_class.as_str().to_owned(),
        target_classes: cs.iter().map(|c| c.as_str().to_owned()).collect(),
        label: title.unwrap_or_else(|| class_label(shapes, first_class)),
        ..Default::default()
    };
    spec.title = pick_label(&spec.label, "").to_owned();

    let mut ctx = Ctx::new(shapes, flattened);
    let m = merge_shapes(&mut ctx, visit.iter().map(|(s, o, _)| (s.as_ref(), o.as_ref())))?;
    (spec.shapes, spec.fields, spec.variants) = (m.shapes, m.fields, m.variants);
    spec.display_property = m.display_property;
    for f in &mut spec.fields {
        // Visit indexes back to class indexes; the set keeps input order.
        let cis: BTreeSet<usize> =
            m.by.get(&f.id).into_iter().flatten().flat_map(|&i| visit[i].2.iter().copied()).collect();
        f.origin_classes = cis.into_iter().map(|ci| cs[ci].as_str().to_owned()).collect();
    }
    rank(shapes, &mut spec)?;
    for f in &mut spec.fields {
        f.property_group = f.group.take();
        f.group = f.origin_classes.first().cloned();
    }
    let sections = cs
        .iter()
        .filter(|c| spec.fields.iter().any(|f| f.group.as_deref() == Some(c.as_str())))
        .map(|c| Group {
            id: c.as_str().to_owned(),
            label: class_label(shapes, *c),
            class_section: true,
            ..Default::default()
        });
    spec.groups = sections.chain(std::mem::take(&mut spec.groups)).collect();
    for (i, gr) in spec.groups.iter_mut().enumerate() {
        gr.order = i as u32;
    }
    (spec.capabilities, spec.server_validated_only) = ctx.take_report();
    fix_values(&mut spec);

    let mut out = ctx.conflicts;
    out.extend(m.conflicts);
    out.sort();
    out.dedup();
    Ok((spec, out))
}

/// Parse `turtle` and derive the form of a node typed with every `class_iris`
/// ([`derive_form_for_types`]).
pub fn derive_form_for_types_turtle(
    turtle: &str,
    class_iris: &[&str],
) -> R<(FormSpec, Vec<MergeConflict>)> {
    let g = shacl::parse_turtle(turtle)?;
    let cs = class_iris
        .iter()
        .map(|c| parse_iri(c, "class iri"))
        .collect::<R<Vec<_>>>()?;
    derive_form_for_types(&g, &cs)
}

/// Node-level composition members of `s`: `sh:node` (sorted by id), then each
/// `sh:and` list in order (several lists: oxrdf iteration order).
fn composed<'g>(g: &'g Graph, s: NamedOrBlankNodeRef<'g>) -> R<Vec<NamedOrBlankNodeRef<'g>>> {
    let shape =
        |t: TermRef<'g>, p| subject(t).ok_or_else(|| invalid(s, p, format!("{t} is not a shape")));
    let mut out = g
        .objects_for_subject_predicate(s, sh::NODE)
        .map(|t| shape(t, sh::NODE))
        .collect::<R<Vec<_>>>()?;
    out.sort_by_key(|n| node_id(*n));
    for head in g.objects_for_subject_predicate(s, sh::AND) {
        for t in read_list(g, head)? {
            out.push(shape(t, sh::AND)?);
        }
    }
    Ok(out)
}

fn parse_iri<'a>(iri: &'a str, what: &str) -> R<NamedNodeRef<'a>> {
    NamedNodeRef::new(iri).map_err(|e| DeriveError::Invalid {
        node: iri.to_owned(),
        predicate: what.into(),
        reason: e.to_string(),
    })
}

fn dp(s: &'static str) -> NamedNodeRef<'static> {
    NamedNodeRef::new_unchecked(s)
}


fn node_id(s: NamedOrBlankNodeRef<'_>) -> String {
    match s {
        NamedOrBlankNodeRef::NamedNode(n) => n.as_str().to_owned(),
        NamedOrBlankNodeRef::BlankNode(b) => format!("{BLANK_PREFIX}{}", b.as_str()),
    }
}

fn invalid(
    s: NamedOrBlankNodeRef<'_>,
    p: NamedNodeRef<'_>,
    reason: impl Into<String>,
) -> DeriveError {
    DeriveError::Invalid {
        node: node_id(s),
        predicate: p.as_str().to_owned(),
        reason: reason.into(),
    }
}

// ponytail: local copy of shacl::path::as_subject (crate-private); delete if shacl exports it.
fn subject(t: TermRef<'_>) -> Option<NamedOrBlankNodeRef<'_>> {
    match t {
        TermRef::NamedNode(n) => Some(n.into()),
        TermRef::BlankNode(b) => Some(b.into()),
        _ => None,
    }
}

// ponytail: local copy of shacl::path::read_list (crate-private); delete if shacl exports it.
fn read_list<'g>(g: &'g Graph, head: TermRef<'g>) -> R<Vec<TermRef<'g>>> {
    let bad = |reason: &str| DeriveError::MalformedList {
        node: head.to_string(),
        reason: reason.into(),
    };
    let mut items = Vec::new();
    let mut seen = BTreeSet::new();
    let mut cur = head;
    while cur != rdf::NIL.into() {
        let s = subject(cur).ok_or_else(|| bad("list node is a literal"))?;
        if !seen.insert(cur.to_string()) {
            return Err(bad("cyclic list"));
        }
        items.push(
            g.object_for_subject_predicate(s, rdf::FIRST)
                .ok_or_else(|| bad("missing rdf:first"))?,
        );
        cur = g
            .object_for_subject_predicate(s, rdf::REST)
            .ok_or_else(|| bad("missing rdf:rest"))?;
    }
    Ok(items)
}

/// Literal objects by language (`""` = untagged); smallest value per language.
fn lang_map(g: &Graph, s: NamedOrBlankNodeRef<'_>, p: NamedNodeRef<'_>) -> LangMap {
    let mut ls: Vec<(&str, &str)> = g
        .objects_for_subject_predicate(s, p)
        .filter_map(|o| match o {
            TermRef::Literal(l) => Some((l.language().unwrap_or(""), l.value())),
            _ => None,
        })
        .collect();
    ls.sort();
    let mut m = LangMap::new();
    for (lang, v) in ls {
        m.entry(lang.to_owned()).or_insert_with(|| v.to_owned());
    }
    m
}

/// The one place for the label rule (plan 3.5). `skos:prefLabel` on `iri`
/// (property / target class), overwritten per language by the one on `shape`;
/// else the first non-empty `fallbacks` predicate on `shape`; else
/// `untagged(local)` (empty if `local` is). `lang_map` skips non-literals.
fn resolve_label(
    g: &Graph,
    shape: NamedOrBlankNodeRef<'_>,
    iri: Option<NamedNodeRef<'_>>,
    fallbacks: &[NamedNodeRef<'_>],
    local: &str,
) -> LangMap {
    let pref = dp(skos::PREF_LABEL);
    let mut m = iri.map(|n| lang_map(g, n.into(), pref)).unwrap_or_default();
    m.extend(lang_map(g, shape, pref));
    if !m.is_empty() {
        return m;
    }
    fallbacks
        .iter()
        .map(|p| lang_map(g, shape, *p))
        .find(|m| !m.is_empty())
        .unwrap_or_else(|| if local.is_empty() { LangMap::new() } else { untagged(local) })
}

/// All IRI objects, sorted. A non-IRI object is an error.
fn iris(g: &Graph, s: NamedOrBlankNodeRef<'_>, p: NamedNodeRef<'_>) -> R<Vec<String>> {
    let mut v = g
        .objects_for_subject_predicate(s, p)
        .map(|o| match o {
            TermRef::NamedNode(n) => Ok(n.as_str().to_owned()),
            _ => Err(invalid(s, p, format!("{o} is not an IRI"))),
        })
        .collect::<R<Vec<_>>>()?;
    v.sort();
    Ok(v)
}

/// Smallest IRI object.
fn iri(g: &Graph, s: NamedOrBlankNodeRef<'_>, p: NamedNodeRef<'_>) -> R<Option<String>> {
    Ok(iris(g, s, p)?.into_iter().next())
}

/// `sh:defaultValue` objects, sorted by term text. A blank node is skipped:
/// a form cannot prefill an anonymous node.
// ponytail: the author's order of several defaults is lost (a Graph has none),
// and a blank-node default is dropped without a log (no log channel here).
fn default_values(g: &Graph, s: NamedOrBlankNodeRef<'_>) -> R<Vec<Term>> {
    let mut v: Vec<TermRef<'_>> = g
        .objects_for_subject_predicate(s, sh::DEFAULT_VALUE)
        .filter(|o| !matches!(o, TermRef::BlankNode(_)))
        .collect();
    v.sort_by_key(|t| t.to_string());
    v.into_iter().map(to_term).collect()
}

/// Lexical form of the literal object.
fn lexical(g: &Graph, s: NamedOrBlankNodeRef<'_>, p: NamedNodeRef<'_>) -> R<Option<String>> {
    match g.object_for_subject_predicate(s, p) {
        None => Ok(None),
        Some(TermRef::Literal(l)) => Ok(Some(l.value().to_owned())),
        Some(o) => Err(invalid(s, p, format!("{o} is not a literal"))),
    }
}

fn u32_of(g: &Graph, s: NamedOrBlankNodeRef<'_>, p: NamedNodeRef<'_>) -> R<Option<u32>> {
    lexical(g, s, p)?
        .map(|v| {
            v.parse::<u32>()
                .map_err(|e| invalid(s, p, format!("{v:?}: {e}")))
        })
        .transpose()
}

/// `sh:order` as a sort key only (decimal or integer).
fn order_of(g: &Graph, s: NamedOrBlankNodeRef<'_>) -> R<Option<f64>> {
    let Some(v) = lexical(g, s, sh::ORDER)? else {
        return Ok(None);
    };
    match v.parse::<f64>() {
        Ok(x) if !x.is_nan() => Ok(Some(x)),
        _ => Err(invalid(s, sh::ORDER, format!("{v:?} is not a number"))),
    }
}

/// `dash:*` boolean: `true`/`1`, `false`/`0`.
fn flag(g: &Graph, s: NamedOrBlankNodeRef<'_>, p: NamedNodeRef<'_>) -> R<Option<bool>> {
    match lexical(g, s, p)?.as_deref() {
        None => Ok(None),
        Some("true" | "1") => Ok(Some(true)),
        Some("false" | "0") => Ok(Some(false)),
        Some(v) => Err(invalid(s, p, format!("{v:?} is not a boolean"))),
    }
}

fn to_term(t: TermRef<'_>) -> R<Term> {
    Ok(match t {
        TermRef::NamedNode(n) => Term::iri(n.as_str()),
        TermRef::BlankNode(b) => Term::BlankNode {
            id: b.as_str().to_owned(),
        },
        TermRef::Literal(l) => match l.language() {
            Some(lang) => Term::lang_literal(l.value(), lang),
            None => Term::literal(l.value(), l.datatype().as_str()),
        },
        #[allow(unreachable_patterns)]
        _ => {
            return Err(DeriveError::Invalid {
                node: t.to_string(),
                predicate: "term".into(),
                reason: "triple terms are not supported".into(),
            });
        }
    })
}

/// No order sorts last.
fn by_order(a: Option<f64>, b: Option<f64>) -> Ordering {
    match (a, b) {
        (Some(x), Some(y)) => x.total_cmp(&y),
        _ => a.is_none().cmp(&b.is_none()),
    }
}

/// Merge per-shape fields that share a predicate path (decision 1.3), keyed by
/// `Field.id` (the path IRI). In: `(sh:order, Field)` per contributor, any
/// order, each with its own raw id as the one `shapes` entry (not already
/// merged: rewritten blank ids would be renumbered). Out: one entry per path,
/// sorted by merged order (none last), then id. Ranking `Field.order` is the
/// caller's job.
pub fn merge_fields(contribs: Vec<(Option<f64>, Field)>) -> Vec<(Option<f64>, Field)> {
    merge_fields_checked(contribs, "", &BTreeSet::new()).0
}

/// [`merge_fields`], plus the unsatisfiable merges ([`conflict`]) of the
/// fields of `node_shape`. `sparql`: raw ids (`shapes[0]`) of contributors
/// with `sh:sparql`, left out of conflict detection (server-validated only).
pub fn merge_fields_checked(
    contribs: Vec<(Option<f64>, Field)>,
    node_shape: &str,
    sparql: &BTreeSet<String>,
) -> (Vec<(Option<f64>, Field)>, Vec<MergeConflict>) {
    let mut by_path: BTreeMap<String, Vec<(Option<f64>, Field)>> = BTreeMap::new();
    for c in contribs {
        by_path.entry(c.1.id.clone()).or_default().push(c);
    }
    let mut conflicts = Vec::new();
    let mut out: Vec<_> = by_path
        .into_values()
        .map(|cs| {
            let (f, c) = merge_path(cs, node_shape, sparql);
            conflicts.extend(c);
            f
        })
        .collect();
    out.sort_by(|a, b| by_order(a.0, b.0).then_with(|| a.1.id.cmp(&b.1.id)));
    (out, conflicts)
}

/// Tie key between equal-order contributors: the IRI of a named shape, a
/// content key for a blank one (its label changes on every parse).
// ponytail: Debug content key; use an explicit key if `Field` ever holds a
// HashMap. Ceiling: a blank term in `sh:in ( [] )` / `sh:hasValue []` keeps its
// per-parse label, so two equal-order blank contributors with such terms may
// swap their `[k]` ranks (and "first wins" values) between parses.
fn tie_key(f: &Field) -> String {
    match f.shapes.first() {
        Some(id) if !id.starts_with(BLANK_PREFIX) => id.clone(),
        _ => format!(
            "{BLANK_PREFIX}{:?}",
            Field {
                shapes: vec![],
                ..f.clone()
            }
        ),
    }
}

/// Final `Field.shapes` ids of contributors with raw ids `raw` (merge order):
/// named ids unchanged, blank ones `_:{path_id}[k]`, `k` one counter across
/// the blank contributors.
fn final_ids(raw: &[String], path_id: &str) -> Vec<String> {
    let mut k = 0;
    raw.iter()
        .map(|id| {
            if id.starts_with(BLANK_PREFIX) {
                k += 1;
                format!("{BLANK_PREFIX}{path_id}[{}]", k - 1)
            } else {
                id.clone()
            }
        })
        .collect()
}

fn merge_path(
    cs: Vec<(Option<f64>, Field)>,
    node_shape: &str,
    sparql: &BTreeSet<String>,
) -> ((Option<f64>, Field), Vec<MergeConflict>) {
    let mut keyed: Vec<_> = cs.into_iter().map(|c| (tie_key(&c.1), c)).collect();
    keyed.sort_by(|a, b| by_order(a.1 .0, b.1 .0).then_with(|| a.0.cmp(&b.0)));
    let sorted: Vec<_> = keyed.into_iter().map(|(_, c)| c).collect();
    // Raw ids: each contributor carries one (merge_fields contract).
    let raw: Vec<String> = sorted.iter().flat_map(|(_, f)| f.shapes.iter().cloned()).collect();
    let path_id = sorted.first().map(|(_, f)| f.id.clone()).unwrap_or_default();
    let ids = final_ids(&raw, &path_id);
    let checked: Vec<(&str, &Field)> = sorted
        .iter()
        .zip(&ids)
        .filter(|((_, f), _)| !f.shapes.first().is_some_and(|s| sparql.contains(s)))
        .map(|((_, f), id)| (id.as_str(), f))
        .collect();
    let mut conflicts = conflict::detect(node_shape, &path_id, &checked);
    // Literal vs reference (literal vs literal is `detect`'s sh:datatype check).
    let kind_of = |f: &Field| match &f.value_kind {
        ValueKind::Literal { datatype, .. } => Some(ValueKindOf::Literal(datatype.clone())),
        ValueKind::Reference { .. } | ValueKind::Nested { .. } => Some(ValueKindOf::Reference),
        _ => None,
    };
    let first_of = |lit: bool| {
        checked
            .iter()
            .find_map(|(id, f)| kind_of(f).filter(|k| matches!(k, ValueKindOf::Literal(_)) == lit).map(|k| (*id, k)))
    };
    if let (Some(l), Some(r)) = (first_of(true), first_of(false)) {
        conflicts.extend(conflict::value_kind_conflict(&path_id, node_shape, l, r));
    }
    let bounds: Vec<_> = sorted.iter().map(|(_, f)| (f.min_count, f.max_count)).collect();
    let mut it = sorted.into_iter();
    // Non-empty: built from at least one contributor.
    let (order, mut m) = it.next().unwrap_or_default();
    for (_, f) in it {
        tighten(&mut m, &f);
        // A later conflicting kind is dropped; its constraints are in the union.
        // Nested: keeps the first nested FormSpec; nested specs are not merged.
        if m.value_kind == ValueKind::Unspecified {
            m.value_kind = f.value_kind;
        }
        for (mine, theirs) in [
            (&mut m.label, f.label),
            (&mut m.description, f.description),
            (&mut m.placeholder, f.placeholder),
            (&mut m.help, f.help),
        ] {
            for (lang, text) in theirs {
                mine.entry(lang).or_insert(text);
            }
        }
        m.group = m.group.or(f.group);
        if m.default_value.is_empty() {
            m.default_value = f.default_value;
        }
        m.widget = m.widget.or(f.widget);
        m.viewer = m.viewer.or(f.viewer);
        m.table_order = m.table_order.or(f.table_order);
        m.single_line = m.single_line.or(f.single_line);
        m.layout = m.layout.or(f.layout);
        m.shapes.extend(f.shapes);
    }
    // min_count > max_count is unsatisfiable; both are kept for the validator to report.
    (m.min_count, m.max_count) = conflict::strictest(&bounds);
    m.constraints.sort_by_key(Constraint::rank); // stable: equal ranks keep merge order
    debug_assert_eq!(m.shapes.len(), ids.len());
    m.shapes = ids;
    m.unsatisfiable = !conflicts.is_empty();
    ((order, m), conflicts)
}

/// The strictness half of a merge: `from` can only make `into` stricter.
/// Cardinality strictest, constraints unioned (the caller sorts them by
/// [`Constraint::rank`]), severity strictest, `composite` / `editable` the
/// non-default. Kind, labels, hints, group and `shapes` are not touched
/// ("first wins" is the caller's rule).
fn tighten(into: &mut Field, from: &Field) {
    (into.min_count, into.max_count) =
        conflict::strictest(&[(into.min_count, into.max_count), (from.min_count, from.max_count)]);
    for c in &from.constraints {
        if !into.constraints.contains(c) {
            into.constraints.push(c.clone());
        }
    }
    for c in &from.cross {
        if !into.cross.contains(c) {
            into.cross.push(c.clone());
        }
    }
    // Strictest, not first: absent and explicit sh:Violation map to the same
    // default, and a Warning shape must not weaken a Violation one.
    if from.severity.strictness() > into.severity.strictness() {
        into.severity = from.severity;
    }
    // Non-default is the stricter value.
    into.composite |= from.composite;
    // OR: any list-shaped contributor makes the stored value an rdf:List; a
    // plain shape on the same path only constrains the head. ponytail: kind is
    // first-wins, so a plain first contributor's kind is read as the member
    // kind, and its max_count counts heads.
    into.list |= from.list;
    if into.editable == Editability::default() {
        into.editable = from.editable;
    }
}

/// Tighten every variant field against the same-id `commons` (once per pair:
/// each entry point calls this once per common field). The variant's kind,
/// labels and hints win; empty ones fall back to the first common field's.
/// `shapes` keeps the variant's own contributors. `node_shape`: run
/// [`conflict::detect`] on each pair and report into `ctx.conflicts` (`None`:
/// tighten only).
fn overlay(ctx: &mut Ctx<'_>, node_shape: Option<&str>, vs: &mut VariantSet, commons: &[Field]) {
    for v in vs.variants.iter_mut().flat_map(|v| v.fields.iter_mut()) {
        let cs: Vec<&Field> = commons.iter().filter(|c| c.id == v.id).collect();
        if cs.is_empty() {
            continue;
        }
        if let Some(node_shape) = node_shape {
            let id = |f: &Field| f.shapes.first().cloned().unwrap_or_else(|| f.id.clone());
            let ids: Vec<String> = std::iter::once(&*v).chain(cs.iter().copied()).map(id).collect();
            let own = v.clone();
            let checked: Vec<(&str, &Field)> =
                ids.iter().map(String::as_str).zip(std::iter::once(&own).chain(cs.iter().copied())).collect();
            let found = conflict::detect(node_shape, &v.id, &checked);
            v.unsatisfiable |= !found.is_empty();
            ctx.conflicts.extend(found);
        }
        for c in cs {
            tighten(v, c);
            if v.value_kind == ValueKind::Unspecified {
                v.value_kind = c.value_kind.clone();
            }
            for (mine, theirs) in [
                (&mut v.label, &c.label),
                (&mut v.description, &c.description),
                (&mut v.placeholder, &c.placeholder),
                (&mut v.help, &c.help),
            ] {
                if mine.is_empty() {
                    mine.clone_from(theirs);
                }
            }
            v.group = v.group.take().or_else(|| c.group.clone());
            v.widget = v.widget.take().or_else(|| c.widget.clone());
            v.viewer = v.viewer.take().or_else(|| c.viewer.clone());
            v.table_order = v.table_order.or(c.table_order);
            v.single_line = v.single_line.or(c.single_line);
            v.layout = v.layout.or(c.layout);
        }
        v.constraints.sort_by_key(Constraint::rank);
    }
}

/// Node-level `sh:or` / `sh:xone` of `s` as raw variants (each member's own
/// merged fields; not yet overlaid on the common fields), with its operator.
/// `Ok(None)` is "not variants": the existing `FormLevelCheck` entry stays
/// (see the module doc for the cases). Never recurses eagerly: a member that
/// reaches `s` hits the `guarded` cycle check, and the attempt is undone.
fn node_variants<'g>(
    ctx: &mut Ctx<'g>,
    s: NamedOrBlankNodeRef<'g>,
) -> R<Option<(NamedNodeRef<'static>, VariantSet)>> {
    use shacl::Component as C;
    let g = ctx.g;
    let lists: Vec<_> = [(sh::OR, VariantMode::Or), (sh::XONE, VariantMode::Xone)]
        .into_iter()
        .flat_map(|(op, mode)| g.objects_for_subject_predicate(s, op).map(move |h| (op, mode, h)))
        .collect();
    let [(op, mode, head)] = lists[..] else { return Ok(None) };
    let has = |n: NamedOrBlankNodeRef<'_>, p| g.object_for_subject_predicate(n, p).is_some();
    let node_with_fields = |n: NamedOrBlankNodeRef<'_>| has(n, sh::PROPERTY) && !has(n, sh::PATH);
    // The node shape holding a member's fields: the member itself, or the X of
    // a member that is only `sh:node X` (plus labels / sh:class).
    let target = |m: NamedOrBlankNodeRef<'g>| -> Option<NamedOrBlankNodeRef<'g>> {
        if node_with_fields(m) {
            return Some(m);
        }
        let xs: Vec<_> = g.objects_for_subject_predicate(m, sh::NODE).collect();
        let [x] = xs[..] else { return None };
        let x = subject(x)?;
        let only_node = C::ALL.iter().all(|&c| matches!(c, C::Node | C::Class) || !shacl::declared(g, m, c));
        (only_node && node_with_fields(x)).then_some(x)
    };
    let members: Option<Vec<_>> = read_list(g, head)?
        .into_iter()
        .map(|t| {
            let m = subject(t)?;
            Some((m, target(m)?))
        })
        .collect();
    // class / datatype tests, or mixed members: common fields only (decision 2.3)
    let Some(members) = members.filter(|v| !v.is_empty()) else { return Ok(None) };
    if members.iter().any(|(_, t)| shacl::declared(g, *t, C::Or) || shacl::declared(g, *t, C::Xone)) {
        return Ok(None); // nested variants
    }
    let (caps, conflicts) = (ctx.caps.len(), ctx.conflicts.len());
    let mut variants = Vec::with_capacity(members.len());
    for (i, (m, t)) in members.into_iter().enumerate() {
        let spec = match node_spec(ctx, t, false) {
            Ok(spec) => spec,
            Err(DeriveError::Cycle(_)) => {
                ctx.caps.truncate(caps);
                ctx.conflicts.truncate(conflicts);
                return Ok(None);
            }
            Err(e) => return Err(e),
        };
        let class = iri(g, m, sh::CLASS)?.or(iri(g, t, sh::TARGET_CLASS)?);
        let names = [sh::NAME, rdfs::LABEL];
        let mut label = resolve_label(g, m, None, &names, "");
        if label.is_empty() && t != m {
            label = resolve_label(g, t, None, &names, "");
        }
        if label.is_empty() {
            label = match (&class, t) {
                // The class came from a parsed IRI.
                (Some(c), _) => class_label(g, NamedNodeRef::new_unchecked(c)),
                (None, NamedOrBlankNodeRef::NamedNode(n)) if t != m => untagged(label_local(n.as_str())),
                _ => untagged(&format!("{VARIANT_LABEL_PREFIX} {}", i + 1)),
            };
        }
        variants.push(Variant { label, class, groups: spec.groups, fields: spec.fields });
    }
    Ok(Some((op, VariantSet { mode, variants })))
}

/// The only place a path is parsed: shacl's bounded parser.
fn parse_path(g: &Graph, node: TermRef<'_>) -> R<shacl::Path> {
    let limits = PathLimits {
        max_depth: MAX_NESTING,
        max_visits: MAX_PATH_NODES,
    };
    shacl::Path::from_graph_bounded(g, node, limits).map_err(|e| match e {
        shacl::ShaclError::PathTooComplex { node } => DeriveError::TooDeep(node),
        e => DeriveError::Shacl(e),
    })
}

/// Run `f` with `id` on the cycle/depth/budget guard. Pops whatever `f` returns.
fn guarded<'g, T>(ctx: &mut Ctx<'g>, id: String, f: impl FnOnce(&mut Ctx<'g>) -> R<T>) -> R<T> {
    if let Some(pos) = ctx.stack.iter().position(|x| *x == id) {
        let mut chain = ctx.stack[pos..].to_vec();
        chain.push(id);
        return Err(DeriveError::Cycle(chain));
    }
    ctx.nodes += 1;
    if ctx.stack.len() >= MAX_NESTING || ctx.nodes > MAX_NODES {
        return Err(DeriveError::TooDeep(id));
    }
    ctx.stack.push(id);
    let r = f(ctx);
    ctx.stack.pop();
    r
}

/// `local_name`, or the whole IRI when that is empty (IRI ends in `#` / `/`),
/// so a label is never `{"": ""}`.
fn label_local(iri: &str) -> &str {
    match local_name(iri) {
        "" => iri,
        l => l,
    }
}

/// Fallback label of a view-only path: each `<iri>` of its SPARQL text as its
/// [`label_local`], `|` spaced: `(works_with | ^works_with)`. `^ / ( ) * + ?`
/// pass through. A plain text scan: an IRI holds no `<`, `>` or `|`. An
/// unterminated `<` keeps the rest of the text as is.
fn path_label(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(i) = rest.find(['<', '|']) {
        out.push_str(&rest[..i]);
        if rest[i..].starts_with('|') {
            out.push_str(" | ");
            rest = &rest[i + 1..];
            continue;
        }
        let Some(j) = rest[i..].find('>') else {
            rest = &rest[i..];
            break;
        };
        out.push_str(label_local(&rest[i + 1..i + j]));
        rest = &rest[i + j + 1..];
    }
    out.push_str(rest);
    out
}

/// `top`: the requested shape must look like a node shape; a `sh:node`
/// target may be any subject (one without `sh:property` gives no fields).
fn node_spec<'g>(ctx: &mut Ctx<'g>, s: NamedOrBlankNodeRef<'g>, top: bool) -> R<FormSpec> {
    guarded(ctx, node_id(s), |ctx| node_body(ctx, s, top))
}

/// Per-shape output of [`node_contribs`]: the header spec (no fields yet) and
/// the raw field contributions.
#[derive(Default)]
struct Contribs {
    spec: FormSpec,
    fields: Vec<(Option<f64>, Field)>,
    /// Property shapes with sh:sparql: no conflict logic (server-validated only).
    sparql: BTreeSet<String>,
    /// Qualified shapes per field id, kept out of the merged constraints
    /// (`slots::apply` reads them after the merge).
    qualified: BTreeMap<String, Vec<slots::Qualified>>,
}

impl Contribs {
    /// Add another shape's contributions (the header stays this one's).
    fn absorb(&mut self, o: Contribs) {
        self.fields.extend(o.fields);
        self.sparql.extend(o.sparql);
        for (id, q) in o.qualified {
            self.qualified.entry(id).or_default().extend(q);
        }
    }
}

/// [`merge_shapes`] output.
struct Merged {
    shapes: Vec<String>,
    fields: Vec<Field>,
    variants: Option<VariantSet>,
    /// `ui:titleField` of the first shape in visit order that has one.
    display_property: Option<String>,
    /// Field id → visit indexes contributing to it.
    by: BTreeMap<String, BTreeSet<usize>>,
    /// `node_shape`: the field's first contributing shape.
    conflicts: Vec<MergeConflict>,
}

/// Fields of the `visit` shapes ((shape, origin class), in visit order)
/// merged by path across shapes (decision 1.3). Field order: first
/// contribution (visit order, then `sh:order`, then id), with that
/// contribution's `origin_shape` / `origin_class`. Qualified slots applied on
/// the merged fields. Variants: the first shape that has them, overlaid on the
/// merged fields (later variant shapes keep their FormLevelCheck entry).
/// Nested conflicts stay in `ctx.conflicts`.
fn merge_shapes<'g>(
    ctx: &mut Ctx<'g>,
    visit: impl IntoIterator<Item = (NamedOrBlankNodeRef<'g>, NamedNodeRef<'g>)>,
) -> R<Merged> {
    let mut shapes = Vec::new();
    let mut all = Contribs::default();
    // Per field id: (position of the first contribution, its shape, its class).
    let mut first: BTreeMap<String, (usize, String, String)> = BTreeMap::new();
    let mut by: BTreeMap<String, BTreeSet<usize>> = BTreeMap::new();
    // (declaring shape, operator, raw set): the first shape with variants wins.
    let mut variants: Option<(String, NamedNodeRef<'static>, VariantSet)> = None;
    let mut display_property = None;
    for (i, (s, origin)) in visit.into_iter().enumerate() {
        let id = node_id(s);
        // top = false: class_target_shapes proved roots are node shapes, and an
        // untyped root with only sh:and / sh:node must not be NotNodeShape.
        let (mut block, vs) =
            guarded(ctx, id.clone(), |ctx| Ok((node_contribs(ctx, s, false)?, node_variants(ctx, s)?)))?;
        if let Some((op, vs)) = vs
            && variants.is_none()
        {
            variants = Some((id.clone(), op, vs));
        }
        shapes.append(&mut block.spec.shapes);
        // Raw contributions come in blank-label order: sort for positions.
        block.fields.sort_by(|a, b| by_order(a.0, b.0).then_with(|| a.1.id.cmp(&b.1.id)));
        for (_, f) in &block.fields {
            let n = first.len();
            first.entry(f.id.clone()).or_insert_with(|| (n, id.clone(), origin.as_str().to_owned()));
            by.entry(f.id.clone()).or_default().insert(i);
        }
        display_property = display_property.or(block.spec.display_property.take());
        all.absorb(block);
    }
    let (merged, mut conflicts) = merge_fields_checked(all.fields, "", &all.sparql);
    let mut fields: Vec<Field> = merged.into_iter().map(|(_, f)| f).collect();
    // `all` absorbed every shape's qualified shapes; node_shape set below.
    conflicts.extend(slots::apply(ctx, &mut fields, all.qualified, ""));
    let variants = variants.map(|(id, op, mut vs)| {
        overlay(ctx, Some(&id), &mut vs, &fields);
        capability::rendered(ctx, op, &id);
        vs
    });
    fields.sort_by_key(|f| first.get(&f.id).map(|x| x.0));
    for f in &mut fields {
        if let Some((_, shape, class)) = first.get(&f.id) {
            f.origin_shape = Some(shape.clone());
            f.origin_class = Some(class.clone());
        }
    }
    for c in &mut conflicts {
        if let Some((_, shape, _)) = first.get(&c.path) {
            c.node_shape = shape.clone();
        }
    }
    Ok(Merged { shapes, fields, variants, display_property, by, conflicts })
}

fn node_body<'g>(ctx: &mut Ctx<'g>, s: NamedOrBlankNodeRef<'g>, top: bool) -> R<FormSpec> {
    let Contribs { mut spec, fields, sparql, qualified } = node_contribs(ctx, s, top)?;
    let id = node_id(s);
    let (merged, conflicts) = merge_fields_checked(fields, &id, &sparql);
    ctx.conflicts.extend(conflicts);
    spec.fields = merged.into_iter().map(|(_, f)| f).collect();
    let qc = slots::apply(ctx, &mut spec.fields, qualified, &id);
    ctx.conflicts.extend(qc);
    rank(ctx.g, &mut spec)?;
    if !shacl::is_deactivated(ctx.g, s)
        && let Some((op, mut vs)) = node_variants(ctx, s)?
    {
        overlay(ctx, Some(&id), &mut vs, &spec.fields);
        capability::rendered(ctx, op, &id);
        spec.variants = Some(vs);
    }
    Ok(spec)
}

/// `node_body` up to the merge: header and raw contributions.
fn node_contribs<'g>(ctx: &mut Ctx<'g>, s: NamedOrBlankNodeRef<'g>, top: bool) -> R<Contribs> {
    let g = ctx.g;
    let has = |p| g.object_for_subject_predicate(s, p).is_some();
    if has(sh::PATH)
        || (top && !has(sh::PROPERTY) && !g.contains(TripleRef::new(s, rdf::TYPE, sh::NODE_SHAPE)))
    {
        return Err(DeriveError::NotNodeShape(node_id(s)));
    }
    let mut spec = FormSpec::default();
    if let NamedOrBlankNodeRef::NamedNode(n) = s {
        spec.shapes.push(n.as_str().to_owned());
    }
    if shacl::is_deactivated(g, s) {
        return Ok(Contribs { spec, ..Default::default() });
    }
    spec.target_class = match (iri(g, s, sh::TARGET_CLASS)?, s) {
        (Some(c), _) => c,
        (None, NamedOrBlankNodeRef::NamedNode(n))
            if g.contains(TripleRef::new(s, rdf::TYPE, rdfs::CLASS)) =>
        {
            n.as_str().to_owned()
        }
        _ => String::new(),
    };
    // The class came from a parsed IRI.
    let class = (!spec.target_class.is_empty())
        .then(|| NamedNodeRef::new_unchecked(spec.target_class.as_str()));
    let local = match (class, s) {
        (Some(c), _) => label_local(c.as_str()),
        (None, NamedOrBlankNodeRef::NamedNode(n)) => label_local(n.as_str()),
        _ => "",
    };
    // rdfs:label: title-only fallback, kept from 1320 (README §5, multilang-labels golden).
    spec.label = resolve_label(g, s, class, &[sh::NAME, rdfs::LABEL], local);
    spec.title = pick_label(&spec.label, "").to_owned();
    spec.display_property = iri(g, s, dp(ui_gap::TITLE_FIELD_PROP))?;
    let id = node_id(s);
    capability::report(ctx, &id, s, false);
    capability::deep_sparql(ctx, &id, s, &[sh::PROPERTY]);

    let mut props = g
        .objects_for_subject_predicate(s, sh::PROPERTY)
        .map(|o| subject(o).ok_or_else(|| invalid(s, sh::PROPERTY, format!("{o} is not a shape"))))
        .collect::<R<Vec<_>>>()?;
    props.sort_by_key(|p| node_id(*p)); // stable error choice within one graph
    let mut fields = Vec::new();
    let mut sparql = BTreeSet::new();
    let mut qualified: BTreeMap<String, Vec<slots::Qualified>> = BTreeMap::new();
    for p in props {
        if shacl::is_deactivated(g, p) {
            continue;
        }
        if g.object_for_subject_predicate(p, sh::PATH).is_none() {
            capability::note(ctx, sh::PROPERTY, &id, Treatment::FormLevelCheck);
            continue;
        }
        if g.object_for_subject_predicate(p, sh::SPARQL).is_some() {
            sparql.insert(node_id(p));
        }
        let (order, f, q) = field(ctx, s, p)?;
        if !q.is_empty() {
            qualified.entry(f.id.clone()).or_default().extend(q);
        }
        fields.push((order, f));
    }
    Ok(Contribs { spec, fields, sparql, qualified })
}

/// Set `Field.order` to the field rank, and build `groups` (by `sh:order`,
/// then first use).
fn rank(g: &Graph, spec: &mut FormSpec) -> R<()> {
    let mut groups: Vec<(Option<f64>, usize, Group)> = Vec::new();
    for (i, f) in spec.fields.iter_mut().enumerate() {
        f.order = i as u32;
        let Some(id) = &f.group else { continue };
        if groups.iter().any(|x| &x.2.id == id) {
            continue;
        }
        // The id came from a parsed IRI.
        let gn: NamedOrBlankNodeRef<'_> = NamedNodeRef::new_unchecked(id.as_str()).into();
        let label = lang_map(g, gn, rdfs::LABEL);
        groups.push((
            order_of(g, gn)?,
            i,
            Group {
                id: id.clone(),
                label,
                order: 0,
                ..Default::default()
            },
        ));
    }
    groups.sort_by(|a, b| by_order(a.0, b.0).then(a.1.cmp(&b.1)));
    spec.groups = groups.into_iter().map(|x| x.2).collect();
    for (i, gr) in spec.groups.iter_mut().enumerate() {
        gr.order = i as u32;
    }
    Ok(())
}

/// One field. Keeps `ctx.prefix` in step with the field path whatever the result.
fn field<'g>(
    ctx: &mut Ctx<'g>,
    owner: NamedOrBlankNodeRef<'g>,
    p: NamedOrBlankNodeRef<'g>,
) -> R<(Option<f64>, Field, Vec<slots::Qualified>)> {
    let g = ctx.g;
    let Some(node) = g.object_for_subject_predicate(p, sh::PATH) else {
        return Err(invalid(p, sh::PATH, "missing"));
    };
    let path = parse_path(g, node)?;
    ctx.prefix.push(path.clone());
    let r = field_body(ctx, owner, p, path);
    ctx.prefix.pop();
    r
}

fn field_body<'g>(
    ctx: &mut Ctx<'g>,
    owner: NamedOrBlankNodeRef<'g>,
    p: NamedOrBlankNodeRef<'g>,
    path: shacl::Path,
) -> R<(Option<f64>, Field, Vec<slots::Qualified>)> {
    let g = ctx.g;
    let owner_id = node_id(owner);
    // A predicate `p` or a single inverse step `^p` is a field with a write
    // route; any other path is view only (decision 7.4, `single_step`).
    let step = capability::single_step(&path).map(|(n, inv)| (n.as_str().to_owned(), inv));
    let view_only = step.is_none();
    let (id, ir, path_text, label, inverse) = match step {
        Some((pred, inverse)) => {
            // The IRI came from the parsed path.
            let label = resolve_label(
                g,
                p,
                Some(NamedNodeRef::new_unchecked(&pred)),
                &[sh::NAME],
                label_local(&pred),
            );
            let ir = Path::Predicate { iri: pred, inverse };
            (ir.key(), ir, None, label, inverse)
        }
        None => {
            let shown = path.to_string();
            let label = resolve_label(g, p, None, &[sh::NAME], &path_label(&shown));
            let (ir, text) = ir_path(&path);
            (shown, ir, text, label, false)
        }
    };
    let mut f = Field {
        id,
        path: ir,
        path_text,
        label,
        description: lang_map(g, p, sh::DESCRIPTION),
        group: iri(g, p, sh::GROUP)?,
        min_count: u32_of(g, p, sh::MIN_COUNT)?.unwrap_or(0),
        max_count: u32_of(g, p, sh::MAX_COUNT)?,
        widget: iri(g, p, dp(dash::EDITOR_PROP))?,
        viewer: iri(g, p, dp(dash::VIEWER_PROP))?,
        table_order: u32_of(g, p, dp(ui_gap::TABLE_ORDER_PROP))?,
        single_line: flag(g, p, dp(dash::SINGLE_LINE_PROP))?,
        composite: flag(g, p, dp(dash::COMPOSITE_PROP))?.unwrap_or(false),
        shapes: vec![node_id(p)], // merge_fields rewrites blank ids
        default_value: default_values(g, p)?,
        ..Default::default()
    };
    if flag(g, p, dp(dash::READ_ONLY_PROP))? == Some(true) {
        f.editable = Editability::ReadOnly;
    }
    f.severity = match iri(g, p, sh::SEVERITY)?.as_deref() {
        Some(x) if x == sh::WARNING.as_str() => Severity::Warning,
        Some(x) if x == sh::INFO.as_str() => Severity::Info,
        _ => Severity::Violation,
    };
    // Before the value kind: a cycle entry is pushed while computing it.
    let start = ctx.caps.len();
    if view_only {
        capability::note(ctx, capability::path_construct(&path), &owner_id, Treatment::ReadOnlyField);
    }
    // `list_member`'s `rdf:rest*/rdf:first` is the list encoding (decision
    // 7.3), not a field path.
    let listed = list_member(g, p).filter(|_| !inverse && !view_only);
    // ponytail: a `list of T` member's qualified shapes, and a view-only
    // path's, stay validation only (no slots).
    let qualify = listed.is_none() && !view_only;
    let srcs = match listed {
        Some((n, q)) => {
            // The outer count counts list nodes, not members.
            f.max_count = None;
            f.list = true;
            let k = guarded(ctx, node_id(n), |ctx| {
                guarded(ctx, node_id(q), |ctx| value_kind(ctx, q))
            });
            f.value_kind = degrade(ctx, p, q, &owner_id, k)?;
            f.constraints = constraints(g, q)?;
            if f.default_value.is_empty() {
                f.default_value = default_values(g, q)?;
            }
            vec![p, q]
        }
        None => {
            let k = value_kind(ctx, p);
            f.value_kind = degrade(ctx, p, p, &owner_id, k)?;
            f.constraints = constraints(g, p)?;
            // List members are repeatable: their order checks stay gate-only.
            for (kind, prop) in [(IrCrossKind::LessThan, sh::LESS_THAN), (IrCrossKind::LessThanOrEquals, sh::LESS_THAN_OR_EQUALS)] {
                f.cross.extend(iris(g, p, prop)?.into_iter().map(|other_property| IrCrossField { kind, other_property }));
            }
            vec![p]
        }
    };
    // A derived nested shape reports at its own (longer) path; so does a check
    // node (`value_kind` ran `node_spec` on it). `srcs.last()` is the shape
    // `value_kind` ran on. A cycle cannot reach a sparql-only blank node, so
    // `degrade` never turns a checked field's kind into its own Unspecified.
    let checked = srcs.last().is_some_and(|s| check_node(g, *s).is_some());
    debug_assert!(!checked || f.value_kind == ValueKind::Unspecified);
    let skip: &[NamedNodeRef<'_>] = match f.value_kind {
        ValueKind::Nested { .. } => &[sh::NODE],
        ValueKind::Unspecified if checked => &[sh::NODE],
        _ => &[],
    };
    for s in srcs {
        capability::report_value(ctx, &owner_id, s);
        capability::deep_sparql(ctx, &owner_id, s, skip);
    }
    // An inverse field writes `value p focus`: only a resource can be that
    // subject, so only a reference (or union of references) stays editable.
    if inverse && !is_reference_kind(&f.value_kind) {
        capability::note(ctx, sh::INVERSE_PATH, &owner_id, Treatment::ReadOnlyField);
    }
    let here = capability::path_str(&ctx.prefix);
    if ctx.caps[start..]
        .iter()
        .any(|c| c.treatment == Treatment::ReadOnlyField && c.path == here)
    {
        f.editable = Editability::ReadOnly;
    }
    let q = if qualify { slots::read(ctx, p, here)? } else { Vec::new() };
    Ok((order_of(g, p)?, f, q))
}

/// The IR form of a view-only path (decision 7.4). A sequence of single steps
/// is a `Path::Sequence`. Anything else the IR `Path` cannot express
/// (`|`, `*`, `+`, `?`, nested `^`) gets the placeholder `Sequence { steps: []
/// }` (old clients still parse it) and ALWAYS its SPARQL form in
/// `Field.path_text`; nothing reads "empty steps" as meaning anything, and
/// consumers key on [`Field::key`].
fn ir_path(p: &shacl::Path) -> (Path, Option<String>) {
    let steps = match p {
        shacl::Path::Sequence(parts) => parts
            .iter()
            .map(|q| capability::single_step(q).map(|(n, inverse)| Path::Predicate { iri: n.as_str().to_owned(), inverse }))
            .collect::<Option<Vec<_>>>(),
        _ => None,
    };
    match steps {
        Some(steps) => (Path::Sequence { steps }, None),
        None => (Path::Sequence { steps: vec![] }, Some(p.to_string())),
    }
}

/// A reference, or a union whose members are all references.
fn is_reference_kind(k: &ValueKind) -> bool {
    match k {
        ValueKind::Reference { .. } => true,
        ValueKind::Union { kinds, .. } => !kinds.is_empty() && kinds.iter().all(is_reference_kind),
        _ => false,
    }
}

/// Decision 2.3 and the cycle rule: an internal error becomes a read-only
/// `Unspecified` field plus a `ReadOnlyField` entry. A cycle through
/// `sh:node` / `sh:or` / `sh:xone` is caught by the innermost field (the back
/// edge is raised inside its value kind, so no `node_body` report is
/// unwound). `node_shape` may hold the cyclic `sh:node`, `union_shape` holds
/// the `sh:or` / `sh:xone` (they differ in the list-of branch). Any other
/// result passes through.
fn degrade(
    ctx: &mut Ctx<'_>,
    node_shape: NamedOrBlankNodeRef<'_>,
    union_shape: NamedOrBlankNodeRef<'_>,
    owner_id: &str,
    kind: R<ValueKind>,
) -> R<ValueKind> {
    let c = match kind {
        Err(DeriveError::Cycle(_)) => {
            if ctx.g.object_for_subject_predicate(node_shape, sh::NODE).is_some() {
                sh::NODE
            } else {
                // A cycle not through sh:node goes through the union operator.
                union_op(ctx.g, node_shape).unwrap_or(sh::NODE)
            }
        }
        // Only `union_kind` on `union_shape` raises it, so the operator is there.
        Err(DeriveError::UnsupportedUnion) => union_op(ctx.g, union_shape).unwrap_or(sh::OR),
        r => return r,
    };
    capability::note(ctx, c, owner_id, Treatment::ReadOnlyField);
    Ok(ValueKind::Unspecified)
}

/// The union operator declared on `s`: `sh:or` if present (it wins), else
/// `sh:xone`. The single precedence rule: `value_kind`, `degrade` and
/// `capability::report_value` all go through it.
fn union_op(g: &Graph, s: NamedOrBlankNodeRef<'_>) -> Option<NamedNodeRef<'static>> {
    [sh::OR, sh::XONE].into_iter().find(|op| g.object_for_subject_predicate(s, *op).is_some())
}

/// Raft `list of T`: `p sh:node n`, `n` has one `sh:property q`, and `q`'s path
/// is `( [sh:zeroOrMorePath rdf:rest] rdf:first )`. A malformed inner path is
/// "not a list"; the normal route then reports what is wrong.
fn list_member<'g>(
    g: &'g Graph,
    p: NamedOrBlankNodeRef<'g>,
) -> Option<(NamedOrBlankNodeRef<'g>, NamedOrBlankNodeRef<'g>)> {
    let mut nodes = g.objects_for_subject_predicate(p, sh::NODE);
    let n = subject(nodes.next()?)?;
    if nodes.next().is_some() {
        return None;
    }
    let mut props = g.objects_for_subject_predicate(n, sh::PROPERTY);
    let q = subject(props.next()?)?;
    if props.next().is_some() {
        return None;
    }
    let list_path = shacl::Path::Sequence(vec![
        shacl::Path::ZeroOrMore(Box::new(shacl::Path::Predicate(rdf::REST.into_owned()))),
        shacl::Path::Predicate(rdf::FIRST.into_owned()),
    ]);
    let path = parse_path(g, g.object_for_subject_predicate(q, sh::PATH)?).ok()?;
    (path == list_path).then_some((n, q))
}

/// README 6a4 / 6a9: the ONE predicate for Raft's check node. `s` has exactly one
/// `sh:node`, a BLANK node holding only `sh:sparql` (plus optional `rdf:type`): the
/// quantity/dimension check, and the check-only member of `duration`. Its owner
/// gets `Unspecified` plus an `other` `sparql` constraint.
/// Invariant: `check_node(g, s).is_some()` ⇒ `value_kind(s)` reaches the check-node
/// arm, because `s` has no `sh:in` / `sh:datatype` / `sh:class` (those return
/// earlier and leave the node to `deep_sparql`). KEEP IN SYNC with `value_kind`'s
/// early returns. A named target, or any other predicate on the node
/// (`sh:property`, `sh:closed`, `sh:message`, …), is not a check node.
fn check_node<'g>(g: &'g Graph, s: NamedOrBlankNodeRef<'g>) -> Option<NamedOrBlankNodeRef<'g>> {
    if [sh::IN, sh::DATATYPE, sh::CLASS].iter().any(|p| g.object_for_subject_predicate(s, *p).is_some()) {
        return None;
    }
    let mut nodes = g.objects_for_subject_predicate(s, sh::NODE);
    let n @ NamedOrBlankNodeRef::BlankNode(_) = subject(nodes.next()?)? else { return None };
    if nodes.next().is_some() {
        return None;
    }
    let mut has_sparql = false;
    g.triples_for_subject(n)
        .map(|t| t.predicate)
        .all(|p| {
            has_sparql |= p == sh::SPARQL;
            p == sh::SPARQL || p == rdf::TYPE
        })
        .then_some(())?;
    has_sparql.then_some(n)
}

/// The `sh:in` list that makes `s` an enum: its own `sh:in`, else the closed
/// concept's ([`closed_in`]). `value_kind` and `constraints` both use it.
fn in_list<'g>(g: &'g Graph, s: NamedOrBlankNodeRef<'g>) -> Option<TermRef<'g>> {
    g.object_for_subject_predicate(s, sh::IN).or_else(|| closed_in(g, s))
}

/// Closed concept (README 6a5, Raft's `one of`): `s` has exactly one
/// `sh:class C` and a node shape with `sh:targetClass C` carries `sh:in`.
/// Several such shapes: the first by IRI (a `Graph` has no order). A keyed
/// `one of` (Raft emits `sh:sparql`, no `sh:in`) and a bare `sh:node` with no
/// `sh:class` stay as they are.
fn closed_in<'g>(g: &'g Graph, s: NamedOrBlankNodeRef<'g>) -> Option<TermRef<'g>> {
    let mut cs = g.objects_for_subject_predicate(s, sh::CLASS);
    let TermRef::NamedNode(c) = cs.next()? else { return None };
    if cs.next().is_some() {
        return None;
    }
    let mut shapes: Vec<_> = g
        .subjects_for_predicate_object(sh::TARGET_CLASS, c)
        .filter(|n| g.object_for_subject_predicate(*n, sh::IN).is_some())
        .collect();
    shapes.sort_by_key(|n| n.to_string());
    g.object_for_subject_predicate(*shapes.first()?, sh::IN)
}

/// Raft's `string`: `sh:or ( [ sh:datatype xsd:string ] [ sh:datatype rdf:langString ] )`,
/// in that order, members holding only `sh:datatype`. Read as the plain
/// `xsd:string` field it was before tags (lang editor, union allow-list and
/// S054 unchanged).
// ponytail: order-specific so a written `(rdf:langString or string)` (todo
// 1522: LangString host + `lang_union_plain_string` allow-list) stays a union;
// a hand-written `(string or rdf:langString)` collapses too, same values.
fn is_text_pair(g: &Graph, s: NamedOrBlankNodeRef<'_>) -> R<bool> {
    let Some(head) = g.object_for_subject_predicate(s, sh::OR) else { return Ok(false) };
    let members = read_list(g, head)?;
    let datatype = |t: TermRef<'_>| {
        let m = subject(t)?;
        (g.triples_for_subject(m).count() == 1).then(|| g.object_for_subject_predicate(m, sh::DATATYPE)).flatten()
    };
    Ok(matches!(
        members.as_slice(),
        [a, b] if matches!(datatype(*a), Some(TermRef::NamedNode(n)) if n.as_str() == xsd::STRING)
            && datatype(*b) == Some(rdf::LANG_STRING.into())
    ))
}

fn value_kind<'g>(ctx: &mut Ctx<'g>, s: NamedOrBlankNodeRef<'g>) -> R<ValueKind> {
    let g = ctx.g;
    if let Some(head) = in_list(g, s) {
        let members = read_list(g, head)?
            .into_iter()
            .map(|t| {
                Ok(match t {
                    TermRef::NamedNode(n) => EnumMember {
                        iri: n.as_str().to_owned(),
                        label: lang_map(g, n.into(), rdfs::LABEL),
                        term: None,
                    },
                    t => EnumMember {
                        iri: String::new(),
                        label: LangMap::new(),
                        term: Some(to_term(t)?),
                    },
                })
            })
            .collect::<R<Vec<_>>>()?;
        return Ok(ValueKind::Enum { members });
    }
    if let Some(datatype) = iri(g, s, sh::DATATYPE)? {
        return Ok(ValueKind::Literal { datatype, units: vec![] });
    }
    if let Some(class) = iri(g, s, sh::CLASS)? {
        return Ok(ValueKind::Reference { class });
    }
    // The three early returns above are `check_node`'s exclusion list.
    if let Some(n) = check_node(g, s) {
        // Keep the old Nested path's side effects (capability report on the
        // blank node, cycle guard, node count); drop the empty spec.
        node_spec(ctx, n, false)?;
        return Ok(ValueKind::Unspecified);
    }
    let mut nodes = g
        .objects_for_subject_predicate(s, sh::NODE)
        .collect::<Vec<_>>();
    nodes.sort_by_key(|t| t.to_string());
    if let Some(&t) = nodes.first() {
        let n = subject(t).ok_or_else(|| invalid(s, sh::NODE, format!("{t} is not a shape")))?;
        return Ok(ValueKind::Nested {
            spec: Box::new(node_spec(ctx, n, false)?),
        });
    }
    if is_text_pair(g, s)? {
        return Ok(ValueKind::Literal { datatype: xsd::STRING.into(), units: vec![] });
    }
    if let Some(op) = union_op(g, s)
        && let Some(head) = g.object_for_subject_predicate(s, op)
    {
        return union_kind(ctx, s, head, op);
    }
    match g.object_for_subject_predicate(s, sh::NODE_KIND) {
        Some(TermRef::NamedNode(k)) if k == sh::IRI || k == sh::BLANK_NODE_OR_IRI => {
            Ok(ValueKind::Reference {
                class: String::new(),
            })
        }
        _ => Ok(ValueKind::Unspecified),
    }
}

/// `sh:or` / `sh:xone` (`op`) at `head` → `Union`, members in list order.
/// Literal / Reference / Enum members are kept. Inside `sh:or`, a member that
/// is a non-exclusive union is flattened (a `sh:name` on that wrapper is
/// dropped); any other nested union is unsupported (`xone(xone(A,B),C)` is
/// not `xone(A,B,C)`). Label: member `sh:name`, else `rdfs:label` of its
/// `sh:class`, via `resolve_label` with no local-name fallback; `labels` is
/// kept only if one is non-empty. A check-only member ([`check_node`],
/// Raft's `[sh:node [sh:sparql]]`) is dropped ONLY when every other
/// member is an xsd duration-family literal (Raft's `duration`; `deep_sparql`
/// reports its check). Anything else (Unspecified, other Nested, check-only
/// elsewhere, empty list) → `Err(UnsupportedUnion)`. One member → its kind.
/// `Cycle` / `TooDeep` propagate.
fn union_kind<'g>(
    ctx: &mut Ctx<'g>,
    s: NamedOrBlankNodeRef<'g>,
    head: TermRef<'g>,
    op: NamedNodeRef<'static>,
) -> R<ValueKind> {
    let g = ctx.g;
    let exclusive = op == sh::XONE;
    let (mut kinds, mut labels, mut check_only) = (Vec::new(), Vec::<LangMap>::new(), false);
    for t in read_list(g, head)? {
        let m = subject(t).ok_or_else(|| invalid(s, op, format!("{t} is not a shape")))?;
        match guarded(ctx, node_id(m), |ctx| value_kind(ctx, m))? {
            ValueKind::Union { kinds: ks, exclusive: false, labels: ls } if !exclusive => {
                labels.extend(if ls.is_empty() { vec![LangMap::new(); ks.len()] } else { ls });
                kinds.extend(ks);
            }
            ValueKind::Unspecified if check_node(g, m).is_some() => check_only = true,
            k @ (ValueKind::Literal { .. } | ValueKind::Reference { .. } | ValueKind::Enum { .. }) => {
                let mut l = resolve_label(g, m, None, &[sh::NAME], "");
                // The arm's own `sh:class`, whatever its kind: a closed concept is an Enum.
                if l.is_empty()
                    && let Some(class) = iri(g, m, sh::CLASS)?
                    && !class.is_empty()
                {
                    l = resolve_label(g, NamedNodeRef::new_unchecked(&class).into(), None, &[rdfs::LABEL], "");
                }
                labels.push(l);
                kinds.push(k);
            }
            _ => return Err(DeriveError::UnsupportedUnion),
        }
    }
    let durations = kinds.iter().all(|k| {
        matches!(k, ValueKind::Literal { datatype, .. } if xsd::DURATION_FAMILY.contains(&datatype.as_str()))
    });
    if kinds.is_empty() || (check_only && !durations) {
        return Err(DeriveError::UnsupportedUnion);
    }
    if kinds.len() == 1 {
        return Ok(kinds.remove(0));
    }
    if labels.iter().all(LangMap::is_empty) {
        labels.clear();
    }
    Ok(ValueKind::Union { kinds, exclusive, labels })
}

/// Typed constraints, in `Constraint` declaration order.
fn constraints(g: &Graph, s: NamedOrBlankNodeRef<'_>) -> R<Vec<Constraint>> {
    let mut c = Vec::new();
    if let Some(d) = iri(g, s, sh::DATATYPE)? {
        c.push(Constraint::Datatype(d));
    } else if is_text_pair(g, s)? {
        c.push(Constraint::Datatype(xsd::STRING.into()));
    }
    if let Some(p) = lexical(g, s, sh::PATTERN)? {
        c.push(Constraint::Pattern(p));
    }
    if let Some(n) = u32_of(g, s, sh::MIN_LENGTH)? {
        c.push(Constraint::MinLength(n));
    }
    if let Some(n) = u32_of(g, s, sh::MAX_LENGTH)? {
        c.push(Constraint::MaxLength(n));
    }
    type Mk = fn(String) -> Constraint;
    let bounds: [(NamedNodeRef<'_>, Mk); 4] = [
        (sh::MIN_INCLUSIVE, Constraint::MinInclusive),
        (sh::MAX_INCLUSIVE, Constraint::MaxInclusive),
        (sh::MIN_EXCLUSIVE, Constraint::MinExclusive),
        (sh::MAX_EXCLUSIVE, Constraint::MaxExclusive),
    ];
    for (p, mk) in bounds {
        if let Some(v) = lexical(g, s, p)? {
            c.push(mk(v));
        }
    }
    if let Some(head) = in_list(g, s) {
        c.push(Constraint::In(
            read_list(g, head)?
                .into_iter()
                .map(to_term)
                .collect::<R<_>>()?,
        ));
    }
    let mut hv = g
        .objects_for_subject_predicate(s, sh::HAS_VALUE)
        .collect::<Vec<_>>();
    hv.sort_by_key(|t| t.to_string());
    for t in hv {
        c.push(Constraint::HasValue(to_term(t)?));
    }
    c.extend(iris(g, s, sh::CLASS)?.into_iter().map(Constraint::Class));
    let mut named: Vec<String> = g
        .objects_for_subject_predicate(s, sh::NODE)
        .filter_map(|t| match t {
            TermRef::NamedNode(n) => Some(n.as_str().to_owned()),
            _ => None,
        })
        .collect();
    named.sort();
    c.extend(named.into_iter().map(Constraint::Node));
    // README 6c: a check node's sh:sparql → `other` sparql, message only.
    // ponytail: `lexical` takes one sh:message; several language-tagged ones → an arbitrary one wins.
    if let Some(n) = check_node(g, s) {
        let mut js = Vec::new();
        for q in g.objects_for_subject_predicate(n, sh::SPARQL).filter_map(subject) {
            js.push(match lexical(g, q, sh::MESSAGE)? {
                Some(m) => serde_json::json!({ "message": m }).to_string(),
                None => "{}".to_owned(),
            });
        }
        js.sort(); // blank-node labels differ between parses
        c.extend(js.into_iter().map(|json| Constraint::Other { kind: local_name(sh::SPARQL.as_str()).into(), json }));
    }
    Ok(c)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::conflict::ConflictKind;

    const P: &str = "@prefix ex: <http://ex/> . @prefix sh: <http://www.w3.org/ns/shacl#> . \
      @prefix xsd: <http://www.w3.org/2001/XMLSchema#> . @prefix dash: <http://datashapes.org/dash#> . \
      @prefix rdfs: <http://www.w3.org/2000/01/rdf-schema#> . @prefix rdf: <http://www.w3.org/1999/02/22-rdf-syntax-ns#> . \
      @prefix skos: <http://www.w3.org/2004/02/skos/core#> . ";

    fn d(body: &str) -> Result<FormSpec, DeriveError> {
        derive_form_turtle(&format!("{P}{body}"), "http://ex/S")
    }

    fn pred(f: &Field) -> &str {
        match &f.path {
            Path::Predicate { iri, .. } => iri,
            _ => "",
        }
    }

    fn get<'a>(f: &'a FormSpec, p: &str) -> &'a Field {
        f.fields.iter().find(|x| pred(x) == p).unwrap()
    }

    const OWL: &str = "@prefix owl: <http://www.w3.org/2002/07/owl#> . ";

    fn dc(body: &str, c: &str) -> Result<Option<FormSpec>, DeriveError> {
        derive_for_class_turtle(&format!("{P}{OWL}{body}"), c)
    }

    fn paths(f: &FormSpec) -> Vec<&str> {
        f.fields.iter().map(pred).collect()
    }

    fn origins(f: &FormSpec) -> Vec<&str> {
        f.fields
            .iter()
            .map(|x| x.origin_class.as_deref().unwrap())
            .collect()
    }

    #[test]
    fn shape_resolution_subclass_inherits_parent_shape() {
        let f = dc(
            "ex:Employee rdfs:subClassOf ex:Person . \
             ex:PS a sh:NodeShape ; sh:targetClass ex:Person ; sh:name \"Person form\" ; \
               sh:property [ sh:path ex:name ] .",
            "http://ex/Employee",
        )
        .unwrap()
        .unwrap();
        assert_eq!(f.target_class, "http://ex/Employee");
        assert_eq!(f.shapes, ["http://ex/PS"]);
        assert_eq!(origins(&f), ["http://ex/Person"]);
        assert_eq!(f.title, "Employee");
        // implicit class target on the ancestor
        let f = dc(
            "ex:Employee rdfs:subClassOf ex:Person . \
             ex:Person a rdfs:Class, sh:NodeShape ; sh:property [ sh:path ex:name ] .",
            "http://ex/Employee",
        )
        .unwrap()
        .unwrap();
        assert_eq!(origins(&f), ["http://ex/Person"]);
    }

    #[test]
    fn shape_resolution_chain_nearest_first() {
        // shape IRIs sort opposite to lineage, paths too; sh:order equal
        let f = dc(
            "ex:A rdfs:subClassOf ex:B . ex:B rdfs:subClassOf ex:C . \
             ex:Z1 a sh:NodeShape ; sh:targetClass ex:A ; sh:property [ sh:path ex:z ; sh:order 0 ] . \
             ex:Y1 a sh:NodeShape ; sh:targetClass ex:B ; sh:property [ sh:path ex:y ; sh:order 0 ] . \
             ex:X1 a sh:NodeShape ; sh:targetClass ex:C ; sh:property [ sh:path ex:x ; sh:order 0 ] .",
            "http://ex/A",
        )
        .unwrap()
        .unwrap();
        assert_eq!(origins(&f), ["http://ex/A", "http://ex/B", "http://ex/C"]);
        assert_eq!(paths(&f), ["http://ex/z", "http://ex/y", "http://ex/x"]);
    }

    #[test]
    fn shape_resolution_diamond_once() {
        let f = dc(
            "ex:D rdfs:subClassOf ex:B, ex:C . ex:B rdfs:subClassOf ex:A . ex:C rdfs:subClassOf ex:A . \
             ex:SA a sh:NodeShape ; sh:targetClass ex:A ; sh:property [ sh:path ex:fa ] . \
             ex:SB a sh:NodeShape ; sh:targetClass ex:B ; sh:property [ sh:path ex:fb ] . \
             ex:SC a sh:NodeShape ; sh:targetClass ex:C ; sh:property [ sh:path ex:fc ] .",
            "http://ex/D",
        )
        .unwrap()
        .unwrap();
        assert_eq!(f.shapes, ["http://ex/SB", "http://ex/SC", "http://ex/SA"]);
        assert_eq!(origins(&f), ["http://ex/B", "http://ex/C", "http://ex/A"]);
        // direct + inherited target: once, at nearest origin
        let f = dc(
            "ex:D rdfs:subClassOf ex:A . \
             ex:S a sh:NodeShape ; sh:targetClass ex:D, ex:A ; sh:property [ sh:path ex:f ] .",
            "http://ex/D",
        )
        .unwrap()
        .unwrap();
        assert_eq!(f.shapes, ["http://ex/S"]);
        assert_eq!(origins(&f), ["http://ex/D"]);
        // tie-break by bare IRI: .../A before .../A-B
        let f = dc(
            "ex:K rdfs:subClassOf ex:A-B, ex:A . \
             ex:S1 a sh:NodeShape ; sh:targetClass ex:A-B ; sh:property [ sh:path ex:p1 ] . \
             ex:S2 a sh:NodeShape ; sh:targetClass ex:A ; sh:property [ sh:path ex:p2 ] .",
            "http://ex/K",
        )
        .unwrap()
        .unwrap();
        assert_eq!(origins(&f), ["http://ex/A", "http://ex/A-B"]);
    }

    #[test]
    fn shape_resolution_cycle_terminates() {
        let f = dc(
            "ex:A rdfs:subClassOf ex:B . ex:B rdfs:subClassOf ex:A . \
             ex:SA a sh:NodeShape ; sh:targetClass ex:A ; sh:property [ sh:path ex:a ] . \
             ex:SB a sh:NodeShape ; sh:targetClass ex:B ; sh:property [ sh:path ex:b ] .",
            "http://ex/A",
        )
        .unwrap()
        .unwrap();
        assert_eq!(origins(&f), ["http://ex/A", "http://ex/B"]);
        // self-loop
        let f = dc(
            "ex:A rdfs:subClassOf ex:A . \
             ex:SA a sh:NodeShape ; sh:targetClass ex:A ; sh:property [ sh:path ex:a ] .",
            "http://ex/A",
        )
        .unwrap()
        .unwrap();
        assert_eq!(origins(&f), ["http://ex/A"]);
    }

    #[test]
    fn shape_resolution_no_downward_expansion() {
        let r = dc(
            "ex:Employee rdfs:subClassOf ex:Person . \
             ex:ES a sh:NodeShape ; sh:targetClass ex:Employee ; sh:property [ sh:path ex:salary ] .",
            "http://ex/Person",
        )
        .unwrap();
        assert!(r.is_none());
    }

    #[test]
    fn shape_resolution_composed_keeps_ancestor_origin() {
        let f = dc(
            "ex:Employee rdfs:subClassOf ex:Person . \
             ex:ES a sh:NodeShape ; sh:targetClass ex:Employee ; sh:property [ sh:path ex:salary ] . \
             ex:PS a sh:NodeShape ; sh:targetClass ex:Person ; sh:node ex:N ; sh:and ( ex:M ) . \
             ex:N a sh:NodeShape ; sh:property [ sh:path ex:n ] . \
             ex:M a sh:NodeShape ; sh:property [ sh:path ex:m ] .",
            "http://ex/Employee",
        )
        .unwrap()
        .unwrap();
        assert_eq!(
            origins(&f),
            ["http://ex/Employee", "http://ex/Person", "http://ex/Person"]
        );
        assert_eq!(paths(&f), ["http://ex/salary", "http://ex/n", "http://ex/m"]);
    }

    #[test]
    fn shape_resolution_target_beats_composition() {
        let f = derive_for_class_turtle(
            include_str!("../tests/shapes/formol-inherited.ttl"),
            "http://ex.org/P/model#Employee",
        )
        .unwrap()
        .unwrap();
        assert_eq!(
            paths(&f),
            ["http://ex.org/P/model#salary", "http://ex.org/P/model#name"]
        );
        assert_eq!(
            origins(&f),
            ["http://ex.org/P/model#Employee", "http://ex.org/P/model#Person"]
        );
        assert_eq!(
            f.shapes,
            [
                "http://ex.org/P/model#EmployeeShape",
                "http://ex.org/P/model#PersonShape"
            ]
        );
    }

    #[test]
    fn shape_resolution_no_parents() {
        let f = dc(
            "ex:S a sh:NodeShape ; sh:targetClass ex:C ; sh:property [ sh:path ex:p ] .",
            "http://ex/C",
        )
        .unwrap()
        .unwrap();
        assert_eq!(origins(&f), ["http://ex/C"]);
        assert!(
            dc("ex:S a sh:NodeShape ; sh:targetClass ex:C .", "http://ex/Nope")
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn shape_resolution_index_reused() {
        let g = shacl::parse_turtle(&format!(
            "{P}{OWL}ex:E rdfs:subClassOf ex:P . \
             ex:ES a sh:NodeShape ; sh:targetClass ex:E ; sh:property [ sh:path ex:e ] . \
             ex:PS a sh:NodeShape ; sh:targetClass ex:P ; sh:property [ sh:path ex:p ] ."
        ))
        .unwrap();
        let idx = subclass_index(&g);
        for c in ["http://ex/E", "http://ex/P"] {
            let c = NamedNodeRef::new(c).unwrap();
            let a = derive_for_class_in(&g, &idx, c).unwrap();
            assert!(a.is_some());
            assert_eq!(a, derive_for_class(&g, c).unwrap());
        }
    }

    #[test]
    fn shape_resolution_composed_nearest_origin() {
        let f = dc(
            "ex:E rdfs:subClassOf ex:P . \
             ex:ES a sh:NodeShape ; sh:targetClass ex:E ; sh:node ex:Y . \
             ex:Y a sh:NodeShape ; sh:node ex:X ; sh:property [ sh:path ex:y ] . \
             ex:PS a sh:NodeShape ; sh:targetClass ex:P ; sh:node ex:X ; sh:property [ sh:path ex:ps ] . \
             ex:X a sh:NodeShape ; sh:property [ sh:path ex:x ] .",
            "http://ex/E",
        )
        .unwrap()
        .unwrap();
        assert_eq!(f.shapes.iter().filter(|s| *s == "http://ex/X").count(), 1);
        assert_eq!(paths(&f), ["http://ex/y", "http://ex/x", "http://ex/ps"]);
        assert_eq!(origins(&f), ["http://ex/E", "http://ex/E", "http://ex/P"]);
        // flipped: own shape has no composition -> X goes to P
        let f = dc(
            "ex:E rdfs:subClassOf ex:P . \
             ex:ES a sh:NodeShape ; sh:targetClass ex:E ; sh:property [ sh:path ex:e ] . \
             ex:PS a sh:NodeShape ; sh:targetClass ex:P ; sh:node ex:X . \
             ex:X a sh:NodeShape ; sh:property [ sh:path ex:x ] .",
            "http://ex/E",
        )
        .unwrap()
        .unwrap();
        assert_eq!(paths(&f), ["http://ex/e", "http://ex/x"]);
        assert_eq!(origins(&f), ["http://ex/E", "http://ex/P"]);
    }

    #[test]
    fn shape_resolution_own_composes_ancestor_target() {
        // ES first in file so file order cannot help
        let f = dc(
            "ex:ES a sh:NodeShape ; sh:targetClass ex:Employee ; sh:node ex:PS ; \
               sh:property [ sh:path ex:salary ] . \
             ex:Employee rdfs:subClassOf ex:Person . \
             ex:PS a sh:NodeShape ; sh:targetClass ex:Person ; sh:property [ sh:path ex:name ] .",
            "http://ex/Employee",
        )
        .unwrap()
        .unwrap();
        assert_eq!(origins(&f), ["http://ex/Employee", "http://ex/Person"]);
        assert_eq!(f.shapes, ["http://ex/ES", "http://ex/PS"]);
    }

    #[test]
    fn resolve_target_class() {
        let f = dc(
            "ex:S a sh:NodeShape ; sh:targetClass ex:C ; sh:property [ sh:path ex:a ] .",
            "http://ex/C",
        )
        .unwrap()
        .unwrap();
        assert_eq!(f.shapes, ["http://ex/S"]);
        assert_eq!(f.target_class, "http://ex/C");
        assert_eq!(f.fields.len(), 1);
        assert_eq!(f.fields[0].origin_shape.as_deref(), Some("http://ex/S"));
    }

    #[test]
    fn resolve_implicit_class_target() {
        let g1 = "owl:Class rdfs:subClassOf rdfs:Class . \
          ex:C a rdfs:Class, sh:NodeShape ; sh:property [ sh:path ex:a ] . \
          ex:D a owl:Class, sh:NodeShape ; sh:property [ sh:path ex:b ] .";
        let c = dc(g1, "http://ex/C").unwrap().unwrap();
        assert_eq!(paths(&c), ["http://ex/a"]);
        let d = dc(g1, "http://ex/D").unwrap().unwrap();
        assert_eq!(paths(&d), ["http://ex/b"]);
        // No subClassOf declaration: an owl:Class instance is no implicit target.
        let g2 = "ex:E a owl:Class, sh:NodeShape ; sh:property [ sh:path ex:b ] .";
        assert!(dc(g2, "http://ex/E").unwrap().is_none());
    }

    #[test]
    fn resolve_both_ways_once() {
        let f = dc(
            "ex:C a rdfs:Class, sh:NodeShape ; sh:targetClass ex:C ; sh:property [ sh:path ex:a ] .",
            "http://ex/C",
        )
        .unwrap()
        .unwrap();
        assert_eq!(f.shapes.len(), 1);
        assert_eq!(f.fields.len(), 1);
    }

    #[test]
    fn resolve_two_shapes_one_class() {
        let f = dc(
            "ex:S1 a sh:NodeShape ; sh:targetClass ex:C ; sh:property [ sh:path ex:email ] . \
             ex:S2 a sh:NodeShape ; sh:targetClass ex:C ; sh:property [ sh:path ex:email ] , [ sh:path ex:phone ] .",
            "http://ex/C",
        )
        .unwrap()
        .unwrap();
        assert_eq!(f.shapes, ["http://ex/S1", "http://ex/S2"]);
        // Same path across shapes: one field, both contributors.
        assert_eq!(paths(&f), ["http://ex/email", "http://ex/phone"]);
        assert_eq!(get(&f, "http://ex/email").shapes.len(), 2);
        let o: Vec<_> = f.fields.iter().map(|x| x.origin_shape.clone().unwrap()).collect();
        assert_eq!(o, ["http://ex/S1", "http://ex/S2"]);
        let ord: Vec<_> = f.fields.iter().map(|x| x.order).collect();
        assert_eq!(ord, [0, 1]);
    }

    #[test]
    fn resolve_deactivated_excluded() {
        let f = dc(
            "ex:Off a sh:NodeShape ; sh:targetClass ex:C ; sh:deactivated true ; sh:property [ sh:path ex:off ] . \
             ex:On a sh:NodeShape ; sh:targetClass ex:C ; sh:node ex:Dead ; sh:property [ sh:path ex:on ] . \
             ex:Dead a sh:NodeShape ; sh:deactivated true ; sh:property [ sh:path ex:dead ] .",
            "http://ex/C",
        )
        .unwrap()
        .unwrap();
        assert_eq!(f.shapes, ["http://ex/On"]);
        assert_eq!(paths(&f), ["http://ex/on"]);
    }

    #[test]
    fn resolve_sh_node_flattened() {
        let f = dc(
            "ex:Emp a sh:NodeShape ; sh:targetClass ex:Employee ; sh:node ex:Person ; \
               sh:property [ sh:path ex:salary ; sh:order 5 ] . \
             ex:Person a sh:NodeShape ; sh:property [ sh:path ex:name ; sh:order 0 ] .",
            "http://ex/Employee",
        )
        .unwrap()
        .unwrap();
        assert_eq!(f.shapes, ["http://ex/Emp", "http://ex/Person"]);
        assert_eq!(paths(&f), ["http://ex/salary", "http://ex/name"]);
        assert_eq!(f.fields[1].origin_shape.as_deref(), Some("http://ex/Person"));
    }

    #[test]
    fn resolve_sh_and_iri_and_blank() {
        let f = dc(
            "ex:S a sh:NodeShape ; sh:targetClass ex:C ; sh:property [ sh:path ex:s ] ; \
               sh:and ( ex:A [ sh:property [ sh:path ex:b ] ] ) . \
             ex:A sh:property [ sh:path ex:a ] .",
            "http://ex/C",
        )
        .unwrap()
        .unwrap();
        assert_eq!(paths(&f), ["http://ex/s", "http://ex/a", "http://ex/b"]);
        assert_eq!(f.shapes, ["http://ex/S", "http://ex/A"]);
        assert!(f.fields[2].origin_shape.as_deref().unwrap().starts_with("_:"));
    }

    #[test]
    fn resolve_untyped_root_only_and() {
        for body in [
            "ex:S sh:targetClass ex:C ; sh:and ( ex:A ) . ex:A sh:property [ sh:path ex:a ] .",
            "ex:S sh:targetClass ex:C ; sh:node ex:A . ex:A sh:property [ sh:path ex:a ] .",
        ] {
            let f = dc(body, "http://ex/C").unwrap().unwrap();
            assert_eq!(paths(&f), ["http://ex/a"]);
            assert_eq!(f.fields[0].origin_shape.as_deref(), Some("http://ex/A"));
            assert_eq!(f.shapes, ["http://ex/S", "http://ex/A"]);
        }
    }

    #[test]
    fn resolve_nested_composition() {
        let f = dc(
            "ex:S sh:targetClass ex:C ; sh:and ( ex:A ) . \
             ex:A sh:node ex:X ; sh:property [ sh:path ex:a ] . \
             ex:X sh:property [ sh:path ex:x ] .",
            "http://ex/C",
        )
        .unwrap()
        .unwrap();
        assert_eq!(paths(&f), ["http://ex/a", "http://ex/x"]);
    }

    #[test]
    fn resolve_cycle_terminates() {
        let f = dc(
            "ex:A a sh:NodeShape ; sh:targetClass ex:C ; sh:node ex:B ; sh:property [ sh:path ex:a ] . \
             ex:B a sh:NodeShape ; sh:node ex:A ; sh:property [ sh:path ex:b ] .",
            "http://ex/C",
        )
        .unwrap()
        .unwrap();
        assert_eq!(paths(&f), ["http://ex/a", "http://ex/b"]);
        let g = dc(
            "ex:A a sh:NodeShape ; sh:targetClass ex:C ; sh:and ( ex:A ) ; sh:property [ sh:path ex:a ] .",
            "http://ex/C",
        )
        .unwrap()
        .unwrap();
        assert_eq!(paths(&g), ["http://ex/a"]);
    }

    #[test]
    fn resolve_unrelated_class_none() {
        for body in [
            "ex:S a sh:NodeShape ; sh:targetClass ex:C ; sh:property [ sh:path ex:a ] .",
            "ex:S a sh:NodeShape ; sh:targetNode ex:Other ; sh:property [ sh:path ex:a ] .",
            "ex:S a sh:NodeShape ; sh:targetSubjectsOf ex:p ; sh:property [ sh:path ex:a ] .",
        ] {
            assert!(dc(body, "http://ex/Other").unwrap().is_none());
        }
    }

    #[test]
    fn resolve_property_node_still_nested() {
        let f = dc(
            "ex:S a sh:NodeShape ; sh:targetClass ex:C ; sh:property [ sh:path ex:addr ; sh:node ex:Addr ] . \
             ex:Addr a sh:NodeShape ; sh:property [ sh:path ex:street ] .",
            "http://ex/C",
        )
        .unwrap()
        .unwrap();
        assert_eq!(f.shapes, ["http://ex/S"]);
        assert_eq!(f.fields.len(), 1);
        match &f.fields[0].value_kind {
            ValueKind::Nested { spec } => {
                assert_eq!(spec.fields.len(), 1);
                assert!(spec.fields[0].origin_shape.is_none());
            }
            other => panic!("expected Nested, got {other:?}"),
        }
    }

    #[test]
    fn resolve_title_matches_derive_form() {
        let body = "ex:S a sh:NodeShape ; sh:targetClass ex:C ; sh:name \"Cee\"@en ; sh:property [ sh:path ex:a ] .";
        let comb = dc(body, "http://ex/C").unwrap().unwrap();
        assert_eq!(comb.title, d(body).unwrap().title);
        assert_eq!(comb.title, "Cee");
        let bare = dc(
            "ex:S a sh:NodeShape ; sh:targetClass ex:Cc ; sh:property [ sh:path ex:a ] .",
            "http://ex/Cc",
        )
        .unwrap()
        .unwrap();
        assert_eq!(bare.title, "Cc");
    }

    #[test]
    fn resolve_deterministic() {
        let g = shacl::parse_turtle(&format!(
            "{P}ex:B a sh:NodeShape ; sh:targetClass ex:C ; sh:property [ sh:path ex:b ] . \
             ex:A a sh:NodeShape ; sh:targetClass ex:C ; sh:property [ sh:path ex:a ] ."
        ))
        .unwrap();
        let c = NamedNodeRef::new("http://ex/C").unwrap();
        let a = derive_for_class(&g, c).unwrap().unwrap();
        assert_eq!(a, derive_for_class(&g, c).unwrap().unwrap());
        assert_eq!(a.shapes, ["http://ex/A", "http://ex/B"]);
    }

    const LERN: &str = r#"
          ex:G a sh:PropertyGroup ; rdfs:label "Main" ; sh:order 1 .
          ex:A rdfs:label "Ay"@en .
          ex:Addr a sh:NodeShape ; sh:property [ sh:path ex:street ; sh:datatype xsd:string ] .
          ex:S a sh:NodeShape ; sh:targetClass ex:Person ; sh:property
            [ sh:path ex:name ; sh:datatype xsd:string ; sh:name "Name"@en ; sh:description "D" ; sh:order 2 ;
              sh:minCount 1 ; sh:maxCount 1 ; sh:group ex:G ] ,
            [ sh:path ex:status ; sh:order 1.5 ; sh:in ( ex:A "b" "c"@fr ) ] ,
            [ sh:path ex:owner ; sh:class ex:P ] ,
            [ sh:path ex:addr ; sh:node ex:Addr ] ,
            [ sh:path ex:free ; sh:datatype xsd:string ] ."#;

    #[test]
    fn literal_enum_reference_nested() {
        let f = d(LERN).unwrap();
        assert!(f.capabilities.is_empty(), "{:?}", f.capabilities);
        assert_eq!(f.target_class, "http://ex/Person");
        assert_eq!(f.title, "Person");
        assert_eq!(f.shapes, ["http://ex/S"]);
        let names: Vec<_> = f.fields.iter().map(pred).collect();
        // 1.5 before 2, then unordered by IRI.
        assert_eq!(
            names,
            [
                "http://ex/status",
                "http://ex/name",
                "http://ex/addr",
                "http://ex/free",
                "http://ex/owner"
            ]
        );
        for (i, fl) in f.fields.iter().enumerate() {
            assert_eq!(fl.order as usize, i);
            assert_eq!(fl.id, pred(fl));
        }
        let name = &f.fields[1];
        assert_eq!((name.min_count, name.max_count), (1, Some(1)));
        assert_eq!(name.label.get("en").map(String::as_str), Some("Name"));
        assert_eq!(name.description.get("").map(String::as_str), Some("D"));
        assert_eq!(name.group.as_deref(), Some("http://ex/G"));
        assert_eq!(
            name.value_kind,
            ValueKind::Literal {
                datatype: crate::xsd::STRING.into(),
                units: vec![],
            }
        );
        assert_eq!(
            name.constraints,
            [Constraint::Datatype(crate::xsd::STRING.into())]
        );
        assert_eq!(f.groups.len(), 1);
        assert_eq!(
            (
                f.groups[0].label.get("").map(String::as_str),
                f.groups[0].order
            ),
            (Some("Main"), 0)
        );
        let status = &f.fields[0];
        assert_eq!((status.min_count, status.max_count), (0, None)); // optional, multi-valued
        match &status.value_kind {
            ValueKind::Enum { members } => {
                assert_eq!(members[0].iri, "http://ex/A");
                assert_eq!(members[0].label.get("en").map(String::as_str), Some("Ay"));
                assert!(members[0].term.is_none());
                assert_eq!(
                    members[1].term,
                    Some(Term::literal("b", crate::xsd::STRING))
                );
                assert_eq!(members[2].term, Some(Term::lang_literal("c", "fr")));
            }
            k => panic!("{k:?}"),
        }
        assert!(matches!(&status.constraints[..], [Constraint::In(t)] if t.len() == 3));
        assert_eq!(
            get(&f, "http://ex/owner").value_kind,
            ValueKind::Reference {
                class: "http://ex/P".into()
            }
        );
        assert_eq!(
            get(&f, "http://ex/owner").constraints,
            [Constraint::Class("http://ex/P".into())]
        );
        let addr = get(&f, "http://ex/addr");
        match &addr.value_kind {
            ValueKind::Nested { spec } => {
                assert_eq!(spec.shapes, ["http://ex/Addr"]);
                assert_eq!(spec.fields.len(), 1);
            }
            k => panic!("{k:?}"),
        }
        assert_eq!(
            addr.constraints,
            [Constraint::Node("http://ex/Addr".into())]
        );
    }

    #[test]
    fn dash_hints_kept_raw() {
        let f = d(r#"ex:S a sh:NodeShape ; sh:property
          [ sh:path ex:a ; dash:editor dash:TextAreaEditor ; dash:singleLine false ; dash:viewer dash:LabelViewer ;
            dash:composite true ; dash:readOnly true ; sh:severity sh:Warning ] ,
          [ sh:path ex:b ; dash:editor ex:FancyEditor ] ."#)
        .unwrap();
        let a = get(&f, "http://ex/a");
        assert_eq!(a.widget.as_deref(), Some(crate::dash::TEXT_AREA_EDITOR));
        assert_eq!(a.single_line, Some(false));
        assert!(a.composite);
        assert_eq!(
            a.viewer.as_deref(),
            Some("http://datashapes.org/dash#LabelViewer")
        );
        assert_eq!(
            (a.editable, a.severity),
            (Editability::ReadOnly, Severity::Warning)
        );
        let b = get(&f, "http://ex/b");
        assert_eq!(b.widget.as_deref(), Some("http://ex/FancyEditor"));
        assert_eq!(
            (b.single_line, b.composite, b.viewer.as_deref()),
            (None, false, None)
        );
    }

    #[test]
    fn or_class_union_and_float() {
        let f = d(r#"ex:S a sh:NodeShape ; sh:property
          [ sh:path ex:u ; sh:or ( [ sh:class ex:A ] [ sh:class ex:B ] ) ] ,
          [ sh:path ex:f ; sh:or ( [ sh:datatype xsd:double ] [ sh:datatype xsd:float ] ) ] ."#)
        .unwrap();
        let r = |c: &str| ValueKind::Reference { class: c.into() };
        assert_eq!(
            get(&f, "http://ex/u").value_kind,
            ValueKind::union(vec![r("http://ex/A"), r("http://ex/B")])
        );
        let l = |c: &str| ValueKind::Literal {
            datatype: format!("http://www.w3.org/2001/XMLSchema#{c}"),
            units: vec![],
        };
        assert_eq!(
            get(&f, "http://ex/f").value_kind,
            ValueKind::union(vec![l("double"), l("float")])
        );
    }

    #[test]
    fn string_lang_pair_reads_as_string() {
        let f = d(r#"ex:S a sh:NodeShape ; sh:property
          [ sh:path ex:s ; sh:or ( [ sh:datatype xsd:string ] [ sh:datatype rdf:langString ] ) ] ."#)
        .unwrap();
        let p = get(&f, "http://ex/s");
        assert_eq!(p.value_kind, ValueKind::Literal { datatype: xsd::STRING.into(), units: vec![] });
        assert_eq!(p.constraints, vec![Constraint::Datatype(xsd::STRING.into())]);
        assert!(f.capabilities.is_empty(), "{:?}", f.capabilities);
    }

    /// The write gate's tag allow-list: the `string` pair, directly or as a
    /// `list of string` member shape; nothing else.
    #[test]
    fn text_pair_predicates_reads_string_pair() {
        let t = |body: &str| text_pair_predicates(&format!("{P}{body}")).unwrap();
        let pair = "sh:or ( [ sh:datatype xsd:string ] [ sh:datatype rdf:langString ] )";
        assert_eq!(t(&format!("ex:S sh:property [ sh:path ex:s ; {pair} ] .")), BTreeSet::from(["http://ex/s".to_owned()]));
        let list = format!(
            "ex:S sh:property [ sh:path ex:l ; sh:node [ sh:property [ sh:path ( [ sh:zeroOrMorePath rdf:rest ] rdf:first ) ; {pair} ] ] ] ."
        );
        assert_eq!(t(&list), BTreeSet::from(["http://ex/l".to_owned()]));
        for none in [
            "ex:S sh:property [ sh:path ex:s ; sh:or ( [ sh:datatype rdf:langString ] [ sh:datatype xsd:string ] ) ] .",
            "ex:S sh:property [ sh:path ex:s ; sh:datatype xsd:string ] .",
            "ex:S sh:property [ sh:path ex:s ; sh:datatype rdf:langString ] .",
            "ex:S sh:property [ sh:path ex:s ; sh:or ( [ sh:or ( [ sh:datatype xsd:string ] [ sh:datatype rdf:langString ] ) ] [ sh:datatype xsd:integer ] ) ] .",
        ] {
            assert!(t(none).is_empty(), "{none}");
        }
    }

    #[test]
    fn lang_first_pair_stays_union() {
        let f = d(r#"ex:S a sh:NodeShape ; sh:property
          [ sh:path ex:s ; sh:or ( [ sh:datatype rdf:langString ] [ sh:datatype xsd:string ] ) ] ."#)
        .unwrap();
        assert!(matches!(get(&f, "http://ex/s").value_kind, ValueKind::Union { .. }));
    }

    #[test]
    fn depth_limit_and_node_budget() {
        let mut t =
            String::from("ex:S a sh:NodeShape ; sh:property [ sh:path ex:p ; sh:node ex:N0 ] .");
        for i in 0..MAX_NESTING + 2 {
            t.push_str(&format!(
                "ex:N{i} sh:property [ sh:path ex:p ; sh:node ex:N{} ] .",
                i + 1
            ));
        }
        assert!(matches!(d(&t), Err(DeriveError::TooDeep(_))));
        // Diamond chain: 2^20 routes, depth 21 < MAX_NESTING, routes > MAX_NODES.
        let mut t = String::from(
            "ex:S a sh:NodeShape ; sh:property [ sh:path ex:p ; sh:node ex:A0 ], [ sh:path ex:q ; sh:node ex:B0 ] .",
        );
        for i in 0..20 {
            for x in ["A", "B"] {
                t.push_str(&format!(
                    "ex:{x}{i} sh:property [ sh:path ex:p ; sh:node ex:A{n} ], [ sh:path ex:q ; sh:node ex:B{n} ] .",
                    n = i + 1
                ));
            }
        }
        let g = shacl::parse_turtle(&format!("{P}{t}")).unwrap();
        let mut ctx = Ctx::new(&g, BTreeSet::new());
        let start = std::time::Instant::now();
        let r = node_spec(&mut ctx, NamedNodeRef::new("http://ex/S").unwrap().into(), true);
        assert!(matches!(r, Err(DeriveError::TooDeep(_))));
        // The budget stops the walk at the first shape past it: MAX_NODES
        // derivations whatever the depth, not one per route.
        assert_eq!(ctx.nodes, MAX_NODES + 1);
        // Catastrophic guard only: the count above is the "not exponential"
        // check (a 5 s wall clock flaked at 6.2 s in a loaded debug suite).
        assert!(start.elapsed().as_secs() < 60, "{:?}", start.elapsed());
    }

    #[test]
    fn path_limits() {
        let nest = |n: usize| {
            let mut t = String::from("ex:S a sh:NodeShape ; sh:property [ sh:path ");
            for _ in 0..n {
                t.push_str("[ sh:inversePath ");
            }
            t.push_str("ex:p");
            for _ in 0..n {
                t.push_str(" ]");
            }
            t + " ] ."
        };
        assert!(matches!(
            d(&nest(MAX_NESTING + 8)),
            Err(DeriveError::TooDeep(_))
        ));
        assert!(matches!(d(&nest(10_000)), Err(DeriveError::TooDeep(_))));
        // Shared DAG: level i's two sequence members are the same node of level i+1.
        let mut t = String::from("ex:S a sh:NodeShape ; sh:property [ sh:path _:l0 ] .");
        for i in 0..20 {
            t.push_str(&format!(
                "_:l{i} rdf:first _:l{n} ; rdf:rest [ rdf:first _:l{n} ; rdf:rest rdf:nil ] .",
                n = i + 1
            ));
        }
        t.push_str("_:l20 sh:inversePath ex:p .");
        let start = std::time::Instant::now();
        assert!(matches!(d(&t), Err(DeriveError::TooDeep(_))));
        assert!(start.elapsed().as_secs() < 2);
    }

    #[test]
    fn raft_list_field() {
        let f = d(r#"ex:S a sh:NodeShape ; sh:property
          [ sh:path ex:tags ; sh:minCount 1 ; sh:maxCount 1 ;
            sh:node [ sh:property [ sh:path ( [ sh:zeroOrMorePath rdf:rest ] rdf:first ) ; sh:datatype xsd:string ] ] ] ,
          [ sh:path ex:cs ; sh:node [ sh:property [ sh:path ( [ sh:zeroOrMorePath rdf:rest ] rdf:first ) ; sh:class ex:C ] ] ] ,
          [ sh:path ex:plain ; sh:datatype xsd:string ] ."#)
        .unwrap();
        let t = get(&f, "http://ex/tags");
        assert!(t.list);
        assert!(get(&f, "http://ex/cs").list);
        assert!(!get(&f, "http://ex/plain").list, "plain multi-valued field is not a list");
        assert_eq!(
            t.value_kind,
            ValueKind::Literal {
                datatype: crate::xsd::STRING.into(),
                units: vec![],
            }
        );
        assert_eq!((t.min_count, t.max_count), (1, None));
        assert_eq!(
            t.constraints,
            [Constraint::Datatype(crate::xsd::STRING.into())]
        );
        assert_eq!(
            get(&f, "http://ex/cs").value_kind,
            ValueKind::Reference {
                class: "http://ex/C".into()
            }
        );
    }

    #[test]
    fn missing_not_node_shape_bad_iri() {
        assert!(matches!(
            d("ex:Other a sh:NodeShape ."),
            Err(DeriveError::ShapeNotFound(_))
        ));
        assert!(matches!(
            d("ex:S sh:path ex:p ."),
            Err(DeriveError::NotNodeShape(_))
        ));
        assert!(matches!(
            d("ex:S rdfs:label \"x\" ."),
            Err(DeriveError::NotNodeShape(_))
        ));
        assert!(matches!(
            derive_form_turtle(P, "not an iri"),
            Err(DeriveError::Invalid { .. })
        ));
        assert!(matches!(
            derive_form_turtle("ex:S oops", "http://ex/S"),
            Err(DeriveError::Shacl(_))
        ));
    }

    #[test]
    fn nested_without_properties_bad_values_duplicates() {
        let f =
            d("ex:S a sh:NodeShape ; sh:property [ sh:path ex:p ; sh:node [ sh:closed true ] ] .")
                .unwrap();
        assert!(
            matches!(&f.fields[0].value_kind, ValueKind::Nested { spec } if spec.fields.is_empty())
        );
        for bad in [
            r#"sh:minCount "x""#,
            "sh:maxCount -1",
            r#"sh:order "z""#,
            "sh:class \"C\"",
            "dash:singleLine \"maybe\"",
        ] {
            let r = d(&format!(
                "ex:S a sh:NodeShape ; sh:property [ sh:path ex:p ; {bad} ] ."
            ));
            assert!(
                matches!(r, Err(DeriveError::Invalid { .. })),
                "{bad}: {r:?}"
            );
        }
        let f = d(
            "ex:S a sh:NodeShape ; sh:property [ sh:path ex:p ], [ sh:path ex:p ; sh:minCount 1 ] .",
        )
        .unwrap();
        assert_eq!(f.fields.len(), 1);
        assert_eq!(f.fields[0].min_count, 1);
        let r = d(
            "ex:S a sh:NodeShape ; sh:property [ sh:path ex:q ; sh:in _:l ] . _:l rdf:first ex:a ; rdf:rest _:l .",
        );
        assert!(matches!(r, Err(DeriveError::MalformedList { .. })), "{r:?}");
    }

    #[test]
    fn lang_en_preferred_and_deactivated() {
        let f = d(
            r#"ex:S a sh:NodeShape ; rdfs:label "Titre"@fr, "Title"@en ; sh:property
          [ sh:path ex:a ; sh:name "Nom"@fr, "Name"@en ] ,
          [ sh:path ex:off ; sh:deactivated true ] ,
          [ sh:path ex:one ; sh:deactivated "1"^^xsd:boolean ] ."#,
        )
        .unwrap();
        assert_eq!(f.title, "Title");
        let a = get(&f, "http://ex/a");
        assert_eq!(a.label.len(), 2);
        assert_eq!(pick_label(&a.label, "en"), "Name");
        assert!(f.fields.iter().all(|x| pred(x) != "http://ex/off"));
        assert!(f.fields.iter().any(|x| pred(x) == "http://ex/one")); // validator's rule: only "true"
        let g = d("ex:S a sh:NodeShape ; sh:deactivated true ; sh:property [ sh:path ex:a ] .")
            .unwrap();
        assert!(g.fields.is_empty());
        assert_eq!(g.shapes, ["http://ex/S"]);
    }

    #[test]
    fn group_order_then_first_use() {
        let f = d(r#"ex:S a sh:NodeShape ; sh:property
          [ sh:path ex:a ; sh:order 1 ; sh:group ex:U ] ,
          [ sh:path ex:b ; sh:order 2 ; sh:group ex:O ] ,
          [ sh:path ex:c ; sh:order 3 ; sh:group ex:U ] .
          ex:O sh:order 0 ."#)
        .unwrap();
        let ids: Vec<_> = f.groups.iter().map(|g| (g.id.as_str(), g.order)).collect();
        assert_eq!(ids, [("http://ex/O", 0), ("http://ex/U", 1)]);
    }

    #[test]
    fn deterministic_and_serde() {
        let ttl = format!(
            "{P} ex:S a sh:NodeShape ; sh:property [ sh:path ex:a ; sh:in ( ex:A [] ) ], [ sh:path ex:b ; sh:order 1 ], \
             [ sh:path ex:c ; sh:or ( [ sh:class ex:X ] [ sh:node [ sh:property [ sh:path ex:z ] ] ] ) ] ."
        );
        let g = shacl::parse_turtle(&ttl).unwrap();
        let s = NamedNodeRef::new("http://ex/S").unwrap();
        let (x, y) = (derive_form(&g, s).unwrap(), derive_form(&g, s).unwrap());
        assert_eq!(x, y);
        assert_eq!(
            x,
            serde_json::from_str::<FormSpec>(&serde_json::to_string(&x).unwrap()).unwrap()
        );
        // Same text parsed twice: only without a blank sh:in member (fresh bnode ids per parse).
        let plain = format!(
            "{P} ex:S a sh:NodeShape ; sh:property [ sh:path ex:b ; sh:order 1 ], [ sh:path ex:c ], [ sh:path ex:d ] ."
        );
        let a = derive_form_turtle(&plain, "http://ex/S").unwrap();
        assert_eq!(a, derive_form_turtle(&plain, "http://ex/S").unwrap());
        assert_eq!(
            a.fields.iter().map(pred).collect::<Vec<_>>(),
            ["http://ex/b", "http://ex/c", "http://ex/d"]
        );
    }

    fn lm(v: &[(&str, &str)]) -> LangMap {
        v.iter().map(|(k, t)| (k.to_string(), t.to_string())).collect()
    }

    #[test]
    fn label_pref_label_keeps_all_langs_ignores_sh_name() {
        let f = d(r#"ex:S a sh:NodeShape ; sh:property
            [ sh:path ex:a ; skos:prefLabel "Name"@en, "Nom"@fr ; sh:name "Ignored" ] ."#)
        .unwrap();
        assert_eq!(get(&f, "http://ex/a").label, lm(&[("en", "Name"), ("fr", "Nom")]));
    }

    #[test]
    fn label_pref_label_on_property_iri_and_shape_wins() {
        let f = d(r#"
          ex:p skos:prefLabel "IriEn"@en, "IriFr"@fr, ex:NotLiteral .
          ex:q skos:prefLabel "QEn"@en .
          ex:S a sh:NodeShape ; sh:property
            [ sh:path ex:p ; skos:prefLabel "ShapeFr"@fr ; sh:name "N" ] ,
            [ sh:path ex:q ] ."#)
        .unwrap();
        assert_eq!(get(&f, "http://ex/p").label, lm(&[("en", "IriEn"), ("fr", "ShapeFr")]));
        assert_eq!(get(&f, "http://ex/q").label, lm(&[("en", "QEn")]));
    }

    #[test]
    fn label_sh_name_fallback() {
        let f = d(r#"ex:S a sh:NodeShape ; sh:property [ sh:path ex:a ; sh:name "Nom"@fr, "Name" ] ."#)
            .unwrap();
        assert_eq!(get(&f, "http://ex/a").label, lm(&[("", "Name"), ("fr", "Nom")]));
    }

    #[test]
    fn label_local_name_hash_and_slash() {
        let f = d(r#"ex:S a sh:NodeShape ; sh:property
            [ sh:path ex:given ] , [ sh:path <http://ex2#nick> ] ."#)
        .unwrap();
        assert_eq!(get(&f, "http://ex/given").label, lm(&[("", "given")]));
        assert_eq!(get(&f, "http://ex2#nick").label, lm(&[("", "nick")]));
    }

    #[test]
    fn label_node_title() {
        let f = d(r#"ex:Person skos:prefLabel "Personne"@fr, "Person"@en .
          ex:S a sh:NodeShape ; sh:targetClass ex:Person ; sh:property [ sh:path ex:a ] ."#)
        .unwrap();
        assert_eq!(f.label, lm(&[("en", "Person"), ("fr", "Personne")]));
        assert_eq!(f.title, "Person");
        let g = d("ex:S a sh:NodeShape ; sh:property [ sh:path ex:a ] .").unwrap();
        assert_eq!(g.title, "S");
    }

    fn p(f: &FormSpec) -> &Field {
        get(f, "http://ex/p")
    }

    #[test]
    fn merge_cardinality_strictest() {
        let f = d("ex:S a sh:NodeShape ; sh:property \
            [ sh:path ex:p ; sh:minCount 1 ; sh:maxCount 5 ], \
            [ sh:path ex:p ; sh:minCount 2 ; sh:maxCount 3 ] .")
        .unwrap();
        assert_eq!(f.fields.len(), 1);
        assert_eq!((p(&f).min_count, p(&f).max_count), (2, Some(3)));
    }

    #[test]
    fn merge_missing_max_is_unbounded() {
        let f = d("ex:S a sh:NodeShape ; sh:property \
            [ sh:path ex:p ; sh:minCount 1 ], [ sh:path ex:p ; sh:maxCount 4 ] .")
        .unwrap();
        assert_eq!((p(&f).min_count, p(&f).max_count), (1, Some(4)));
        let f = d("ex:S a sh:NodeShape ; sh:property \
            [ sh:path ex:p ; sh:minCount 1 ], [ sh:path ex:p ] .")
        .unwrap();
        assert_eq!((p(&f).min_count, p(&f).max_count), (1, None));
        let f =
            d("ex:S a sh:NodeShape ; sh:property [ sh:path ex:p ], [ sh:path ex:p ] .").unwrap();
        assert_eq!((p(&f).min_count, p(&f).max_count), (0, None));
    }

    #[test]
    fn merge_labels_first_by_order_with_fallback() {
        let f = d(r#"ex:S a sh:NodeShape ; sh:property
            [ sh:path ex:p ; sh:order 2 ; sh:name "B"@en, "Bé"@fr ; dash:editor dash:TextFieldEditor ],
            [ sh:path ex:p ; sh:order 1 ; sh:name "A"@en ],
            [ sh:path ex:p ; sh:description "D" ; sh:group ex:G ] ."#)
        .unwrap();
        let x = p(&f);
        assert_eq!(x.label.get("en").unwrap(), "A");
        assert_eq!(x.label.get("fr").unwrap(), "Bé");
        assert_eq!(x.description.get("").unwrap(), "D");
        assert_eq!(x.group.as_deref(), Some("http://ex/G"));
        assert_eq!(x.widget.as_deref(), Some(crate::dash::TEXT_FIELD_EDITOR));
    }

    #[test]
    fn merge_constraints_union_dedup() {
        let f = d(r#"ex:S a sh:NodeShape ; sh:property
            [ sh:path ex:p ; sh:order 1 ; sh:datatype xsd:string ; sh:pattern "@" ],
            [ sh:path ex:p ; sh:order 2 ; sh:datatype xsd:string ; sh:maxLength 10 ] ."#)
        .unwrap();
        assert_eq!(
            p(&f).constraints,
            vec![
                Constraint::Datatype(crate::xsd::STRING.into()),
                Constraint::Pattern("@".into()),
                Constraint::MaxLength(10),
            ]
        );
    }

    #[test]
    fn merge_conflicting_datatype_keeps_first() {
        let f = d("ex:S a sh:NodeShape ; sh:property \
            [ sh:path ex:p ; sh:order 1 ; sh:datatype xsd:string ], \
            [ sh:path ex:p ; sh:order 2 ; sh:datatype xsd:integer ] .")
        .unwrap();
        assert_eq!(
            p(&f).value_kind,
            ValueKind::Literal {
                datatype: crate::xsd::STRING.into(),
                units: vec![],
            }
        );
        let dts: Vec<_> = p(&f)
            .constraints
            .iter()
            .filter_map(|c| match c {
                Constraint::Datatype(x) => Some(x.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(
            dts,
            [crate::xsd::STRING, "http://www.w3.org/2001/XMLSchema#integer"]
        );
        let f = d("ex:S a sh:NodeShape ; sh:property \
            [ sh:path ex:p ; sh:order 1 ; sh:class ex:A ], \
            [ sh:path ex:p ; sh:order 2 ; sh:class ex:B ] .")
        .unwrap();
        assert_eq!(
            p(&f).value_kind,
            ValueKind::Reference {
                class: "http://ex/A".into()
            }
        );
        assert!(p(&f).constraints.contains(&Constraint::Class("http://ex/A".into())));
        assert!(p(&f).constraints.contains(&Constraint::Class("http://ex/B".into())));
    }

    #[test]
    fn merge_min_over_max_kept() {
        let f = d("ex:S a sh:NodeShape ; sh:property \
            [ sh:path ex:p ; sh:minCount 3 ], [ sh:path ex:p ; sh:maxCount 1 ] .")
        .unwrap();
        assert_eq!((p(&f).min_count, p(&f).max_count), (3, Some(1)));
        assert!(p(&f).unsatisfiable);
    }

    fn dcheck(body: &str) -> (FormSpec, Vec<MergeConflict>) {
        let g = shacl::parse_turtle(&format!("{P}{body}")).unwrap();
        derive_form_checked(&g, NamedNodeRef::new("http://ex/S").unwrap()).unwrap()
    }

    fn kinds(c: &[MergeConflict]) -> Vec<conflict::ConflictKind> {
        c.iter().map(|x| x.kind).collect()
    }

    #[test]
    fn conflict_none_control() {
        for body in [
            "ex:S a sh:NodeShape ; sh:property [ sh:path ex:p ; sh:in (ex:a ex:b) ], [ sh:path ex:p ; sh:in (ex:b ex:c) ] .",
            "ex:S a sh:NodeShape ; sh:property [ sh:path ex:p ; sh:minCount 1 ; sh:maxCount 2 ] .",
            "ex:S a sh:NodeShape ; sh:property [ sh:path ex:p ; sh:hasValue ex:a ] .",
            "ex:S a sh:NodeShape ; sh:property [ sh:path ex:p ; sh:in (ex:a ex:b) ] .",
            "ex:S a sh:NodeShape ; sh:property [ sh:path ex:p ; sh:datatype xsd:int ], [ sh:path ex:p ; sh:datatype xsd:integer ] .",
        ] {
            let (f, c) = dcheck(body);
            assert!(c.is_empty(), "{body}: {c:?}");
            assert!(!p(&f).unsatisfiable);
        }
    }

    #[test]
    fn conflict_disjoint_in() {
        let (f, c) = dcheck(r#"ex:S a sh:NodeShape ; sh:property
            [ sh:path ex:p ; sh:in ( "1"^^xsd:integer ) ], [ sh:path ex:p ; sh:in ( "1" ) ] ."#);
        assert_eq!(kinds(&c), vec![conflict::ConflictKind::DisjointIn]);
        assert!(p(&f).unsatisfiable);
    }

    #[test]
    fn conflict_min_over_max() {
        let (f, c) = dcheck("ex:S a sh:NodeShape ; sh:property \
            [ sh:path ex:p ; sh:minCount 3 ], [ sh:path ex:p ; sh:maxCount 1 ] .");
        assert_eq!(kinds(&c), vec![conflict::ConflictKind::MinOverMax]);
        assert_eq!(c[0].parts.len(), 2);
        assert_eq!(c[0].path, "http://ex/p");
        assert_eq!(c[0].node_shape, "http://ex/S");
        assert!(p(&f).unsatisfiable);
        assert_eq!((p(&f).min_count, p(&f).max_count), (3, Some(1)));
    }

    #[test]
    fn conflict_min_over_max_single_shape() {
        let (_, c) = dcheck("ex:S a sh:NodeShape ; sh:property [ sh:path ex:p ; sh:minCount 2 ; sh:maxCount 1 ] .");
        assert_eq!(c.len(), 1);
        assert_eq!(c[0].shapes().len(), 1);
    }

    #[test]
    fn conflict_missing_max_unbounded() {
        let (_, c) = dcheck("ex:S a sh:NodeShape ; sh:property [ sh:path ex:p ; sh:minCount 5 ] .");
        assert!(c.is_empty());
    }

    #[test]
    fn conflict_datatype() {
        let (_, c) = dcheck("ex:S a sh:NodeShape ; sh:property \
            [ sh:path ex:p ; sh:datatype xsd:string ], [ sh:path ex:p ; sh:datatype xsd:integer ] .");
        assert_eq!(kinds(&c), vec![conflict::ConflictKind::Datatype]);
        assert_eq!(c[0].shapes().len(), 2);
        let (_, c) = dcheck("ex:S a sh:NodeShape ; sh:property \
            [ sh:path ex:p ; sh:datatype xsd:integer ], [ sh:path ex:p ; sh:datatype xsd:int ] .");
        assert!(c.is_empty());
    }

    #[test]
    fn conflict_datatype_table() {
        use conflict::datatype_compatible as k;
        let x = |s: &str| format!("http://www.w3.org/2001/XMLSchema#{s}");
        assert!(k(&x("byte"), &x("decimal")));
        assert!(k(&x("decimal"), &x("byte")));
        assert!(k(&x("int"), &x("int")));
        assert!(k(&x("NCName"), &x("string")));
        assert!(!k(&x("int"), &x("unsignedInt")));
        assert!(!k(&x("string"), &x("integer")));
        assert!(!k("http://www.w3.org/1999/02/22-rdf-syntax-ns#langString", &x("string")));
    }

    #[test]
    fn conflict_has_value_not_in() {
        let (_, c) = dcheck("ex:S a sh:NodeShape ; sh:property \
            [ sh:path ex:p ; sh:in (ex:A ex:B) ], [ sh:path ex:p ; sh:hasValue ex:C ] .");
        assert_eq!(kinds(&c), vec![conflict::ConflictKind::HasValueNotInList]);
        assert_eq!(c[0].shapes().len(), 2);
        let (_, c) = dcheck("ex:S a sh:NodeShape ; sh:property \
            [ sh:path ex:p ; sh:in (ex:A ex:B) ], [ sh:path ex:p ; sh:hasValue ex:A ] .");
        assert!(c.is_empty());
    }

    #[test]
    fn conflict_has_value_over_max() {
        let two = |m: u32| {
            format!(
                "ex:S a sh:NodeShape ; sh:property [ sh:path ex:p ; sh:hasValue ex:A ], \
                 [ sh:path ex:p ; sh:hasValue ex:B ], [ sh:path ex:p ; sh:maxCount {m} ] ."
            )
        };
        assert_eq!(kinds(&dcheck(&two(1)).1), vec![conflict::ConflictKind::HasValueOverMax]);
        assert!(dcheck(&two(2)).1.is_empty());
        // Deliberate extension: maxCount 0 with one sh:hasValue is unsatisfiable too.
        let (_, c) = dcheck("ex:S a sh:NodeShape ; sh:property [ sh:path ex:p ; sh:hasValue ex:A ; sh:maxCount 0 ] .");
        assert_eq!(kinds(&c), vec![conflict::ConflictKind::HasValueOverMax]);
    }

    #[test]
    fn conflict_multi_shape() {
        let (f, c) = dcheck("ex:S a sh:NodeShape ; sh:property \
            [ sh:path ex:p ; sh:in (ex:a) ; sh:minCount 3 ], \
            [ sh:path ex:p ; sh:in (ex:b) ; sh:maxCount 1 ], \
            [ sh:path ex:p ; sh:in (ex:c) ] .");
        assert_eq!(c.len(), 2, "{c:?}"); // one per kind, not per pair
        let d = c.iter().find(|x| x.kind == conflict::ConflictKind::DisjointIn).unwrap();
        let mut s: Vec<_> = d.shapes().iter().map(|x| x.to_string()).collect();
        s.sort();
        assert_eq!(s, vec!["_:http://ex/p[0]", "_:http://ex/p[1]", "_:http://ex/p[2]"]);
        let mut fs = p(&f).shapes.clone();
        fs.sort();
        assert_eq!(fs, s);
    }

    #[test]
    fn conflict_blank_ids_match_field_shapes() {
        let (f, c) = dcheck("ex:N a sh:PropertyShape ; sh:path ex:p ; sh:minCount 3 . \
            ex:S a sh:NodeShape ; sh:property ex:N, \
            [ sh:path ex:p ; sh:maxCount 1 ], [ sh:path ex:p ; sh:maxCount 2 ] .");
        assert!(!c.is_empty());
        for (id, _) in &c[0].parts {
            assert!(p(&f).shapes.contains(id), "{id}");
        }
        let blanks: BTreeSet<_> = p(&f).shapes.iter().filter(|s| s.starts_with(BLANK_PREFIX)).collect();
        assert_eq!(blanks.len(), 2); // distinct ids: one counter across contributors
        assert!(p(&f).shapes.contains(&"http://ex/N".to_owned()));
    }

    #[test]
    fn conflict_sparql_skipped() {
        let (_, c) = dcheck(r#"ex:S a sh:NodeShape ; sh:property
            [ sh:path ex:p ; sh:in (ex:a) ; sh:sparql [ sh:select "SELECT $this WHERE {}" ] ],
            [ sh:path ex:p ; sh:in (ex:b) ] ."#);
        assert!(c.is_empty(), "{c:?}");
    }

    #[test]
    fn conflict_merge_conflicts_turtle() {
        let ttl = format!(
            "{P}\
            ex:A a sh:NodeShape ; sh:property [ sh:path ex:p ; sh:minCount 3 ], [ sh:path ex:p ; sh:maxCount 1 ] . \
            ex:B a sh:NodeShape ; sh:property [ sh:path ex:p ; sh:minCount 1 ] . \
            ex:C a sh:NodeShape ; sh:node ex:A . \
            ex:D a sh:NodeShape ; sh:deactivated true ; sh:property \
              [ sh:path ex:p ; sh:minCount 3 ], [ sh:path ex:p ; sh:maxCount 1 ] ."
        );
        let c = merge_conflicts_turtle(&ttl).unwrap();
        // ex:C does not inline node-level sh:node into fields: only ex:A reports.
        assert_eq!(c.len(), 1, "{c:?}");
        assert_eq!(c[0].node_shape, "http://ex/A");
        // Blank ranks follow the content tie key, so only the shape of the text is fixed.
        let m = c[0].to_string();
        assert!(m.starts_with("field http://ex/p: minCount 3 (_:http://ex/p["), "{m}");
        assert!(m.contains(") exceeds maxCount 1 (_:http://ex/p["), "{m}");
    }

    #[test]
    fn merge_severity_strictest() {
        for (o1, o2) in [(1, 2), (2, 1)] {
            let f = d(&format!(
                "ex:S a sh:NodeShape ; sh:property \
                [ sh:path ex:p ; sh:order {o1} ; sh:minCount 1 ], \
                [ sh:path ex:p ; sh:order {o2} ; sh:severity sh:Warning ] ."
            ))
            .unwrap();
            assert_eq!(p(&f).severity, Severity::Violation);
        }
        let f = d("ex:S a sh:NodeShape ; sh:property \
            [ sh:path ex:p ; sh:severity sh:Warning ], [ sh:path ex:p ; sh:severity sh:Warning ] .")
        .unwrap();
        assert_eq!(p(&f).severity, Severity::Warning);
        let f = d("ex:S a sh:NodeShape ; sh:property \
            [ sh:path ex:p ; sh:severity sh:Warning ], [ sh:path ex:p ; sh:severity sh:Info ] .")
        .unwrap();
        assert_eq!(p(&f).severity, Severity::Warning);
    }

    #[test]
    fn merge_records_contributors_named_and_blank() {
        let body = "ex:S a sh:NodeShape ; sh:property ex:PA, [ sh:path ex:p ; sh:order 0 ], [ sh:path ex:p ] . \
                    ex:PA sh:path ex:p ; sh:order 1 .";
        let f = d(body).unwrap();
        let want = vec![
            format!("{BLANK_PREFIX}http://ex/p[0]"),
            "http://ex/PA".to_string(),
            format!("{BLANK_PREFIX}http://ex/p[1]"),
        ];
        assert_eq!(p(&f).shapes, want);
        assert_eq!(f, d(body).unwrap()); // stable across parses
        let json = serde_json::to_value(p(&f)).unwrap();
        assert_eq!(json["shapes"], serde_json::json!(want));
        let back: Field = serde_json::from_value(json).unwrap();
        assert_eq!(&back, p(&f));
    }

    #[test]
    fn merge_ordering_and_tie_break() {
        let body = "ex:S a sh:NodeShape ; sh:property \
            [ sh:path ex:c ], [ sh:path ex:b ; sh:order 1 ], \
            [ sh:path ex:a ; sh:order 3 ], [ sh:path ex:a ; sh:order 1 ] . ";
        let f = d(body).unwrap();
        assert_eq!(
            f.fields.iter().map(pred).collect::<Vec<_>>(),
            ["http://ex/a", "http://ex/b", "http://ex/c"]
        );
        assert_eq!(f.fields.iter().map(|x| x.order).collect::<Vec<_>>(), [0, 1, 2]);
        assert_eq!(f, d(body).unwrap());
        let body = "ex:S a sh:NodeShape ; sh:property ex:Z1, ex:A1 . \
            ex:Z1 sh:path ex:p ; sh:order 1 . ex:A1 sh:path ex:p ; sh:order 1 .";
        let f = d(body).unwrap();
        assert_eq!(p(&f).shapes, ["http://ex/A1", "http://ex/Z1"]);
        assert_eq!(f, d(body).unwrap());
    }

    /// The `literal_enum_reference_nested` fixture (single-shape paths only):
    /// that test still passes, and each field, nested ones included, has
    /// exactly its own shape as provenance.
    #[test]
    fn merge_single_shape_unchanged() {
        fn check(spec: &FormSpec) {
            for f in &spec.fields {
                assert_eq!(f.shapes, [format!("{BLANK_PREFIX}{}[0]", f.id)]);
                if let ValueKind::Nested { spec } = &f.value_kind {
                    check(spec);
                }
            }
        }
        let f = d(LERN).unwrap();
        assert!(f.fields.iter().any(|x| matches!(x.value_kind, ValueKind::Nested { .. })));
        check(&f);
    }

    #[test]
    fn merge_nested_keeps_first_spec() {
        let f = d("ex:S a sh:NodeShape ; sh:property \
            [ sh:path ex:addr ; sh:order 2 ; sh:node ex:A2 ], \
            [ sh:path ex:addr ; sh:order 1 ; sh:node ex:A1 ] . \
            ex:A1 a sh:NodeShape ; sh:property [ sh:path ex:street ] . \
            ex:A2 a sh:NodeShape ; sh:property [ sh:path ex:city ] .")
        .unwrap();
        let x = get(&f, "http://ex/addr");
        match &x.value_kind {
            ValueKind::Nested { spec } => assert_eq!(pred(&spec.fields[0]), "http://ex/street"),
            k => panic!("{k:?}"),
        }
        assert!(x.constraints.contains(&Constraint::Node("http://ex/A1".into())));
        assert!(x.constraints.contains(&Constraint::Node("http://ex/A2".into())));
    }

    #[test]
    fn merge_fields_pure() {
        let mk = |id: &str, o: Option<f64>, min: u32, max: Option<u32>, shape: &str| {
            (
                o,
                Field {
                    id: id.into(),
                    path: Path::Predicate {
                        iri: id.into(),
                        inverse: false,
                    },
                    min_count: min,
                    max_count: max,
                    shapes: vec![shape.into()],
                    ..Default::default()
                },
            )
        };
        let input = vec![
            mk("http://ex/b", Some(1.0), 0, None, "http://ex/B1"),
            mk("http://ex/a", Some(2.0), 1, Some(5), "http://ex/A1"),
            mk("http://ex/a", Some(1.0), 2, Some(3), "http://ex/A2"),
            mk("http://ex/c", None, 0, None, "http://ex/C1"),
        ];
        let out = merge_fields(input.clone());
        assert_eq!(
            out.iter().map(|(_, f)| f.id.as_str()).collect::<Vec<_>>(),
            ["http://ex/a", "http://ex/b", "http://ex/c"]
        );
        let a = &out[0].1;
        assert_eq!((a.min_count, a.max_count), (2, Some(3)));
        assert_eq!(a.shapes, ["http://ex/A2", "http://ex/A1"]);
        assert_eq!(out[0].0, Some(1.0));
        let mut rev = input.clone();
        rev.reverse();
        assert_eq!(merge_fields(rev), out);
        let perm = vec![
            input[2].clone(),
            input[3].clone(),
            input[0].clone(),
            input[1].clone(),
        ];
        assert_eq!(merge_fields(perm), out);
    }

    const SEL: &str = r#"[ sh:select "SELECT $this WHERE { }" ]"#;

    fn cap(construct: &str, shape: &str, path: Option<&str>, t: Treatment) -> Capability {
        Capability {
            construct: construct.into(),
            shape: shape.into(),
            path: path.map(Into::into),
            treatment: t,
            reason: None,
        }
    }

    /// Report without shape labels (blank labels change per parse).
    fn proj(f: &FormSpec) -> Vec<(String, Option<String>, Treatment)> {
        f.capabilities
            .iter()
            .map(|c| (c.construct.clone(), c.path.clone(), c.treatment))
            .collect()
    }

    fn p3(c: &str, path: Option<&str>, t: Treatment) -> (String, Option<String>, Treatment) {
        (c.into(), path.map(Into::into), t)
    }

    #[test]
    fn capab_pattern_validated_only() {
        let f = d(r#"ex:S a sh:NodeShape ; sh:property
          [ sh:path ex:code ; sh:datatype xsd:string ; sh:pattern "^[A-Z]+$" ] ."#)
        .unwrap();
        assert_eq!(
            f.capabilities,
            [cap(
                "sh:pattern",
                "http://ex/S",
                Some("<http://ex/code>"),
                Treatment::ValidatedOnly
            )]
        );
        assert_eq!(get(&f, "http://ex/code").editable, Editability::Editable);
        assert!(!f.server_validated_only);
    }

    #[test]
    fn path_label_maps_iris() {
        assert_eq!(path_label("(<http://ex.org/works_with>|^<http://ex.org/works_with>)"), "(works_with | ^works_with)");
        assert_eq!(
            path_label("((^<http://ex.org/works_with_source>/<http://ex.org/works_with_target>)|(^<http://ex.org/works_with_target>/<http://ex.org/works_with_source>))"),
            "((^works_with_source/works_with_target) | (^works_with_target/works_with_source))"
        );
        assert_eq!(path_label("(^<http://ex.org/member_of_target>/<http://ex.org/member_of_source>)"), "(^member_of_target/member_of_source)");
        assert_eq!(path_label("<http://x#p>"), "p");
        assert_eq!(path_label("^(<http://x/a>/<http://x/b>)"), "^(a/b)");
        assert_eq!(path_label("(<http://x/a>)*"), "(a)*");
        assert_eq!(path_label("(<http://x/a"), "(<http://x/a"); // unterminated: kept
    }

    // ex: = http://ex/ in `d()`; the gate text of the same paths (error_map tests).
    const VO_ALT: &str = "[ sh:alternativePath ( ex:works_with [ sh:inversePath ex:works_with ] ) ]";
    const VO_SEQ_ALT: &str = "[ sh:alternativePath ( ( [ sh:inversePath ex:works_with_source ] ex:works_with_target ) ( [ sh:inversePath ex:works_with_target ] ex:works_with_source ) ) ]";
    const VO_CHAIN: &str = "( [ sh:inversePath ex:member_of_target ] ex:member_of_source )";

    #[test]
    fn view_only_ids_equal_gate_text() {
        for (path, gate) in [
            (VO_ALT, "(<http://ex/works_with>|^<http://ex/works_with>)"),
            (VO_SEQ_ALT, "((^<http://ex/works_with_source>/<http://ex/works_with_target>)|(^<http://ex/works_with_target>/<http://ex/works_with_source>))"),
            (VO_CHAIN, "(^<http://ex/member_of_target>/<http://ex/member_of_source>)"),
        ] {
            let f = d(&format!("ex:S a sh:NodeShape ; sh:property [ sh:path {path} ; sh:minCount 1 ] .")).unwrap();
            let ids: Vec<&str> = f.fields.iter().map(|x| x.id.as_str()).collect();
            assert_eq!(ids, [gate], "{path}");
            assert!(f.fields[0].view_only() && f.fields[0].min_count == 1, "{path}");
        }
    }

    #[test]
    fn view_only_label_local_names() {
        for (path, label) in [(VO_ALT, "(works_with | ^works_with)"), (VO_CHAIN, "(^member_of_target/member_of_source)")] {
            let f = d(&format!("ex:S a sh:NodeShape ; sh:property [ sh:path {path} ] .")).unwrap();
            assert_eq!(pick_label(&f.fields[0].label, "en"), label, "{path}");
            let id = f.fields[0].id.clone();
            let f = d(&format!("ex:S a sh:NodeShape ; sh:property [ sh:path {path} ; sh:name \"Colleagues\" ] .")).unwrap();
            assert_eq!(pick_label(&f.fields[0].label, "en"), "Colleagues", "{path}");
            assert_eq!(f.fields[0].id, id, "{path}");
        }
    }

    #[test]
    fn capab_view_only_paths_read_only() {
        // 7.4: every path but `p` / `^p` is a read-only field with one entry;
        // `path_text` only where the IR `Path` cannot express it.
        for (path, construct, shown, plain_seq) in [
            ("[ sh:inversePath ( ex:p ex:q ) ]", "sh:inversePath", "^(<http://ex/p>/<http://ex/q>)", false),
            ("[ sh:inversePath [ sh:oneOrMorePath ex:p ] ]", "sh:inversePath", "^(<http://ex/p>)+", false),
            ("( ex:p ex:q )", "sh:path", "(<http://ex/p>/<http://ex/q>)", true),
            ("( ex:p [ sh:inversePath ex:q ] )", "sh:path", "(<http://ex/p>/^<http://ex/q>)", true),
            ("[ sh:alternativePath ( ex:p ex:q ) ]", "sh:alternativePath", "(<http://ex/p>|<http://ex/q>)", false),
            ("[ sh:zeroOrMorePath ex:p ]", "sh:zeroOrMorePath", "(<http://ex/p>)*", false),
            ("[ sh:oneOrMorePath ex:p ]", "sh:oneOrMorePath", "(<http://ex/p>)+", false),
            ("[ sh:zeroOrOnePath ex:p ]", "sh:zeroOrOnePath", "(<http://ex/p>)?", false),
        ] {
            let f = d(&format!(
                "ex:S a sh:NodeShape ; sh:property [ sh:path {path} ; sh:class ex:A ] , [ sh:path ex:ok ] ."
            ))
            .unwrap();
            let fld = f.fields.iter().find(|x| x.id == shown).unwrap_or_else(|| panic!("{path}: {:?}", f.fields));
            assert_eq!(fld.editable, Editability::ReadOnly, "{path}");
            assert_eq!(fld.path_text.is_none(), plain_seq, "{path}");
            assert_eq!(fld.direct_predicate(), None, "{path}");
            assert_eq!(get(&f, "http://ex/ok").editable, Editability::Editable);
            assert_eq!(
                f.capabilities,
                [cap(construct, "http://ex/S", Some(shown), Treatment::ReadOnlyField)],
                "{path}"
            );
            assert_eq!(f.form_checks().count(), 0, "{path}");
        }
    }

    #[test]
    fn capab_unsupported_property_read_only() {
        // sh:xone is a supported union now; a nested sh:property is not.
        let f = d("ex:S a sh:NodeShape ; sh:property [ sh:path ex:a ; sh:property [ sh:path ex:b ] ] .")
            .unwrap();
        assert_eq!(get(&f, "http://ex/a").editable, Editability::ReadOnly);
        assert_eq!(proj(&f), [p3("sh:property", Some("<http://ex/a>"), Treatment::ReadOnlyField)]);
    }

    #[test]
    fn capab_unsupported_node_form_check() {
        let f = d("ex:S a sh:NodeShape ; sh:xone ( [ sh:class ex:A ] [ sh:class ex:B ] ) ; sh:minCount 1 ; \
             sh:property [ sh:path ex:a ] .")
        .unwrap();
        assert_eq!(
            proj(&f),
            [
                p3("sh:minCount", None, Treatment::FormLevelCheck),
                p3("sh:xone", None, Treatment::FormLevelCheck),
            ]
        );
        assert_eq!(get(&f, "http://ex/a").editable, Editability::Editable);
        assert_eq!(f.form_checks().count(), 2);
    }

    #[test]
    fn capab_sparql_via_and_and_node() {
        let ttl = format!(
            "ex:T sh:sparql {SEL} . ex:U a sh:NodeShape ; sh:sparql {SEL} . \
             ex:S a sh:NodeShape ; sh:targetClass ex:C ; sh:and ( ex:T ) ; sh:property [ sh:path ex:r ; sh:node ex:U ] ."
        );
        let f = d(&ttl).unwrap();
        assert!(f.server_validated_only);
        assert!(f.capabilities.iter().any(|c| c.construct == "sh:sparql" && c.treatment == Treatment::ServerValidatedOnly));
        let c = derive_for_class_turtle(&format!("{P}{ttl}"), "http://ex/C").unwrap().unwrap();
        assert!(c.server_validated_only);
        assert!(
            c.capabilities.iter().any(|x| x.construct == "sh:sparql" && x.shape == "http://ex/T"),
            "{:?}",
            c.capabilities
        );
    }

    #[test]
    fn capab_flag_survives_dedup() {
        let g = Graph::new();
        let mut ctx = Ctx::new(&g, BTreeSet::new());
        for t in [Treatment::ServerValidatedOnly, Treatment::ReadOnlyField] {
            ctx.caps.push(cap("sh:x", "http://ex/S", Some("<http://ex/a>"), t));
        }
        let (caps, any_sparql) = ctx.take_report();
        assert_eq!(caps, [cap("sh:x", "http://ex/S", Some("<http://ex/a>"), Treatment::ReadOnlyField)]);
        assert!(any_sparql);
    }

    #[test]
    fn capab_merged_reports_contributor() {
        let ttl = format!(
            "{P}ex:A a sh:NodeShape ; sh:targetClass ex:C ; sh:property [ sh:path ex:a ; sh:pattern \"x\" ] . \
             ex:B a sh:NodeShape ; sh:targetClass ex:C ; sh:property [ sh:path ex:a ; sh:pattern \"y\" ] ."
        );
        let (f, _) = derive_form_for_types_turtle(&ttl, &["http://ex/C"]).unwrap();
        assert_eq!(f.fields.len(), 1);
        let shapes: Vec<&str> = f.capabilities.iter().map(|c| c.shape.as_str()).collect();
        assert_eq!(shapes, ["http://ex/A", "http://ex/B"]);
        let c = derive_for_class_turtle(&ttl, "http://ex/C").unwrap().unwrap();
        let shapes: Vec<&str> = c.capabilities.iter().map(|c| c.shape.as_str()).collect();
        assert_eq!(shapes, ["http://ex/A", "http://ex/B"]);
    }

    #[test]
    fn capab_dedup_per_key() {
        let f = d("ex:S a sh:NodeShape ; sh:property [ sh:path ex:a ; sh:minLength 1 ] , [ sh:path ex:a ; sh:minLength 2 ] .")
            .unwrap();
        assert_eq!(proj(&f), [p3("sh:minLength", Some("<http://ex/a>"), Treatment::ValidatedOnly)]);
    }

    #[test]
    fn capab_foreign_unknown_construct() {
        let f = d("ex:S a sh:NodeShape ; sh:frobnicate 1 ; \
             sh:property [ sh:path ex:a ; sh:frobnicate 1 ] , [ sh:path ex:b ] .")
        .unwrap();
        assert_eq!(get(&f, "http://ex/a").editable, Editability::ReadOnly);
        assert_eq!(get(&f, "http://ex/b").editable, Editability::Editable);
        assert_eq!(
            proj(&f),
            [
                p3("sh:frobnicate", None, Treatment::FormLevelCheck),
                p3("sh:frobnicate", Some("<http://ex/a>"), Treatment::ReadOnlyField),
            ]
        );
    }

    #[test]
    fn capab_custom_component_server_only() {
        let f = d("ex:CC a sh:ConstraintComponent ; sh:parameter [ sh:path ex:maxWords ] . \
             ex:S a sh:NodeShape ; sh:property [ sh:path ex:a ; ex:maxWords 3 ] .")
        .unwrap();
        assert_eq!(proj(&f), [p3("http://ex/CC", Some("<http://ex/a>"), Treatment::ServerValidatedOnly)]);
        assert!(f.server_validated_only);
        assert_eq!(get(&f, "http://ex/a").editable, Editability::Editable);
    }

    #[test]
    fn capab_custom_component_subclass_server_only() {
        let f = d("ex:CC a ex:MyComponent ; sh:parameter [ sh:path ex:maxWords ] . \
             ex:MyComponent rdfs:subClassOf sh:ConstraintComponent . \
             ex:S a sh:NodeShape ; sh:property [ sh:path ex:a ; ex:maxWords 3 ] .")
        .unwrap();
        assert_eq!(proj(&f), [p3("http://ex/CC", Some("<http://ex/a>"), Treatment::ServerValidatedOnly)]);
        assert!(f.server_validated_only);
        assert_eq!(get(&f, "http://ex/a").editable, Editability::Editable);
    }

    #[test]
    fn inverse_path_field() {
        let f = d("ex:S a sh:NodeShape ; sh:property [ sh:path [ sh:inversePath ex:worksFor ] ; \
             sh:class ex:Person ; sh:minCount 1 ] .")
        .unwrap();
        let [x] = &f.fields[..] else { panic!("{:?}", f.fields) };
        assert_eq!(x.id, "^http://ex/worksFor");
        assert_eq!(x.path, Path::Predicate { iri: "http://ex/worksFor".into(), inverse: true });
        assert_eq!(x.editable, Editability::Editable);
        assert_eq!(x.min_count, 1);
        assert_eq!(x.value_kind, ValueKind::Reference { class: "http://ex/Person".into() });
        assert!(f.capabilities.is_empty(), "{:?}", f.capabilities);
    }

    #[test]
    fn inverse_and_forward_same_predicate_two_fields() {
        let f = d("ex:S a sh:NodeShape ; \
             sh:property [ sh:path ex:p ; sh:class ex:A ] , [ sh:path [ sh:inversePath ex:p ] ; sh:class ex:A ] , \
             [ sh:path [ sh:inversePath ex:p ] ; sh:maxCount 3 ] .")
        .unwrap();
        let ids: Vec<&str> = f.fields.iter().map(|x| x.id.as_str()).collect();
        assert_eq!(ids, ["^http://ex/p", "http://ex/p"]);
        // The two inverse shapes merge into one field, as forward ones do.
        assert_eq!(f.fields[0].max_count, Some(3));
        assert_eq!(f.fields[1].max_count, None);
    }

    #[test]
    fn inverse_literal_kind_read_only() {
        let f = d("ex:S a sh:NodeShape ; sh:property [ sh:path [ sh:inversePath ex:p ] ; sh:datatype xsd:string ] .")
            .unwrap();
        assert_eq!(f.fields[0].editable, Editability::ReadOnly);
        assert_eq!(
            f.capabilities,
            [cap("sh:inversePath", "http://ex/S", Some("^<http://ex/p>"), Treatment::ReadOnlyField)]
        );
    }

    #[test]
    fn inverse_union_of_references_editable() {
        let f = d("ex:S a sh:NodeShape ; sh:property [ sh:path [ sh:inversePath ex:p ] ; \
             sh:or ( [ sh:class ex:A ] [ sh:class ex:B ] ) ] .")
        .unwrap();
        assert_eq!(f.fields[0].editable, Editability::Editable);
        let g = d("ex:S a sh:NodeShape ; sh:property [ sh:path [ sh:inversePath ex:p ] ; \
             sh:or ( [ sh:class ex:A ] [ sh:datatype xsd:string ] ) ] .")
        .unwrap();
        assert_eq!(g.fields[0].editable, Editability::ReadOnly);
    }

    #[test]
    fn inverse_flag_json_default() {
        let f = d("ex:S a sh:NodeShape ; sh:property [ sh:path ex:p ] , [ sh:path [ sh:inversePath ex:p ] ] .").unwrap();
        let json = |id: &str| serde_json::to_string(f.fields.iter().find(|x| x.id == id).unwrap()).unwrap();
        assert!(json("^http://ex/p").contains(r#""inverse":true"#));
        assert!(!json("http://ex/p").contains("inverse"));
        // An old client's (or older server's) JSON has no flag: forward.
        let p: Path = serde_json::from_str(r#"{"kind":"predicate","iri":"http://ex.org/p"}"#).unwrap();
        assert_eq!(p, Path::Predicate { iri: "http://ex.org/p".into(), inverse: false });
    }

    #[test]
    fn capab_node_level_or_closed() {
        let f = d("ex:S a sh:NodeShape ; sh:closed true ; \
             sh:or ( [ sh:class ex:A ] [ sh:class ex:B ] ) ; sh:property [ sh:path ex:a ] .")
        .unwrap();
        assert_eq!(
            f.capabilities,
            [
                cap("sh:closed", "http://ex/S", None, Treatment::FormLevelCheck),
                cap("sh:or", "http://ex/S", None, Treatment::FormLevelCheck),
            ]
        );
        assert_eq!(get(&f, "http://ex/a").editable, Editability::Editable);
    }

    #[test]
    fn capab_sparql_server_only() {
        let svo = Treatment::ServerValidatedOnly;
        let f = d(&format!("ex:S a sh:NodeShape ; sh:sparql {SEL} ; sh:property [ sh:path ex:a ] ."))
            .unwrap();
        assert_eq!(f.capabilities, [cap("sh:sparql", "http://ex/S", None, svo)]);
        assert!(f.server_validated_only);

        let f = d(&format!("ex:S a sh:NodeShape ; sh:property [ sh:path ex:a ; sh:sparql {SEL} ] ."))
            .unwrap();
        assert_eq!(proj(&f), [p3("sh:sparql", Some("<http://ex/a>"), svo)]);
        assert_eq!(get(&f, "http://ex/a").editable, Editability::Editable);
        assert!(f.server_validated_only);

        // Raft: sh:class wins the kind, the sh:node holding sh:sparql is never derived.
        let f = d(&format!(
            "ex:S a sh:NodeShape ; sh:property [ sh:path ex:r ; sh:class ex:C ; sh:node [ sh:sparql {SEL} ] ] ."
        ))
        .unwrap();
        assert!(proj(&f).contains(&p3("sh:sparql", Some("<http://ex/r>"), svo)), "{:?}", f.capabilities);
        let f = d("ex:S a sh:NodeShape ; sh:property [ sh:path ex:r ; sh:class ex:C ; sh:node [ sh:rule [ ] ] ] .")
            .unwrap();
        assert!(proj(&f).contains(&p3("sh:rule", Some("<http://ex/r>"), svo)), "{:?}", f.capabilities);
        assert!(!proj(&f).iter().any(|c| c.0 == "sh:sparql"));

        let f = d(r#"ex:S a sh:NodeShape ; sh:sparql [ sh:deactivated true ; sh:select "SELECT $this WHERE { }" ] ;
             sh:property [ sh:path ex:a ] ."#)
        .unwrap();
        assert!(f.capabilities.is_empty(), "{:?}", f.capabilities);
        let f = d("ex:S a sh:NodeShape ; sh:rule [ ] ; sh:property [ sh:path ex:a ] .").unwrap();
        assert_eq!(f.capabilities, [cap("sh:rule", "http://ex/S", None, svo)]);
        let f = d("ex:S a sh:NodeShape ; sh:sparql \"x\" ; sh:property [ sh:path ex:a ] .").unwrap();
        assert_eq!(f.capabilities, [cap("sh:sparql", "http://ex/S", None, svo)]);
    }

    #[test]
    fn capab_nested_path_and_cycle() {
        let f = d(r#"ex:S a sh:NodeShape ; sh:property [ sh:path ex:addr ; sh:node ex:Addr ] .
             ex:Addr a sh:NodeShape ; sh:property [ sh:path ex:zip ; sh:pattern "x" ] ."#)
        .unwrap();
        assert_eq!(
            f.capabilities,
            [cap(
                "sh:pattern",
                "http://ex/Addr",
                Some("(<http://ex/addr>/<http://ex/zip>)"),
                Treatment::ValidatedOnly
            )]
        );
        match &get(&f, "http://ex/addr").value_kind {
            ValueKind::Nested { spec } => assert!(spec.capabilities.is_empty()),
            k => panic!("{k:?}"),
        }

        let f = d("ex:S a sh:NodeShape ; sh:property [ sh:path ex:p ; sh:node ex:B ] . \
                   ex:B a sh:NodeShape ; sh:property [ sh:path ex:q ; sh:node ex:S ] .")
        .unwrap();
        assert_eq!(
            f.capabilities,
            [cap(
                "sh:node",
                "http://ex/B",
                Some("(<http://ex/p>/<http://ex/q>)"),
                Treatment::ReadOnlyField
            )]
        );
        let p = get(&f, "http://ex/p");
        assert_eq!(p.editable, Editability::Editable);
        match &p.value_kind {
            ValueKind::Nested { spec } => {
                let q = get(spec, "http://ex/q");
                assert_eq!((q.editable, &q.value_kind), (Editability::ReadOnly, &ValueKind::Unspecified));
            }
            k => panic!("{k:?}"),
        }

        let f = d("ex:S sh:property [ sh:path ex:p ; sh:or ( _:b ) ] . _:b sh:or ( _:b ) .").unwrap();
        assert!(proj(&f).contains(&p3("sh:or", Some("<http://ex/p>"), Treatment::ReadOnlyField)));
        assert_eq!(get(&f, "http://ex/p").editable, Editability::ReadOnly);
    }

    #[test]
    fn capab_cycle_degrades_diamond_ok() {
        let f = d("ex:S sh:property [ sh:path ex:p ; sh:or ( _:b ) ] . _:b sh:node _:c . \
               _:c sh:property [ sh:path ex:q ; sh:or ( _:b ) ] .")
        .unwrap();
        assert!(
            proj(&f).iter().any(|c| c.0 == "sh:or" && c.2 == Treatment::ReadOnlyField),
            "{:?}",
            f.capabilities
        );
        let f = d("ex:S a sh:NodeShape ; sh:property [ sh:path ex:a ; sh:node ex:B ], [ sh:path ex:b ; sh:node ex:C ] . \
           ex:B sh:property [ sh:path ex:x ; sh:node ex:D ] . ex:C sh:property [ sh:path ex:y ; sh:node ex:D ] . \
           ex:D sh:property [ sh:path ex:z ; sh:datatype xsd:string ] .")
        .unwrap();
        assert!(f.capabilities.is_empty(), "{:?}", f.capabilities);
    }

    #[test]
    fn capab_supported_shape_empty() {
        let f = d(LERN).unwrap();
        assert!(f.capabilities.is_empty(), "{:?}", f.capabilities);
        assert!(!f.server_validated_only);
    }

    #[test]
    fn capab_deactivated_none() {
        let f = d(&format!(
            r#"ex:S a sh:NodeShape ; sh:property [ sh:path ex:off ; sh:deactivated true ; sh:pattern "x" ] ,
               [ sh:path ex:n ; sh:node ex:N ] .
             ex:N sh:deactivated true ; sh:sparql {SEL} ; sh:closed true ; sh:property [ sh:path ex:z ; sh:pattern "y" ] ."#
        ))
        .unwrap();
        assert!(f.capabilities.is_empty(), "{:?}", f.capabilities);
    }

    #[test]
    fn capab_every_component_classified() {
        use super::capability::{curie, treatment};
        use Treatment as T;
        use shacl::Component;
        for &c in Component::ALL {
            let _ = (treatment(c, true), treatment(c, false));
            assert!(curie(c.predicate()).starts_with("sh:"), "{c:?}");
        }
        assert_eq!(treatment(Component::Pattern, true), Some(T::ValidatedOnly));
        assert_eq!(treatment(Component::QualifiedValueShape, true), Some(T::ValidatedOnly));
        assert_eq!(treatment(Component::And, true), Some(T::ReadOnlyField));
        assert_eq!(treatment(Component::Sparql, true), Some(T::ServerValidatedOnly));
        assert_eq!(treatment(Component::Sparql, false), Some(T::ServerValidatedOnly));
        assert_eq!(treatment(Component::Property, false), None);
        for c in [Component::Datatype, Component::MinCount, Component::Or, Component::Xone] {
            assert_eq!(treatment(c, true), None, "{c:?}");
            assert_eq!(treatment(c, false), Some(T::FormLevelCheck), "{c:?}");
        }
        assert_eq!(curie(Component::QualifiedValueShape.predicate()), "sh:qualifiedValueShape");
    }

    fn xsd_lit(x: &str) -> ValueKind {
        ValueKind::Literal { datatype: format!("{}{x}", xsd::NS), units: vec![] }
    }

    fn en(x: &str) -> LangMap {
        LangMap::from([("en".to_string(), x.to_string())])
    }

    /// One field `ex:p` with `body` on its property shape.
    fn union_field(body: &str) -> (FormSpec, Field) {
        let f = d(&format!("ex:S a sh:NodeShape ; sh:property [ sh:path ex:p ; {body} ] ."))
            .unwrap_or_else(|e| panic!("{body}: {e}"));
        let fld = get(&f, "http://ex/p").clone();
        (f, fld)
    }

    fn assert_degraded(body: &str, op: &str) {
        let (f, fld) = union_field(body);
        assert_eq!(fld.value_kind, ValueKind::Unspecified, "{body}");
        assert_eq!(fld.editable, Editability::ReadOnly, "{body}");
        assert!(
            proj(&f).contains(&p3(op, Some("<http://ex/p>"), Treatment::ReadOnlyField)),
            "{body}: {:?}",
            proj(&f)
        );
    }

    fn no_read_only(f: &FormSpec) -> bool {
        f.capabilities.iter().all(|c| c.treatment != Treatment::ReadOnlyField)
    }

    #[test]
    fn union_or_datatype_and_class() {
        let f = d(r#"ex:Person rdfs:label "Person"@en . ex:S a sh:NodeShape ; sh:property
          [ sh:path ex:u ; sh:or ( [ sh:datatype xsd:string ] [ sh:class ex:Person ] ) ] ."#)
        .unwrap();
        let u = get(&f, "http://ex/u");
        assert_eq!(
            u.value_kind,
            ValueKind::Union {
                kinds: vec![xsd_lit("string"), ValueKind::Reference { class: "http://ex/Person".into() }],
                exclusive: false,
                labels: vec![LangMap::new(), en("Person")],
            }
        );
        assert_eq!(u.editable, Editability::Editable);
        assert!(f.capabilities.is_empty(), "{:?}", f.capabilities);
    }

    #[test]
    fn union_xone_is_exclusive() {
        let (f, u) = union_field(r#"sh:xone ( [ sh:datatype xsd:integer ; sh:name "Number" ] [ sh:class ex:A ] )"#);
        assert_eq!(
            u.value_kind,
            ValueKind::Union {
                kinds: vec![xsd_lit("integer"), ValueKind::Reference { class: "http://ex/A".into() }],
                exclusive: true,
                labels: vec![untagged("Number"), LangMap::new()],
            }
        );
        assert_eq!(u.editable, Editability::Editable);
        assert!(no_read_only(&f), "{:?}", f.capabilities);
        let r = |c: &str| ValueKind::Reference { class: c.into() };
        let (_, u) = union_field("sh:xone ( [ sh:class ex:A ] [ sh:class ex:B ] )");
        assert_eq!(
            u.value_kind,
            ValueKind::Union { kinds: vec![r("http://ex/A"), r("http://ex/B")], exclusive: true, labels: vec![] }
        );
        // Both operators: sh:or wins (union_op).
        let (_, u) = union_field("sh:or ( [ sh:class ex:A ] [ sh:class ex:B ] ) ; sh:xone ( [ sh:class ex:C ] [ sh:class ex:D ] )");
        assert_eq!(u.value_kind, ValueKind::union(vec![r("http://ex/A"), r("http://ex/B")]));
    }

    #[test]
    fn union_nested_or_flattened() {
        let flat = ValueKind::union(vec![
            xsd_lit("string"),
            xsd_lit("integer"),
            ValueKind::Reference { class: "http://ex/A".into() },
        ]);
        let (_, u) = union_field("sh:or ( [ sh:datatype xsd:string ] [ sh:or ( [ sh:datatype xsd:integer ] [ sh:class ex:A ] ) ] )");
        assert_eq!(u.value_kind, flat);
        assert_eq!(u.editable, Editability::Editable);
        // A sh:name on the flattened wrapper is dropped.
        let (_, u) = union_field(r#"sh:or ( [ sh:datatype xsd:string ] [ sh:name "X" ; sh:or ( [ sh:datatype xsd:integer ] [ sh:class ex:A ] ) ] )"#);
        assert_eq!(u.value_kind, flat);
        // xone is not associative: never flattened; a mismatched operator neither.
        assert_degraded("sh:xone ( [ sh:datatype xsd:string ] [ sh:xone ( [ sh:datatype xsd:integer ] [ sh:class ex:A ] ) ] )", "sh:xone");
        assert_degraded("sh:or ( [ sh:datatype xsd:string ] [ sh:xone ( [ sh:datatype xsd:integer ] [ sh:class ex:A ] ) ] )", "sh:or");
        assert_degraded("sh:xone ( [ sh:datatype xsd:string ] [ sh:or ( [ sh:datatype xsd:integer ] [ sh:class ex:A ] ) ] )", "sh:xone");
    }

    #[test]
    fn union_single_member_collapses() {
        let (_, u) = union_field("sh:or ( [ sh:class ex:A ] )");
        assert_eq!(u.value_kind, ValueKind::Reference { class: "http://ex/A".into() });
        assert_eq!(u.editable, Editability::Editable);
        let (_, u) = union_field("sh:xone ( [ sh:datatype xsd:string ] )");
        assert_eq!(u.value_kind, xsd_lit("string"));
        assert_eq!(u.editable, Editability::Editable);
    }

    #[test]
    fn union_unsupported_member_degrades() {
        let (f, u) = union_field("sh:or ( [ sh:datatype xsd:string ] [ sh:node ex:N ] ) ] . ex:N sh:property [ sh:path ex:z");
        assert_eq!(u.value_kind, ValueKind::Unspecified);
        assert_eq!(u.editable, Editability::ReadOnly);
        assert_eq!(proj(&f), [p3("sh:or", Some("<http://ex/p>"), Treatment::ReadOnlyField)]);
        assert_degraded("sh:or ()", "sh:or");
        assert_degraded(r#"sh:or ( [ sh:datatype xsd:string ] [ sh:name "x" ] )"#, "sh:or");
        assert_degraded("sh:xone ( [ sh:datatype xsd:string ] [ sh:node ex:N ] ) ] . ex:N sh:property [ sh:path ex:z", "sh:xone");
        // list-of branch: the union sits on the inner shape, the entry on the field path.
        assert_degraded(
            "sh:node [ sh:property [ sh:path ( [ sh:zeroOrMorePath rdf:rest ] rdf:first ) ; \
               sh:or ( [ sh:datatype xsd:string ] [ sh:node ex:N ] ) ] ] ] . ex:N sh:property [ sh:path ex:z",
            "sh:or",
        );
    }

    #[test]
    fn union_check_only_member_degrades() {
        assert_degraded(&format!("sh:or ( [ sh:datatype xsd:string ] [ sh:node [ sh:sparql {SEL} ] ] )"), "sh:or");
    }

    #[test]
    fn union_all_check_only_degrades() {
        assert_degraded(&format!("sh:or ( [ sh:node [ sh:sparql {SEL} ] ] [ sh:node [ sh:sparql {SEL} ] ] )"), "sh:or");
    }

    #[test]
    fn union_duration_check_member_dropped() {
        let (f, u) = union_field(&format!(
            "sh:or ( [ sh:datatype xsd:duration ] [ sh:datatype xsd:dayTimeDuration ] \
               [ sh:datatype xsd:yearMonthDuration ] [ sh:node [ sh:sparql {SEL} ] ] )"
        ));
        assert_eq!(
            u.value_kind,
            ValueKind::union(vec![xsd_lit("duration"), xsd_lit("dayTimeDuration"), xsd_lit("yearMonthDuration")])
        );
        assert_eq!(u.editable, Editability::Editable);
        assert!(no_read_only(&f), "{:?}", f.capabilities);
        assert!(f.server_validated_only);
    }

    #[test]
    fn quantity_check_node_is_unspecified_with_sparql_other() {
        let (f, u) = union_field(r#"sh:node [ sh:sparql [ sh:message "a Length" ; sh:select "SELECT $this WHERE { }" ] ]"#);
        assert_eq!(u.value_kind, ValueKind::Unspecified);
        assert_eq!(u.constraints, [Constraint::Other { kind: "sparql".into(), json: r#"{"message":"a Length"}"#.into() }]);
        assert_eq!(u.editable, Editability::Editable);
        assert!(f.server_validated_only);
        // exactly one capability entry, on the check node (not the owner)
        assert_eq!(f.capabilities.len(), 1, "{:?}", f.capabilities);
        // no message → {}
        let (_, u) = union_field(&format!("sh:node [ sh:sparql {SEL} ]"));
        assert_eq!(u.constraints, [Constraint::Other { kind: "sparql".into(), json: "{}".into() }]);
    }

    #[test]
    fn check_node_does_not_widen_and_keeps_server_validation() {
        // a NAMED node holding only sh:sparql stays Nested
        let f = d(&format!("ex:S a sh:NodeShape ; sh:property [ sh:path ex:p ; sh:node ex:N ] . ex:N sh:sparql {SEL} ."))
            .unwrap();
        assert!(matches!(get(&f, "http://ex/p").value_kind, ValueKind::Nested { .. }));
        // sh:datatype wins: kind Literal, NO sparql constraint, server validation still reported
        let (f, u) = union_field(&format!("sh:datatype xsd:decimal ; sh:node [ sh:sparql {SEL} ]"));
        assert!(matches!(u.value_kind, ValueKind::Literal { .. }), "{:?}", u.value_kind);
        assert!(u.constraints.iter().all(|c| !matches!(c, Constraint::Other { .. })), "{:?}", u.constraints);
        assert!(f.server_validated_only);
        // unchanged: the owner still reports the node's sh:sparql (deep_sparql, no skip)
        assert!(
            f.capabilities.iter().any(|c| c.construct == "sh:sparql" && c.treatment == Treatment::ServerValidatedOnly),
            "{:?}",
            f.capabilities
        );
        // a check node plus another predicate is not a check node
        let (_, u) = union_field(&format!("sh:node [ sh:closed true ; sh:sparql {SEL} ]"));
        assert!(matches!(u.value_kind, ValueKind::Nested { .. }), "{:?}", u.value_kind);
    }

    #[test]
    fn capab_qualified_stays_editable() {
        let f = d("ex:S a sh:NodeShape ; sh:property [ sh:path ex:p ; sh:class ex:C ; \
             sh:qualifiedValueShape [ sh:class ex:C ] ; sh:qualifiedMinCount 1 ] .")
        .unwrap();
        assert_eq!(proj(&f), [p3("sh:qualifiedValueShape", Some("<http://ex/p>"), Treatment::ValidatedOnly)]);
        assert_eq!(get(&f, "http://ex/p").editable, Editability::Editable);
        assert_eq!(f.capabilities[0].reason, Some(crate::CapabilityReason::NotDisjoint));
        assert!(get(&f, "http://ex/p").slots.is_empty());
    }

    /// `ex:S` with property shapes `qs` on `ex:p` (each `[ sh:path ex:p ; .. ]`)
    /// plus the base `ex:p` property `base`.
    fn qd(base: &str, qs: &[&str]) -> (FormSpec, Vec<MergeConflict>) {
        let qs: Vec<String> = qs.iter().map(|q| format!("[ sh:path ex:p ; {q} ]")).collect();
        dcheck(&format!("ex:S a sh:NodeShape ; sh:property [ sh:path ex:p ; {base} ], {} .", qs.join(", ")))
    }

    const QA: &str = "sh:qualifiedValueShape ex:A ; sh:qualifiedMinCount 1 ; sh:qualifiedMaxCount 1 ; sh:qualifiedValueShapesDisjoint true";
    const QB: &str = "sh:qualifiedValueShape ex:B ; sh:qualifiedMaxCount 2 ; sh:qualifiedValueShapesDisjoint true";

    fn qcaps(f: &FormSpec) -> Vec<&Capability> {
        f.capabilities.iter().filter(|c| c.construct == "sh:qualifiedValueShape").collect()
    }

    #[test]
    fn qualified_one_sided_flag_no_slots_reason_not_disjoint() {
        let (f, c) = qd("sh:class ex:C", &[QA, "sh:qualifiedValueShape ex:B ; sh:qualifiedMaxCount 2"]);
        assert!(get(&f, "http://ex/p").slots.is_empty());
        assert!(c.is_empty());
        let cs = qcaps(&f);
        assert!(!cs.is_empty() && cs.iter().all(|c| c.reason == Some(crate::CapabilityReason::NotDisjoint)));
    }

    #[test]
    fn qualified_two_node_shapes_not_provably_disjoint() {
        let ttl = format!(
            "{P}ex:S1 a sh:NodeShape ; sh:targetClass ex:C1 ; sh:property [ sh:path ex:p ; {QA} ] . \
             ex:S2 a sh:NodeShape ; sh:targetClass ex:C2 ; sh:property [ sh:path ex:p ; {QB} ] ."
        );
        let (f, _) = derive_form_for_types_turtle(&ttl, &["http://ex/C1", "http://ex/C2"]).unwrap();
        assert!(get(&f, "http://ex/p").slots.is_empty());
        let cs = qcaps(&f);
        assert!(!cs.is_empty() && cs.iter().all(|c| c.reason == Some(crate::CapabilityReason::NotProvablyDisjoint)));
    }

    #[test]
    fn qualified_two_node_shapes_one_type_gets_slots() {
        // Same two property shapes under one node shape: siblings cover each other.
        let ttl = format!("{P}ex:S1 a sh:NodeShape ; sh:targetClass ex:C1 ; \
             sh:property [ sh:path ex:p ; {QA} ], [ sh:path ex:p ; {QB} ] .");
        let (f, _) = derive_form_for_types_turtle(&ttl, &["http://ex/C1"]).unwrap();
        assert_eq!(get(&f, "http://ex/p").slots.len(), 3);
        assert!(qcaps(&f).is_empty());
    }

    #[test]
    fn qualified_sparql_shape_validation_only() {
        let (f, _) = dcheck(&format!(
            "ex:S a sh:NodeShape ; sh:property [ sh:path ex:p ; {QA} ], [ sh:path ex:p ; {QB} ] . \
             ex:A sh:sparql [ sh:select \"SELECT $this WHERE {{ }}\" ] ."
        ));
        assert!(get(&f, "http://ex/p").slots.is_empty());
        let cs = qcaps(&f);
        assert!(!cs.is_empty() && cs.iter().all(|c| c.reason == Some(crate::CapabilityReason::Sparql)));
    }

    #[test]
    fn qualified_counts_do_not_touch_totals() {
        let (f, c) = qd("sh:class ex:C ; sh:minCount 1 ; sh:maxCount 5", &[QA, QB]);
        let p = get(&f, "http://ex/p");
        assert!(c.is_empty());
        assert_eq!((p.min_count, p.max_count), (1, Some(5)));
        assert_eq!(p.constraints, [Constraint::Class("http://ex/C".into())]);
        let counts: Vec<_> = p.slots.iter().map(|s| (s.shape.as_deref(), s.min_count, s.max_count)).collect();
        // Other: max 5 - 1; min 1 - (1 + 2) saturates to 0.
        assert_eq!(counts, [(Some("http://ex/A"), 1, Some(1)), (Some("http://ex/B"), 0, Some(2)), (None, 0, Some(4))]);
        assert!(!p.unsatisfiable);
    }

    #[test]
    fn qualified_slotted_field_has_no_qualified_capability() {
        let (f, _) = qd("sh:class ex:C", &[QA, QB]);
        assert!(qcaps(&f).is_empty());
        let s = &get(&f, "http://ex/p").slots;
        assert_eq!(s[0].siblings, ["http://ex/B"]);
        assert_eq!(s[2].label, crate::other_slot_label());
    }

    #[test]
    fn qualified_slot_min_over_own_max() {
        let (f, c) = qd("sh:class ex:C", &["sh:qualifiedValueShape ex:A ; sh:qualifiedMinCount 2 ; sh:qualifiedMaxCount 1 ; sh:qualifiedValueShapesDisjoint true"]);
        assert_eq!(kinds(&c), [ConflictKind::QualifiedMinOverMax]);
        let p = get(&f, "http://ex/p");
        assert!(p.unsatisfiable);
        assert_eq!(p.slots.len(), 2);
    }

    #[test]
    fn qualified_min_sum_over_field_max() {
        let (f, c) = qd("sh:maxCount 1", &[QA, "sh:qualifiedValueShape ex:B ; sh:qualifiedMinCount 1 ; sh:qualifiedValueShapesDisjoint true"]);
        assert_eq!(kinds(&c), [ConflictKind::QualifiedMinOverMax]);
        let p = get(&f, "http://ex/p");
        assert!(p.unsatisfiable && p.slots.iter().all(|s| s.shape.is_some()));
    }

    #[test]
    fn qualified_no_max_slot_other_from_field_only() {
        let (f, _) = qd("sh:minCount 3 ; sh:maxCount 4", &[QA, "sh:qualifiedValueShape ex:B ; sh:qualifiedMinCount 1 ; sh:qualifiedValueShapesDisjoint true"]);
        let other = get(&f, "http://ex/p").slots.last().unwrap().clone();
        assert_eq!((other.shape, other.min_count, other.max_count), (None, 0, Some(2)));
    }

    #[test]
    fn qualified_blank_shape_ids_and_label() {
        let (f, _) = qd("", &["sh:qualifiedValueShape [ sh:class ex:Home ] ; sh:qualifiedMinCount 1 ; sh:qualifiedValueShapesDisjoint true"]);
        let s = &get(&f, "http://ex/p").slots[0];
        assert_eq!(s.shape.as_deref(), Some("_:http://ex/p[q0]"));
        assert_eq!(s.label, crate::untagged("Home"));
    }

    #[test]
    fn capab_property_without_path_reported() {
        let f = d("ex:S a sh:NodeShape ; sh:property [ sh:name \"x\" ] , [ sh:path ex:a ] .").unwrap();
        assert_eq!(f.capabilities, [cap("sh:property", "http://ex/S", None, Treatment::FormLevelCheck)]);
        assert_eq!(paths(&f), ["http://ex/a"]);
    }

    #[test]
    fn capab_and_read_only_length_editable() {
        let f = d("ex:S a sh:NodeShape ; sh:property [ sh:path ex:a ; sh:and ( [ sh:class ex:A ] ) ] , \
             [ sh:path ex:b ; sh:datatype xsd:string ; sh:minLength 2 ] .")
        .unwrap();
        assert_eq!(get(&f, "http://ex/a").editable, Editability::ReadOnly);
        assert_eq!(get(&f, "http://ex/b").editable, Editability::Editable);
        assert_eq!(
            proj(&f),
            [
                p3("sh:and", Some("<http://ex/a>"), Treatment::ReadOnlyField),
                p3("sh:minLength", Some("<http://ex/b>"), Treatment::ValidatedOnly),
            ]
        );
    }

    #[test]
    fn capab_deterministic_order() {
        let t = r#"ex:S a sh:NodeShape ; sh:property [ sh:path ex:b ; sh:order 2 ; sh:pattern "b" ] ,
             [ sh:path ex:a ; sh:order 1 ; sh:pattern "a" ] , [ sh:path ex:a ; sh:minLength 1 ] ."#;
        let one = proj(&d(t).unwrap());
        for _ in 0..8 {
            assert_eq!(proj(&d(t).unwrap()), one);
        }
        let v = Treatment::ValidatedOnly;
        assert_eq!(
            one,
            [
                p3("sh:minLength", Some("<http://ex/a>"), v),
                p3("sh:pattern", Some("<http://ex/a>"), v),
                p3("sh:pattern", Some("<http://ex/b>"), v),
            ]
        );
    }

    #[test]
    fn capab_derive_for_class_reports() {
        let f = dc(
            r#"ex:S a sh:NodeShape ; sh:targetClass ex:C ; sh:property [ sh:path ex:a ; sh:pattern "x" ] ."#,
            "http://ex/C",
        )
        .unwrap()
        .unwrap();
        assert_eq!(proj(&f), [p3("sh:pattern", Some("<http://ex/a>"), Treatment::ValidatedOnly)]);
    }

    #[test]
    fn capab_flattened_node_silent_on_class_path() {
        let ttl = "ex:SP a sh:NodeShape ; sh:property [ sh:path ex:n ] . \
                   ex:SA a sh:NodeShape ; sh:targetClass ex:A ; sh:node ex:SP ; sh:property [ sh:path ex:a ] .";
        let f = dc(ttl, A).unwrap().unwrap();
        assert!(f.capabilities.is_empty(), "{:?}", f.capabilities);
        // The single-shape path does not flatten: still reported.
        assert_eq!(
            d(&ttl.replace("ex:SA a", "ex:S a")).unwrap().capabilities,
            [cap("sh:node", "http://ex/S", None, Treatment::FormLevelCheck)]
        );
        // A property-shape member is not merged: still reported.
        let ttl2 = "ex:SA a sh:NodeShape ; sh:targetClass ex:A ; sh:node [ sh:path ex:x ] ; sh:property [ sh:path ex:a ] .";
        let f = dc(ttl2, A).unwrap().unwrap();
        assert!(f.capabilities.iter().any(|c| c.construct == "sh:node"), "{:?}", f.capabilities);
        assert!(f.capabilities.iter().any(|c| c.construct == crate::SH_NODE), "SH_NODE drifted: {:?}", f.capabilities);
    }

    #[test]
    fn capab_flattened_member_own_construct_still_reported() {
        let f = dc(
            &format!(
                "ex:SP a sh:NodeShape ; sh:sparql {SEL} ; sh:property [ sh:path ex:n ] . \
                 ex:SA a sh:NodeShape ; sh:targetClass ex:A ; sh:node ex:SP ; sh:property [ sh:path ex:a ] ."
            ),
            A,
        )
        .unwrap()
        .unwrap();
        let svo = cap("sh:sparql", "http://ex/SP", None, Treatment::ServerValidatedOnly);
        assert!(f.capabilities.contains(&svo), "{:?}", f.capabilities);
        // SA also gets sh:sparql (reached through sh:node), but no sh:node entry.
        assert!(!f.capabilities.iter().any(|c| c.construct == "sh:node"), "{:?}", f.capabilities);
    }

    // Every node shape is named: blank labels change per parse.
    fn dt(body: &str, cs: &[&str]) -> R<(FormSpec, Vec<MergeConflict>)> {
        derive_form_for_types_turtle(&format!("{P}{OWL}{body}"), cs)
    }

    const A: &str = "http://ex/A";
    const B: &str = "http://ex/B";

    fn groups(f: &FormSpec) -> Vec<(&str, bool, u32)> {
        f.groups.iter().map(|g| (g.id.as_str(), g.class_section, g.order)).collect()
    }

    fn field_groups(f: &FormSpec) -> Vec<&str> {
        f.fields.iter().map(|x| x.group.as_deref().unwrap_or("")).collect()
    }

    #[test]
    fn multi_type_disjoint_classes_two_groups() {
        let (f, c) = dt(
            "ex:SA a sh:NodeShape ; sh:targetClass ex:A ; sh:property [ sh:path ex:a ; sh:order 0 ] . \
             ex:SB a sh:NodeShape ; sh:targetClass ex:B ; sh:property [ sh:path ex:b ; sh:order 5 ] . \
             ex:B rdfs:label \"Bee\" .",
            &[B, A],
        )
        .unwrap();
        assert!(c.is_empty());
        assert_eq!(groups(&f), [(B, true, 0), (A, true, 1)]);
        assert_eq!(pick_label(&f.groups[0].label, ""), "Bee");
        assert_eq!(pick_label(&f.groups[1].label, ""), "A");
        // class-major: B's sh:order 5 still before A's sh:order 0
        assert_eq!(paths(&f), ["http://ex/b", "http://ex/a"]);
        assert_eq!(field_groups(&f), [B, A]);
        assert_eq!(f.target_classes, [B, A]);
        assert_eq!(f.target_class, B);
        assert_eq!(f.shapes, ["http://ex/SB", "http://ex/SA"]);
        assert_eq!(f.fields.iter().map(|x| x.order).collect::<Vec<_>>(), [0, 1]);
    }

    #[test]
    fn multi_type_same_path_compatible_merged() {
        let (f, c) = dt(
            "ex:SA a sh:NodeShape ; sh:targetClass ex:A ; sh:property ex:PA . \
             ex:PA sh:path ex:p ; sh:minCount 1 . \
             ex:SB a sh:NodeShape ; sh:targetClass ex:B ; sh:property ex:PB . \
             ex:PB sh:path ex:p ; sh:maxCount 1 ; sh:datatype xsd:string .",
            &[A, B],
        )
        .unwrap();
        assert!(c.is_empty());
        assert_eq!(f.fields.len(), 1);
        let x = &f.fields[0];
        assert_eq!((x.min_count, x.max_count), (1, Some(1)));
        assert_eq!(x.origin_classes, [A, B]);
        assert_eq!(x.group.as_deref(), Some(A));
        assert_eq!(x.shapes.len(), 2);
        assert_eq!(x.origin_shape.as_deref(), Some("http://ex/SA"));
        assert!(!x.unsatisfiable);
        assert_eq!(groups(&f), [(A, true, 0)]);
    }

    #[test]
    fn multi_type_same_path_conflict_reported() {
        for (pa, pb, kind) in [
            ("sh:in (ex:x ex:y)", "sh:in (ex:z)", ConflictKind::DisjointIn),
            ("sh:minCount 3", "sh:maxCount 1", ConflictKind::MinOverMax),
        ] {
            let (f, c) = dt(
                &format!(
                    "ex:SA a sh:NodeShape ; sh:targetClass ex:A ; sh:property ex:PA . \
                     ex:PA sh:path ex:p ; {pa} . \
                     ex:SB a sh:NodeShape ; sh:targetClass ex:B ; sh:property ex:PB . \
                     ex:PB sh:path ex:p ; {pb} ."
                ),
                &[A, B],
            )
            .unwrap();
            assert_eq!(f.fields.len(), 1);
            assert!(f.fields[0].unsatisfiable);
            assert_eq!(c.len(), 1, "{c:?}");
            assert_eq!(c[0].kind, kind);
            assert_eq!(c[0].path, "http://ex/p");
            assert_eq!(c[0].node_shape, "http://ex/SA");
            assert_eq!(c[0].shapes(), ["http://ex/PA", "http://ex/PB"]);
        }
    }

    #[test]
    fn multi_type_shared_shape_counts_once() {
        let card = "sh:property ex:PP . ex:PP sh:path ex:p ; sh:minCount 1 ; sh:maxCount 1 .";
        let cases = [
            // shared target
            (format!("ex:S a sh:NodeShape ; sh:targetClass ex:A, ex:B ; {card}"), [A, B]),
            // sh:and vs sh:node of one named shape
            (
                format!(
                    "ex:SA a sh:NodeShape ; sh:targetClass ex:A ; sh:and ( ex:Common ) . \
                     ex:SB a sh:NodeShape ; sh:targetClass ex:B ; sh:node ex:Common . \
                     ex:Common a sh:NodeShape ; {card}"
                ),
                [A, B],
            ),
            // subclass: B ⊑ A, both shapes reach the A shape
            (
                format!(
                    "ex:B rdfs:subClassOf ex:A . \
                     ex:SA a sh:NodeShape ; sh:targetClass ex:A ; {card} \
                     ex:SB a sh:NodeShape ; sh:targetClass ex:B ; sh:node ex:SA ."
                ),
                [A, B],
            ),
        ];
        for (ttl, cs) in cases {
            let (f, c) = dt(&ttl, &cs).unwrap();
            assert!(c.is_empty(), "{c:?}");
            assert_eq!(f.fields.len(), 1);
            let x = &f.fields[0];
            assert_eq!(x.shapes, ["http://ex/PP"]);
            assert_eq!((x.min_count, x.max_count), (1, Some(1)));
            assert_eq!(x.origin_classes, [A, B]);
            assert_eq!(x.group.as_deref(), Some(A));
            assert_eq!(groups(&f), [(A, true, 0)], "no empty B section");
        }
        let (f, _) = dt(&format!("ex:S a sh:NodeShape ; sh:targetClass ex:A, ex:B ; {card}"), &[A, B]).unwrap();
        assert_eq!(f.shapes, ["http://ex/S"]);
    }

    #[test]
    fn multi_type_empty_duplicate_and_shapeless() {
        let ttl = "ex:SA a sh:NodeShape ; sh:targetClass ex:A ; sh:property [ sh:path ex:a ] .";
        let (f, c) = dt(ttl, &[]).unwrap();
        assert_eq!(f, FormSpec::default());
        assert!(c.is_empty());
        assert_eq!(dt(ttl, &[A, A]).unwrap(), dt(ttl, &[A]).unwrap());
        let (f, _) = dt(ttl, &[A, "http://ex/Unshaped"]).unwrap();
        assert_eq!(groups(&f), [(A, true, 0)]);
        assert_eq!(f.target_classes, [A, "http://ex/Unshaped"]);
        // no class has a shape: header only
        let (f, c) = dt(ttl, &["http://ex/Unshaped"]).unwrap();
        assert!(f.fields.is_empty() && f.groups.is_empty() && c.is_empty());
        assert_eq!(f.title, "Unshaped");
    }

    #[test]
    fn multi_type_property_group_kept() {
        let (f, _) = dt(
            "ex:G a sh:PropertyGroup ; rdfs:label \"Main\" . \
             ex:SA a sh:NodeShape ; sh:targetClass ex:A ; sh:property [ sh:path ex:a ; sh:group ex:G ] .",
            &[A],
        )
        .unwrap();
        let x = &f.fields[0];
        assert_eq!(x.group.as_deref(), Some(A));
        assert_eq!(x.property_group.as_deref(), Some("http://ex/G"));
        assert_eq!(groups(&f), [(A, true, 0), ("http://ex/G", false, 1)]);
        assert_eq!(pick_label(&f.groups[1].label, ""), "Main");
    }

    #[test]
    fn multi_type_single_class_equals_derive_for_class() {
        let ttl = "ex:G a sh:PropertyGroup . \
             ex:SA a sh:NodeShape ; sh:targetClass ex:A ; sh:name \"Form A\" ; \
               sh:property [ sh:path ex:a ; sh:group ex:G ; sh:pattern \"x\" ] , [ sh:path ex:b ; sh:order 0 ] .";
        let one = dc(ttl, A).unwrap().unwrap();
        let (many, _) = dt(ttl, &[A]).unwrap();
        assert_eq!(many.shapes, one.shapes);
        assert_eq!(many.title, "Form A");
        assert_eq!(many.title, one.title);
        assert_eq!(many.capabilities, one.capabilities);
        let strip = |f: &Field| Field { group: None, property_group: None, origin_classes: vec![], ..f.clone() };
        assert_eq!(
            many.fields.iter().map(strip).collect::<Vec<_>>(),
            one.fields.iter().map(strip).collect::<Vec<_>>()
        );
        let a = get(&one, "http://ex/a");
        assert_eq!(a.group.as_deref(), Some("http://ex/G"));
        assert!(a.property_group.is_none() && a.origin_classes.is_empty());
        assert!(one.target_classes.is_empty() && one.groups.iter().all(|g| !g.class_section));
    }

    #[test]
    fn multi_type_capabilities_kept() {
        let ttl = "ex:SA a sh:NodeShape ; sh:targetClass ex:A ; sh:property [ sh:path ex:a ; sh:pattern \"x\" ] . \
             ex:SB a sh:NodeShape ; sh:targetClass ex:B ; sh:property [ sh:path ex:b ; sh:pattern \"y\" ] .";
        let (f, _) = dt(ttl, &[A, B]).unwrap();
        let caps: Vec<_> = f.capabilities.iter().map(|c| (c.shape.as_str(), c.path.as_deref())).collect();
        assert_eq!(caps, [("http://ex/SA", Some("<http://ex/a>")), ("http://ex/SB", Some("<http://ex/b>"))]);
        let shared = "ex:S a sh:NodeShape ; sh:targetClass ex:A, ex:B ; sh:property [ sh:path ex:a ; sh:pattern \"x\" ] .";
        let (f, _) = dt(shared, &[A, B]).unwrap();
        assert_eq!(f.capabilities.len(), 1);
        assert_eq!(f.capabilities, dc(shared, A).unwrap().unwrap().capabilities);
    }

    #[test]
    fn multi_type_deterministic_and_serde() {
        let ttl = format!(
            "{P}{OWL}ex:G a sh:PropertyGroup . \
             ex:SA a sh:NodeShape ; sh:targetClass ex:A ; \
               sh:property [ sh:path ex:p ; sh:minCount 1 ; sh:group ex:G ] , [ sh:path ex:a ; sh:order 2 ] . \
             ex:SB a sh:NodeShape ; sh:targetClass ex:B ; \
               sh:property [ sh:path ex:p ; sh:maxCount 2 ] , [ sh:path ex:b ; sh:order 1 ] , [ sh:path ex:c ] ."
        );
        let g = shacl::parse_turtle(&ttl).unwrap();
        let cs = [NamedNodeRef::new(B).unwrap(), NamedNodeRef::new(A).unwrap()];
        let one = derive_form_for_types(&g, &cs).unwrap();
        assert_eq!(one, derive_form_for_types(&g, &cs).unwrap());
        let t = derive_form_for_types_turtle(&ttl, &[B, A]).unwrap();
        assert_eq!(t, derive_form_for_types_turtle(&ttl, &[B, A]).unwrap());
        assert_eq!(t, one);
        let spec = one.0;
        let j = serde_json::to_value(&spec).unwrap();
        let back: FormSpec = serde_json::from_value(j.clone()).unwrap();
        assert_eq!(back, spec);
        assert_eq!(serde_json::to_value(&back).unwrap(), j);
        assert_eq!(paths(&spec), ["http://ex/b", "http://ex/c", "http://ex/p", "http://ex/a"]);
        assert_eq!(get(&spec, "http://ex/p").origin_classes, [B, A]);
    }

    fn dv(body: &str) -> Vec<Term> {
        get(&d(&format!("ex:S a sh:NodeShape ; sh:property {body} .")).unwrap(), "http://ex/p").default_value.clone()
    }

    #[test]
    fn default_value_single_typed_literal() {
        assert_eq!(dv("[ sh:path ex:p ; sh:datatype xsd:integer ; sh:defaultValue 5 ]"), [Term::literal("5", crate::xsd::INTEGER)]);
    }

    #[test]
    fn default_value_iri() {
        assert_eq!(dv("[ sh:path ex:p ; sh:class ex:C ; sh:defaultValue ex:c1 ]"), [Term::iri("http://ex/c1")]);
    }

    #[test]
    fn default_value_list_kept_sorted() {
        assert_eq!(
            dv(r#"[ sh:path ex:p ; sh:defaultValue "b", "a" ]"#),
            [Term::literal("a", crate::xsd::STRING), Term::literal("b", crate::xsd::STRING)]
        );
    }

    #[test]
    fn default_value_lang_literal() {
        assert_eq!(dv(r#"[ sh:path ex:p ; sh:defaultValue "chat"@fr ]"#), [Term::lang_literal("chat", "fr")]);
    }

    #[test]
    fn default_value_blank_skipped() {
        assert!(dv("[ sh:path ex:p ; sh:defaultValue [] ]").is_empty());
    }

    #[test]
    fn default_value_merge_first_contributor() {
        let v = dv(r#"[ sh:path ex:p ; sh:order 2 ; sh:defaultValue "late" ], [ sh:path ex:p ; sh:order 1 ; sh:defaultValue "early" ]"#);
        assert_eq!(v, [Term::literal("early", crate::xsd::STRING)]);
    }

    #[test]
    fn default_value_list_of_t() {
        let v = dv(r#"[ sh:path ex:p ; sh:defaultValue "x" ;
            sh:node [ sh:property [ sh:path ( [ sh:zeroOrMorePath rdf:rest ] rdf:first ) ; sh:datatype xsd:string ] ] ]"#);
        assert_eq!(v, [Term::literal("x", crate::xsd::STRING)]);
    }

    #[test]
    fn default_value_absent_no_key() {
        let f = d("ex:S a sh:NodeShape ; sh:property [ sh:path ex:p ; sh:datatype xsd:string ] .").unwrap();
        assert!(!serde_json::to_string(&f).unwrap().contains("default_value"));
    }

    #[test]
    fn co_occurring_class_pairs_two_parents() {
        let g = shacl::parse_turtle(&format!(
            "{P}ex:C rdfs:subClassOf ex:B, ex:A . ex:D rdfs:subClassOf ex:A . ex:E rdfs:subClassOf ex:A, ex:B ."
        ))
        .unwrap();
        let ab = |c: &str| (format!("http://ex/{c}"), A.to_owned(), B.to_owned());
        assert_eq!(co_occurring_class_pairs(&g), [ab("C"), ab("E")]);
    }

    /// Parity with `conflict::der_conflict`: same (kind, path) on the
    /// equivalent IR concepts.
    #[test]
    fn conflict_value_kinds_match_der_conflict() {
        use dolfin_ir::{IrConcept, IrProperty, IrValueType as T};
        let shapes = |b: &str| {
            format!(
                "ex:SA a sh:NodeShape ; sh:targetClass ex:A ; sh:property [ sh:path ex:x ; sh:datatype xsd:integer ] . \
                 ex:SB a sh:NodeShape ; sh:targetClass ex:B ; sh:property [ sh:path ex:x ; {b} ] ."
            )
        };
        let concept = |n: &str, t: T| IrConcept {
            name: n.into(),
            iri: format!("http://ex/{n}"),
            properties: vec![IrProperty {
                name: "x".into(),
                predicate_iri: "http://ex/x".into(),
                value_type: t,
                required: false,
                min_count: 0,
                max_count: None,
                list: false,
                quantity: None,
            }],
            ..Default::default()
        };
        let key = |c: &[MergeConflict]| c.iter().map(|c| (c.kind, c.path.clone())).collect::<Vec<_>>();
        for (b, t, want) in [
            ("sh:datatype xsd:string", T::String, ConflictKind::Datatype),
            ("sh:class ex:C", T::Reference { concept_iri: "http://ex/C".into() }, ConflictKind::ValueKind),
        ] {
            let (_, c) = dt(&shapes(b), &[A, B]).unwrap();
            let ir = conflict::der_conflict(&concept("A", T::Int), &concept("B", t));
            assert_eq!(key(&c), key(&ir), "{b}");
            assert_eq!(key(&c), [(want, "http://ex/x".to_owned())]);
        }
    }

    // ---- node-level sh:or / sh:xone → FormSpec::variants (plan §Step 8) ----

    fn vfields(f: &FormSpec, i: usize) -> Vec<&str> {
        f.variants.as_ref().unwrap().variants[i].fields.iter().map(pred).collect()
    }

    fn vfield<'a>(f: &'a FormSpec, i: usize, p: &str) -> &'a Field {
        f.variants.as_ref().unwrap().variants[i].fields.iter().find(|x| pred(x) == p).unwrap()
    }

    fn vlabels(f: &FormSpec) -> Vec<&str> {
        f.variants.as_ref().unwrap().variants.iter().map(|v| pick_label(&v.label, "")).collect()
    }

    const PAYMENT: &str = r#"ex:S a sh:NodeShape ;
        sh:property [ sh:path ex:amount ; sh:minCount 1 ] ;
        sh:xone (
          [ sh:name "Card" ; sh:property [ sh:path ex:cardNumber ; sh:minCount 1 ] , [ sh:path ex:holder ] ]
          [ sh:name "Bank transfer" ; sh:property [ sh:path ex:iban ; sh:minCount 1 ] , [ sh:path ex:holder ] ]
        ) ."#;

    #[test]
    fn variant_xone_two_blank_members() {
        let f = d(PAYMENT).unwrap();
        let vs = f.variants.as_ref().unwrap();
        assert_eq!(vs.mode, VariantMode::Xone);
        assert_eq!(vlabels(&f), ["Card", "Bank transfer"]);
        assert_eq!(paths(&f), ["http://ex/amount"]);
        assert_eq!(vfields(&f, 0), ["http://ex/cardNumber", "http://ex/holder"]);
        assert_eq!(vfields(&f, 1), ["http://ex/holder", "http://ex/iban"]);
        assert!(!f.capabilities.iter().any(|c| c.construct == "sh:xone"), "{:?}", f.capabilities);
    }

    #[test]
    fn variant_or_labels_fallback() {
        let f = d(r#"ex:S a sh:NodeShape ; sh:property [ sh:path ex:a ] ;
            sh:or ( ex:Named [ sh:node ex:X ] [ sh:class ex:Card ; sh:property [ sh:path ex:c ] ]
                    [ sh:property [ sh:path ex:d ] ] [ sh:node ex:Y ] ) .
            ex:Named sh:name "Named" ; sh:property [ sh:path ex:n ] .
            ex:X rdfs:label "From X" ; sh:property [ sh:path ex:x ] .
            ex:Y sh:property [ sh:path ex:y ] .
            ex:Card rdfs:label "Card class"@en ."#)
        .unwrap();
        assert_eq!(f.variants.as_ref().unwrap().mode, VariantMode::Or);
        assert_eq!(vlabels(&f), ["Named", "From X", "Card class", "Option 4", "Y"]);
        let vs = &f.variants.as_ref().unwrap().variants;
        assert_eq!(vs[2].class.as_deref(), Some("http://ex/Card"));
        assert_eq!(vs[0].class, None);
    }

    #[test]
    fn variant_shared_path_overlay() {
        let f = d(r#"ex:S a sh:NodeShape ;
            sh:property [ sh:path ex:name ; sh:name "Name" ; dash:readOnly true ; sh:severity sh:Warning ; sh:maxCount 3 ] ;
            sh:property [ sh:path ex:name2 ; sh:severity sh:Violation ] ;
            sh:or ( [ sh:property [ sh:path ex:name ; sh:minCount 1 ; sh:pattern "^A" ] ]
                    [ sh:property [ sh:path ex:other ] ] ) ."#)
        .unwrap();
        let v = vfield(&f, 0, "http://ex/name");
        assert_eq!((v.min_count, v.max_count), (1, Some(3)));
        assert!(v.constraints.contains(&Constraint::Pattern("^A".into())));
        assert_eq!(v.editable, Editability::ReadOnly);
        assert_eq!(v.severity, Severity::Violation, "a Warning common field never weakens the variant");
        // The common field stays as declared.
        assert_eq!(get(&f, "http://ex/name").min_count, 0);
        // A path shared by both variants stays once per variant.
        let f = d(PAYMENT).unwrap();
        for i in 0..2 {
            assert_eq!(vfields(&f, i).iter().filter(|p| **p == "http://ex/holder").count(), 1);
        }
    }

    #[test]
    fn variant_overlay_conflict() {
        let (f, c) = dcheck(
            "ex:S a sh:NodeShape ; sh:property [ sh:path ex:p ; sh:maxCount 1 ] ; \
             sh:or ( [ sh:property [ sh:path ex:p ; sh:minCount 2 ] ] [ sh:property [ sh:path ex:q ] ] ) .",
        );
        assert_eq!(kinds(&c), [ConflictKind::MinOverMax]);
        assert!(vfield(&f, 0, "http://ex/p").unsatisfiable);
        assert!(!get(&f, "http://ex/p").unsatisfiable);
        // Same pair outside a variant: same conflict kind (shared tighten / detect).
        let (_, plain) =
            dcheck("ex:S a sh:NodeShape ; sh:property [ sh:path ex:p ; sh:maxCount 1 ] , [ sh:path ex:p ; sh:minCount 2 ] .");
        assert_eq!(kinds(&plain), kinds(&c));
    }

    #[test]
    fn variant_for_class_ancestor_overlay() {
        let body = "ex:B rdfs:subClassOf ex:A . \
            ex:AS a sh:NodeShape ; sh:targetClass ex:A ; sh:property [ sh:path ex:p ; sh:maxCount 1 ] . \
            ex:BS a sh:NodeShape ; sh:targetClass ex:B ; sh:property [ sh:path ex:b ] ; \
              sh:xone ( [ sh:property [ sh:path ex:p ; sh:minCount 1 ] ] [ sh:property [ sh:path ex:q ] ] ) .";
        let f = dc(body, "http://ex/B").unwrap().unwrap();
        let v = vfield(&f, 0, "http://ex/p");
        assert_eq!((v.min_count, v.max_count), (1, Some(1)));
        assert!(v.shapes.iter().collect::<BTreeSet<_>>().len() == v.shapes.len());
        // A conflict with the declaring shape's own field is reported once.
        let g = shacl::parse_turtle(&format!(
            "{P}ex:S a sh:NodeShape ; sh:targetClass ex:C ; sh:property [ sh:path ex:p ; sh:maxCount 1 ] ; \
             sh:xone ( [ sh:property [ sh:path ex:p ; sh:minCount 2 ] ] [ sh:property [ sh:path ex:q ] ] ) ."
        ))
        .unwrap();
        let c = NamedNodeRef::new("http://ex/C").unwrap();
        let (_, conflicts) = derive_form_for_types(&g, &[c]).unwrap();
        assert_eq!(kinds(&conflicts), [ConflictKind::MinOverMax]);
    }

    #[test]
    fn variant_class_tests_not_variants() {
        let f = d("ex:S a sh:NodeShape ; sh:or ( [ sh:class ex:A ] [ sh:class ex:B ] ) ; sh:property [ sh:path ex:a ] .")
            .unwrap();
        assert!(f.variants.is_none());
        let f = d("ex:S a sh:NodeShape ; sh:or ( [ sh:datatype xsd:string ] [ sh:datatype xsd:integer ] ) ; \
                   sh:property [ sh:path ex:a ] .")
        .unwrap();
        assert!(f.variants.is_none());
        assert_eq!(f.capabilities, [cap("sh:or", "http://ex/S", None, Treatment::FormLevelCheck)]);
    }

    #[test]
    fn variant_property_level_or_untouched() {
        let f = d("ex:S a sh:NodeShape ; sh:property [ sh:path ex:a ; \
                   sh:or ( [ sh:class ex:A ] [ sh:class ex:B ] ) ] .")
        .unwrap();
        assert!(f.variants.is_none());
        assert!(matches!(get(&f, "http://ex/a").value_kind, ValueKind::Union { .. }));
    }

    #[test]
    fn variant_degrades() {
        let entry = |f: &FormSpec, c: &str| f.capabilities.iter().any(|x| x.construct == c && x.path.is_none());
        for (body, construct) in [
            // mixed members: one with fields, one class test
            ("sh:or ( [ sh:property [ sh:path ex:p ] ] [ sh:class ex:B ] )", "sh:or"),
            // a member with its own sh:xone
            ("sh:xone ( [ sh:property [ sh:path ex:p ] ; sh:xone ( [ sh:property [ sh:path ex:q ] ] ) ] \
                        [ sh:property [ sh:path ex:r ] ] )", "sh:xone"),
            // two node-level lists
            ("sh:or ( [ sh:property [ sh:path ex:p ] ] ) ; sh:xone ( [ sh:property [ sh:path ex:q ] ] )", "sh:or"),
        ] {
            let f = d(&format!("ex:S a sh:NodeShape ; sh:property [ sh:path ex:a ] ; {body} .")).unwrap();
            assert!(f.variants.is_none(), "{body}");
            assert_eq!(paths(&f), ["http://ex/a"], "{body}");
            assert!(entry(&f, construct), "{body}: {:?}", f.capabilities);
        }
    }

    #[test]
    fn variant_self_reference_degrades() {
        let (f, c) = dcheck(
            "ex:S a sh:NodeShape ; sh:property [ sh:path ex:a ; sh:maxCount 1 ] ; \
             sh:or ( [ sh:property [ sh:path ex:a ; sh:minCount 2 ] ] [ sh:node ex:S ] ) .",
        );
        assert!(f.variants.is_none());
        assert_eq!(f.capabilities, [cap("sh:or", "http://ex/S", None, Treatment::FormLevelCheck)]);
        assert!(c.is_empty(), "no leftovers from the aborted attempt: {c:?}");
    }

    #[test]
    fn variant_in_nested_and_for_class() {
        let body = r#"ex:S a sh:NodeShape ; sh:targetClass ex:C ;
            sh:property [ sh:path ex:pay ; sh:node ex:P ] ;
            sh:xone ( [ sh:property [ sh:path ex:x ] ] [ sh:property [ sh:path ex:y ] ] ) .
            ex:P sh:property [ sh:path ex:amount ] ;
              sh:or ( [ sh:property [ sh:path ex:card ] ] [ sh:property [ sh:path ex:iban ] ] ) ."#;
        let f = d(body).unwrap();
        let ValueKind::Nested { spec } = &get(&f, "http://ex/pay").value_kind else { panic!("not nested") };
        assert_eq!(spec.variants.as_ref().unwrap().mode, VariantMode::Or);
        assert_eq!(vfields(spec, 1), ["http://ex/iban"]);
        assert!(!f.capabilities.iter().any(|c| c.construct == "sh:or" || c.construct == "sh:xone"));
        let f = dc(body, "http://ex/C").unwrap().unwrap();
        assert_eq!(f.variants.as_ref().unwrap().mode, VariantMode::Xone);
        let (f, _) = derive_form_for_types_turtle(&format!("{P}{body}"), &["http://ex/C"]).unwrap();
        assert_eq!(vfields(&f, 0), ["http://ex/x"]);
        assert!(!f.capabilities.iter().any(|c| c.construct == "sh:xone"), "{:?}", f.capabilities);
    }

    #[test]
    fn variant_absent_is_unchanged() {
        let f = d("ex:S a sh:NodeShape ; sh:property [ sh:path ex:a ] .").unwrap();
        assert!(f.variants.is_none());
        assert!(!serde_json::to_string(&f).unwrap().contains("\"variants\""));
    }

    fn cross(kind: IrCrossKind, o: &str) -> IrCrossField {
        IrCrossField { kind, other_property: o.into() }
    }

    fn trip(rel: &str) -> FormSpec {
        d(&format!(
            "ex:S a sh:NodeShape ; sh:targetClass ex:Trip ; sh:property \
               [ sh:path ex:start ; sh:datatype xsd:date ; sh:maxCount 1 ; sh:{rel} ex:end ] , \
               [ sh:path ex:end ; sh:datatype xsd:date ; sh:maxCount 1 ] ."
        ))
        .unwrap()
    }

    #[test]
    fn less_than_derive_lt() {
        let f = trip("lessThan");
        assert_eq!(get(&f, "http://ex/start").cross, [cross(IrCrossKind::LessThan, "http://ex/end")]);
        assert!(get(&f, "http://ex/end").cross.is_empty());
    }

    #[test]
    fn less_than_derive_lte() {
        let f = trip("lessThanOrEquals");
        assert_eq!(get(&f, "http://ex/start").cross, [cross(IrCrossKind::LessThanOrEquals, "http://ex/end")]);
    }

    #[test]
    fn less_than_derive_merge() {
        let f = d("ex:S a sh:NodeShape ; sh:property \
                     [ sh:path ex:start ; sh:lessThan ex:end ] , \
                     [ sh:path ex:start ; sh:lessThan ex:end , ex:other ] , \
                     [ sh:path ex:end ] , [ sh:path ex:other ] .")
        .unwrap();
        let mut got = get(&f, "http://ex/start").cross.clone();
        got.sort_by(|a, b| a.other_property.cmp(&b.other_property));
        assert_eq!(got, [cross(IrCrossKind::LessThan, "http://ex/end"), cross(IrCrossKind::LessThan, "http://ex/other")]);
    }

    fn has_value_terms(f: &Field) -> Vec<&Term> {
        f.constraints
            .iter()
            .filter_map(|c| match c {
                Constraint::HasValue(t) => Some(t),
                _ => None,
            })
            .collect()
    }

    fn has_value_entry(f: &FormSpec) -> bool {
        f.capabilities.iter().any(|c| c.construct == "sh:hasValue")
    }

    #[test]
    fn has_value_single_fixes_field() {
        let f = d("ex:S a sh:NodeShape ; sh:property [ sh:path ex:p ; sh:class ex:C ; sh:hasValue ex:A ; sh:maxCount 1 ] , \
                   [ sh:path ex:n ; sh:datatype xsd:integer ; sh:hasValue \"5\"^^xsd:integer ] .")
        .unwrap();
        assert_eq!(get(&f, "http://ex/p").editable, Editability::ReadOnly);
        assert_eq!(has_value_terms(get(&f, "http://ex/p")), [&Term::iri("http://ex/A")]);
        assert_eq!(get(&f, "http://ex/n").editable, Editability::ReadOnly);
        assert_eq!(has_value_terms(get(&f, "http://ex/n")), [&Term::literal("5", xsd::INTEGER)]);
        assert!(!has_value_entry(&f), "{:?}", proj(&f));
    }

    #[test]
    fn has_value_lang_literal_fixed() {
        let f = d("ex:S a sh:NodeShape ; sh:property [ sh:path ex:p ; sh:datatype rdf:langString ; \
                   sh:hasValue \"bonjour\"@fr ; sh:maxCount 1 ] .")
        .unwrap();
        let p = get(&f, "http://ex/p");
        assert_eq!(p.editable, Editability::ReadOnly);
        assert_eq!(has_value_terms(p), [&Term::lang_literal("bonjour", "fr")]);
        assert!(!has_value_entry(&f));
    }

    #[test]
    fn has_value_two_values_not_fixed() {
        for body in [
            "ex:S a sh:NodeShape ; sh:property [ sh:path ex:p ; sh:hasValue ex:A , ex:B ] .",
            "ex:S a sh:NodeShape ; sh:property [ sh:path ex:p ; sh:hasValue ex:A ] , [ sh:path ex:p ; sh:hasValue ex:B ] .",
        ] {
            let f = d(body).unwrap();
            assert_eq!(get(&f, "http://ex/p").editable, Editability::Editable, "{body}");
            assert!(proj(&f).contains(&p3("sh:hasValue", Some("<http://ex/p>"), Treatment::ValidatedOnly)), "{body}");
        }
    }

    #[test]
    fn has_value_merged_union() {
        for body in [
            "ex:S a sh:NodeShape ; sh:property [ sh:path ex:p ; sh:hasValue ex:A ] , [ sh:path ex:p ; sh:maxCount 1 ] .",
            "ex:S a sh:NodeShape ; sh:property [ sh:path ex:p ; sh:hasValue ex:A ] , [ sh:path ex:p ; sh:hasValue ex:A ] .",
        ] {
            let f = d(body).unwrap();
            assert_eq!(get(&f, "http://ex/p").editable, Editability::ReadOnly, "{body}");
            assert!(!has_value_entry(&f), "{body}");
        }
    }

    #[test]
    fn has_value_inside_not_never_fixed() {
        let f = d("ex:S a sh:NodeShape ; sh:property [ sh:path ex:p ; sh:class ex:C ; sh:not [ sh:hasValue ex:X ] ] .").unwrap();
        let p = get(&f, "http://ex/p");
        assert_eq!(p.editable, Editability::Editable);
        assert!(has_value_terms(p).is_empty());
        assert!(proj(&f).contains(&p3("sh:not", Some("<http://ex/p>"), Treatment::ValidatedOnly)), "{:?}", proj(&f));
        // Raft's form (irukame shacl.rs, `not q: = X` counts).
        let f = d("ex:S a sh:NodeShape ; sh:property [ sh:path ex:p ; \
                   sh:qualifiedValueShape [ sh:not [ sh:hasValue 3 ] ] ; sh:qualifiedMinCount 1 ] .")
        .unwrap();
        let p = get(&f, "http://ex/p");
        assert_eq!(p.editable, Editability::Editable);
        assert!(has_value_terms(p).is_empty());
    }

    #[test]
    fn has_value_raft_restriction_not_fixed() {
        let f = d("ex:S a sh:NodeShape ; sh:property [ sh:path ex:p ; sh:class ex:C ; \
                   sh:node [ sh:property [ sh:path ex:q ; sh:hasValue ex:X ] ] ] .")
        .unwrap();
        let p = get(&f, "http://ex/p");
        assert!(matches!(p.value_kind, ValueKind::Reference { .. }), "{:?}", p.value_kind);
        assert_eq!(p.editable, Editability::Editable);
        assert!(has_value_terms(p).is_empty());
    }

    #[test]
    fn has_value_unsatisfiable_not_fixed() {
        let f = d("ex:S a sh:NodeShape ; sh:property [ sh:path ex:p ; sh:in (ex:A ex:B) ], [ sh:path ex:p ; sh:hasValue ex:C ] .")
            .unwrap();
        assert!(get(&f, "http://ex/p").unsatisfiable);
        assert_eq!(get(&f, "http://ex/p").editable, Editability::Editable);
        assert!(has_value_entry(&f));
    }

    #[test]
    fn has_value_class_split_across_shapes() {
        let body = |a: &str, b: &str| {
            format!(
                "ex:Child rdfs:subClassOf ex:Parent . \
                 ex:CS a sh:NodeShape ; sh:targetClass ex:Child ; sh:property [ sh:path ex:p ; sh:hasValue ex:{a} ] . \
                 ex:PS a sh:NodeShape ; sh:targetClass ex:Parent ; sh:property [ sh:path ex:p ; sh:hasValue ex:{b} ] ."
            )
        };
        let f = dc(&body("A", "B"), "http://ex/Child").unwrap().unwrap();
        assert!(f.fields.iter().filter(|x| pred(x) == "http://ex/p").all(|x| x.editable == Editability::Editable));
        assert!(has_value_entry(&f));
        let f = dc(&body("A", "A"), "http://ex/Child").unwrap().unwrap();
        assert!(f.fields.iter().filter(|x| pred(x) == "http://ex/p").all(|x| x.editable == Editability::ReadOnly));
        assert!(!has_value_entry(&f));
    }

    #[test]
    fn has_value_nested_field_fixed() {
        let f = d("ex:S a sh:NodeShape ; sh:property [ sh:path ex:addr ; sh:node ex:Addr ] . \
                   ex:Addr a sh:NodeShape ; sh:property [ sh:path ex:country ; sh:hasValue \"FR\" ; sh:maxCount 1 ] .")
        .unwrap();
        let ValueKind::Nested { spec } = &get(&f, "http://ex/addr").value_kind else { panic!("not nested") };
        assert_eq!(get(spec, "http://ex/country").editable, Editability::ReadOnly);
        assert!(!has_value_entry(&f), "{:?}", proj(&f));
    }

    #[test]
    fn has_value_dash_read_only_kept() {
        let f = d("ex:S a sh:NodeShape ; sh:property [ sh:path ex:p ; dash:readOnly true ; sh:hasValue ex:A , ex:B ] .").unwrap();
        assert_eq!(get(&f, "http://ex/p").editable, Editability::ReadOnly);
    }

    #[test]
    fn has_value_sample_file() {
        let spec = derive_for_class_turtle(include_str!("../tests/shapes/has-value.ttl"), "http://example.org/ns#Order")
            .unwrap()
            .unwrap();
        for (id, ro) in [("kind", true), ("currency", true), ("channel", true), ("label", true), ("tag", false), ("status", false)] {
            let f = get(&spec, &format!("http://example.org/ns#{id}"));
            assert_eq!(f.editable == Editability::ReadOnly, ro, "{id}");
        }
    }

    #[test]
    fn table_order_hint_derived_and_merged() {
        let body = "ex:S a sh:NodeShape ; sh:targetClass ex:C ; sh:property \
          [ sh:path ex:p ; sh:order 1 ; sh:maxCount 1 ] , \
          [ sh:path ex:p ; sh:order 2 ; <https://dolfin.dev/ui#tableOrder> 3 ] .";
        assert_eq!(get(&d(body).unwrap(), "http://ex/p").table_order, Some(3));
        let c = dc(body, "http://ex/C").unwrap().unwrap();
        assert_eq!(get(&c, "http://ex/p").table_order, Some(3));

        // first contributor wins
        let both = "ex:S a sh:NodeShape ; sh:targetClass ex:C ; sh:property \
          [ sh:path ex:p ; sh:order 1 ; <https://dolfin.dev/ui#tableOrder> 1 ] , \
          [ sh:path ex:p ; sh:order 2 ; <https://dolfin.dev/ui#tableOrder> 5 ] .";
        assert_eq!(get(&d(both).unwrap(), "http://ex/p").table_order, Some(1));

        // pure merge
        let mk = |o: Option<f64>, t: Option<u32>, s: &str| {
            (
                o,
                Field {
                    id: "http://ex/p".into(),
                    path: Path::Predicate { iri: "http://ex/p".into(), inverse: false },
                    table_order: t,
                    shapes: vec![s.into()],
                    ..Default::default()
                },
            )
        };
        let out = merge_fields(vec![mk(Some(1.0), None, "http://ex/A"), mk(Some(2.0), Some(3), "http://ex/B")]);
        assert_eq!(out[0].1.table_order, Some(3));

        // bad value
        let bad = "ex:S a sh:NodeShape ; sh:targetClass ex:C ; sh:property \
          [ sh:path ex:p ; <https://dolfin.dev/ui#tableOrder> \"x\" ] .";
        assert!(matches!(d(bad), Err(DeriveError::Invalid { .. })));
    }

    #[test]
    fn title_field_hint_sets_display_property() {
        let t = "<https://dolfin.dev/ui#titleField>";
        let one = format!("ex:S a sh:NodeShape ; sh:targetClass ex:C ; {t} ex:name .");
        assert_eq!(d(&one).unwrap().display_property.as_deref(), Some("http://ex/name"));
        assert_eq!(
            dc(&one, "http://ex/C").unwrap().unwrap().display_property.as_deref(),
            Some("http://ex/name")
        );

        let none = "ex:S a sh:NodeShape ; sh:targetClass ex:C .";
        assert_eq!(d(none).unwrap().display_property, None);
        assert_eq!(dc(none, "http://ex/C").unwrap().unwrap().display_property, None);

        // two shapes on one class: first in visit order (sorted by id) wins
        let two = format!(
            "ex:S1 a sh:NodeShape ; sh:targetClass ex:C ; {t} ex:a . \
             ex:S2 a sh:NodeShape ; sh:targetClass ex:C ; {t} ex:b ."
        );
        assert_eq!(dc(&two, "http://ex/C").unwrap().unwrap().display_property.as_deref(), Some("http://ex/a"));

        // deactivated first shape ignored
        let deact = format!(
            "ex:S1 a sh:NodeShape ; sh:targetClass ex:C ; sh:deactivated true ; {t} ex:a . \
             ex:S2 a sh:NodeShape ; sh:targetClass ex:C ; {t} ex:b ."
        );
        assert_eq!(dc(&deact, "http://ex/C").unwrap().unwrap().display_property.as_deref(), Some("http://ex/b"));

        // literal value
        let lit = format!("ex:S a sh:NodeShape ; sh:targetClass ex:C ; {t} \"name\" .");
        assert!(matches!(d(&lit), Err(DeriveError::Invalid { .. })));
    }

    const CLOSED: &str = "\
     ex:SizeShape a sh:NodeShape ; sh:targetClass ex:Size ; sh:in ( ex:Size_Small ex:Size_Medium ex:Size_Large ) . \
     ex:Size_Small rdfs:label \"Small\" . \
     ex:S a sh:NodeShape ; sh:targetClass ex:Item ; sh:property \
       [ sh:path ex:size ; sh:class ex:Size ; sh:maxCount 1 ; dash:editor <https://dolfin.dev/ui#RadioButtonGroupEditor> ] , \
       [ sh:path ex:sizes ; sh:class ex:Size ] , \
       [ sh:path ex:owner ; sh:class ex:Person ; sh:maxCount 1 ] .";

    #[test]
    fn closed_concept_is_enum() {
        let f = dc(CLOSED, "http://ex/Item").unwrap().unwrap();
        let size = get(&f, "http://ex/size");
        let ValueKind::Enum { members } = &size.value_kind else { panic!("size not Enum: {:?}", size.value_kind) };
        let iris: Vec<_> = members.iter().map(|m| m.iri.as_str()).collect();
        assert_eq!(iris, ["http://ex/Size_Small", "http://ex/Size_Medium", "http://ex/Size_Large"]);
        assert_eq!(members[0].label.get(""), Some(&"Small".to_string()), "graph label kept");
        assert!(members[1].label.is_empty() && members[2].label.is_empty());
        assert!(
            matches!(&size.constraints[..], [Constraint::In(v), Constraint::Class(_)] if v.len() == 3),
            "{:?}",
            size.constraints
        );
        assert_eq!(size.widget.as_deref(), Some("https://dolfin.dev/ui#RadioButtonGroupEditor"));
        assert!(matches!(get(&f, "http://ex/sizes").value_kind, ValueKind::Enum { .. }), "many Size");
        assert!(
            matches!(&get(&f, "http://ex/owner").value_kind, ValueKind::Reference { class } if class == "http://ex/Person")
        );
    }

    #[test]
    fn closed_concept_table_columns_and_filter() {
        use crate::table_query::{table_columns, table_select, ColumnKind, TableLabels, TableQuery, TableQueryError};
        let mut f = dc(CLOSED, "http://ex/Item").unwrap().unwrap();
        for (i, fl) in f.fields.iter_mut().enumerate() {
            fl.table_order = Some(i as u32); // table_columns keeps only table_order fields
        }
        let cols = table_columns(&f);
        let col = |k: &str| cols.iter().find(|c| c.key == k).unwrap_or_else(|| panic!("no column {k}: {cols:?}"));
        assert!(matches!(col("size").kind, ColumnKind::Enum) && !col("size").multi);
        assert!(matches!(col("owner").kind, ColumnKind::Reference));
        let sel = |k: &str, v: &str| {
            table_select(&f, &TableLabels::default(), &TableQuery { filters: vec![(k.into(), v.into())], ..Default::default() })
        };
        let ok = sel("size", "http://ex/Size_Small").unwrap();
        assert!(ok.contains("FILTER(STR(?v") && ok.contains("\"http://ex/Size_Small\""), "{ok}");
        assert!(
            matches!(sel("size", "Small"), Err(TableQueryError::BadValue { reason, .. }) if reason == "not a member")
        );
        let owner = sel("owner", "bob").unwrap();
        assert!(owner.contains("CONTAINS(LCASE(STR(COALESCE("), "{owner}");
        assert_eq!(sel("sizes", "x").unwrap_err(), TableQueryError::NotFilterable("sizes".into()));
    }

    #[test]
    fn closed_concept_union_arm_keeps_class_label() {
        // `has x: Size or Person`: the Size arm is now Enum, its label still the class label.
        let f = dc(
            "ex:SizeShape a sh:NodeShape ; sh:targetClass ex:Size ; sh:in ( ex:Size_Small ) . \
             ex:Size rdfs:label \"Size\" . ex:Person rdfs:label \"Person\" . \
             ex:S a sh:NodeShape ; sh:targetClass ex:Item ; sh:property \
               [ sh:path ex:x ; sh:or ( [ sh:class ex:Size ] [ sh:class ex:Person ] ) ] .",
            "http://ex/Item",
        )
        .unwrap()
        .unwrap();
        let ValueKind::Union { kinds, labels, .. } = &get(&f, "http://ex/x").value_kind else { panic!() };
        assert!(matches!(kinds[0], ValueKind::Enum { .. }));
        assert_eq!(labels[0].get(""), Some(&"Size".to_string()));
        assert_eq!(labels[1].get(""), Some(&"Person".to_string()));
    }

    /// The Gadget shape of a Turtle source, as deploy merges it.
    #[test]
    fn gadget_turtle_shape_capabilities() {
        let ttl = r#"ex:Gadget a rdfs:Class .
            ex:GadgetShape a sh:NodeShape ; sh:targetClass ex:Gadget ;
              sh:property [ sh:path ex:code ; sh:datatype xsd:string ; sh:maxCount 1 ;
                 sh:sparql [ sh:select "SELECT $this WHERE { $this ex:code ?c FILTER(false) }" ] ] ;
              sh:property [ sh:path ex:color ; sh:maxCount 1 ; sh:xone ( [ sh:datatype xsd:string ] [ sh:datatype xsd:integer ] ) ] ;
              sh:property [ sh:path ex:weird ; sh:datatype xsd:string ; sh:maxCount 1 ; sh:frobnicate 1 ] ;
              sh:property [ sh:path ex:name ; sh:datatype xsd:string ; sh:maxCount 1 ] ."#;
        let f = dc(ttl, "http://ex/Gadget").unwrap().unwrap();
        assert!(f.server_validated_only);
        let weird = get(&f, "http://ex/weird");
        assert_eq!(weird.editable, Editability::ReadOnly);
        assert!(f.capabilities.iter().any(|c| c.construct == "sh:frobnicate"
            && c.treatment == Treatment::ReadOnlyField
            && c.path.as_deref() == Some("<http://ex/weird>")), "{:?}", f.capabilities);
        let name = get(&f, "http://ex/name");
        assert_eq!(name.editable, Editability::Editable);
        assert_eq!(name.value_kind, xsd_lit("string"));
        // A literal sh:xone is an editable exclusive union (union_kind; goldens
        // union-or-xone / node-xone-variants), not read-only as the ticket said.
        let color = get(&f, "http://ex/color");
        assert!(matches!(color.value_kind, ValueKind::Union { exclusive: true, .. }), "{:?}", color.value_kind);
        assert_eq!(color.editable, Editability::Editable);
        assert!(f.capabilities.iter().any(|c| c.construct == "sh:sparql"
            && c.treatment == Treatment::ServerValidatedOnly
            && c.path.as_deref() == Some("<http://ex/code>")), "{:?}", f.capabilities);
    }

    #[test]
    fn is_unknown_term_filter() {
        assert!(is_unknown_term(NamedNodeRef::new_unchecked("http://www.w3.org/ns/shacl#frobnicate")));
        assert!(!is_unknown_term(sh::DEFAULT_VALUE));
        assert!(!is_unknown_term(sh::DATATYPE));
    }
}
