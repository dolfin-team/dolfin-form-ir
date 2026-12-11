//! Capability report (plan §Step 2 item 5, decision 2.3): every SHACL
//! construct the deriver does not render becomes one [`Capability`]. Never
//! refuse, never silently ignore.
//!
//! No `"sh:…"` string literal outside tests: terms come from `shacl::vocab`
//! and become strings only in [`curie`]. Presence rules come from
//! [`shacl::declared`] (the rules of shacl's own parser).
//!
//! Three sources, one file, so the report cannot drift from what is rendered:
//! [`treatment`] (every `shacl::Component`), [`KNOWN_NON_COMPONENT`] (the
//! other `sh:` terms; any `sh:` term in neither is an unknown construct), and
//! SPARQL-based custom constraint components ([`custom_params`]).
//!
//! The report is sorted by (path, construct, shape) and holds one entry per
//! key (`Ctx::take_report`).

use oxrdf::{Graph, NamedNode, NamedNodeRef, NamedOrBlankNodeRef, Term, TermRef};
use shacl::{Component, vocab as sh};

use super::{Ctx, local_name, read_list, subject};
use crate::{Capability, CapabilityReason, Treatment};

/// An `sh:` predicate that is neither a `shacl::Component` nor in
/// `KNOWN_NON_COMPONENT`: the deriver reports it, the validator ignores it.
pub fn is_unknown_term(p: NamedNodeRef<'_>) -> bool {
    p.as_str().starts_with(sh::NS)
        && !KNOWN_NON_COMPONENT.contains(&p)
        && !Component::ALL.iter().any(|c| c.predicate() == p)
}

/// The one place a SHACL term becomes a string.
pub(super) fn curie(p: NamedNodeRef<'_>) -> String {
    format!("sh:{}", local_name(p.as_str()))
}

impl CapabilityReason {
    /// The one place the wording of a reason lives (S055 appends it).
    pub fn label(self) -> String {
        match self {
            Self::NotDisjoint => {
                format!("without {}: validation only", curie(sh::QUALIFIED_VALUE_SHAPES_DISJOINT))
            }
            Self::NotProvablyDisjoint => "with sibling shapes not provably disjoint: validation only".into(),
            Self::Sparql => format!(
                "uses {}: validated by the server only (the browser validator does not run SPARQL)",
                curie(sh::SPARQL)
            ),
        }
    }
}

/// SPARQL path from the root form: `[]` = node level of the root.
pub(super) fn path_str(p: &[shacl::Path]) -> Option<String> {
    match p {
        [] => None,
        [x] => Some(x.to_string()),
        _ => Some(shacl::Path::Sequence(p.to_vec()).to_string()),
    }
}

/// Record `construct` on `shape`, at the current field path.
pub(super) fn note(ctx: &mut Ctx<'_>, construct: NamedNodeRef<'_>, shape: &str, t: Treatment) {
    note_str(ctx, curie(construct), shape, t);
}

/// [`note`] for a construct that is not a `sh:` term (stored as a full IRI).
fn note_str(ctx: &mut Ctx<'_>, construct: String, shape: &str, t: Treatment) {
    let path = path_str(&ctx.prefix);
    ctx.caps.push(Capability {
        construct,
        shape: shape.to_owned(),
        path,
        treatment: t,
        reason: None,
    });
}

/// Drop the node-level `FormLevelCheck` entry of `construct` on `shape` at the
/// current path: the form renders it (node-level `sh:or` / `sh:xone` as
/// variants).
// ponytail: a member's own node-level sh:class still reports FormLevelCheck
// though the form adds that type; drop it here if the noise bites.
pub(super) fn rendered(ctx: &mut Ctx<'_>, construct: NamedNodeRef<'_>, shape: &str) {
    let (construct, path) = (curie(construct), path_str(&ctx.prefix));
    ctx.caps.retain(|c| {
        !(c.construct == construct && c.shape == shape && c.path == path && c.treatment == Treatment::FormLevelCheck)
    });
}

/// `sh:` terms on a shape that are not constraint components and that the
/// deriver reads or deliberately ignores (labels, targets, severities, SPARQL
/// prefixes, component parameters). Any other `sh:` predicate outside
/// `Component::ALL` is an unknown construct.
const KNOWN_NON_COMPONENT: &[NamedNodeRef<'static>] = &[
    sh::PATH,
    sh::NAME,
    sh::DESCRIPTION,
    sh::ORDER,
    sh::GROUP,
    sh::DEFAULT_VALUE,
    sh::MESSAGE,
    sh::SEVERITY,
    sh::DEACTIVATED,
    sh::TARGET_CLASS,
    sh::TARGET_NODE,
    sh::TARGET_SUBJECTS_OF,
    sh::TARGET_OBJECTS_OF,
    sh::TARGET,
    sh::RULE,
    sh::FLAGS,
    sh::IGNORED_PROPERTIES,
    sh::QUALIFIED_MIN_COUNT,
    sh::QUALIFIED_MAX_COUNT,
    sh::QUALIFIED_VALUE_SHAPES_DISJOINT,
    sh::DECLARE,
    sh::PREFIXES,
];

/// `(component, parameter path)` of every SPARQL-based custom constraint
/// component: an instance of `sh:ConstraintComponent` (`rdf:type/rdfs:subClassOf*`,
/// the walk the gate uses: [`shacl::instances_of`]) with `sh:parameter [ sh:path ?p ]`.
/// A shape with a value for `?p` uses `?cc`: only the gate can check it.
// ponytail: sh:deactivated components are still reported (the gate skips them):
// over-reports ServerValidatedOnly, which is safe.
pub(super) fn custom_params(g: &Graph) -> Vec<(NamedNode, NamedNode)> {
    let mut out = Vec::new();
    for cc in shacl::instances_of(g, sh::CONSTRAINT_COMPONENT) {
        // A component must be an IRI; the gate rejects blank-node ones.
        let Term::NamedNode(cc) = cc else { continue };
        for par in g.objects_for_subject_predicate(cc.as_ref(), sh::PARAMETER) {
            let Some(par) = subject(par) else { continue };
            for p in g.objects_for_subject_predicate(par, sh::PATH) {
                if let TermRef::NamedNode(p) = p {
                    out.push((cc.clone(), p.into_owned()));
                }
            }
        }
    }
    out
}

/// Path routing (decision 7.4): a predicate `p` or a single inverse step
/// `^p` is a field with a write route; every other path (sequence,
/// alternative, `*`, `+`, `?`, nested `^`) is a view-only field: read-only,
/// reported, no intermediate node inferred.
pub(super) fn single_step(p: &shacl::Path) -> Option<(&NamedNode, bool)> {
    use shacl::Path as P;
    match p {
        P::Predicate(n) => Some((n, false)),
        P::Inverse(b) => match &**b {
            P::Predicate(n) => Some((n, true)),
            _ => None,
        },
        P::Sequence(_) | P::Alternative(_) | P::ZeroOrMore(_) | P::OneOrMore(_) | P::ZeroOrOne(_) => None,
    }
}

/// The term that makes a path non-predicate (a sequence is a list under `sh:path`).
pub(super) fn path_construct(p: &shacl::Path) -> NamedNodeRef<'static> {
    use shacl::Path as P;
    match p {
        P::Inverse(_) => sh::INVERSE_PATH,
        P::Alternative(_) => sh::ALTERNATIVE_PATH,
        P::ZeroOrMore(_) => sh::ZERO_OR_MORE_PATH,
        P::OneOrMore(_) => sh::ONE_OR_MORE_PATH,
        P::ZeroOrOne(_) => sh::ZERO_OR_ONE_PATH,
        P::Sequence(_) | P::Predicate(_) => sh::PATH,
    }
}

/// THE classification table: what the form does with component `c`.
/// `None` = rendered. `on_property`: the shape has `sh:path` (or is a value
/// constraint of one, e.g. an `sh:or` member); else node level. No `_` arm: a
/// component added to shacl is a compile error here.
///
/// Node level: the form has no field to host a construct, so every component
/// is a `FormLevelCheck`, including those rendered at property level (a
/// node-level `sh:minCount`, `sh:datatype`, `sh:class`, `sh:in`, `sh:node`,
/// `sh:or` is rendered by nothing). Except `sh:property` (those are the
/// fields) and `sh:sparql` (always `ServerValidatedOnly`). [`report`] skips
/// node-level `sh:node` / `sh:and` on a root whose members `class_shapes`
/// merged into the form (Raft's `sub`): they report their own constructs.
///
/// Property level, rendered: exactly what `field` / `value_kind` map. `sh:or`
/// / `sh:xone` count (they are `ValueKind::Union`; an unsupported member
/// degrades the field in `degrade`). `ReadOnlyField` only for `sh:and` and a
/// nested `sh:property`: they change what the value is, and the widget cannot
/// build it. Everything the validator enforces without
/// changing the widget is `ValidatedOnly` (the field stays editable):
/// `sh:nodeKind` (only a fallback kind), `sh:qualifiedValueShape` (a count
/// check; Raft's `with p: some C` stays editable; with disjoint siblings the
/// field gets slots and `derive::slots` drops the entry), ranges, lengths,
/// `sh:pattern`, languages, pair constraints, `sh:not`, `sh:closed`,
/// `sh:hasValue`. Shadowing is in [`shadowed`].
pub(super) fn treatment(c: Component, on_property: bool) -> Option<Treatment> {
    use Component as C;
    use Treatment as T;
    let at = |prop: Option<T>| {
        if on_property {
            prop
        } else {
            Some(T::FormLevelCheck)
        }
    };
    match c {
        C::Sparql => Some(T::ServerValidatedOnly),
        C::Property => on_property.then_some(T::ReadOnlyField),
        C::Class | C::Datatype | C::MinCount | C::MaxCount | C::In | C::Node | C::Or | C::Xone => at(None),
        C::And => at(Some(T::ReadOnlyField)),
        C::QualifiedValueShape
        | C::NodeKind
        | C::MinExclusive
        | C::MinInclusive
        | C::MaxExclusive
        | C::MaxInclusive
        | C::MinLength
        | C::MaxLength
        | C::Pattern
        | C::LanguageIn
        | C::UniqueLang
        | C::Equals
        | C::Disjoint
        // The rendered cross check (`Field.cross`) is a client-side extra,
        // not a replacement for the gate.
        | C::LessThan
        | C::LessThanOrEquals
        | C::Not
        | C::Closed
        | C::HasValue => at(Some(T::ValidatedOnly)),
    }
}

/// `value_kind` takes the first of `sh:in`, `sh:datatype`, `sh:class`,
/// `sh:node`, `sh:or`, `sh:xone`, so on a property shape `sh:node` / `sh:or` /
/// `sh:xone` are not rendered when an earlier one is declared ("sh:node
/// without sh:class"; `sh:or` shadows `sh:xone`, see `union_op`).
fn shadowed(g: &Graph, s: NamedOrBlankNodeRef<'_>, c: Component, on_property: bool) -> bool {
    use Component as C;
    let earlier: &[C] = match c {
        C::Node => &[C::In, C::Datatype, C::Class],
        C::Or => &[C::In, C::Datatype, C::Class, C::Node],
        C::Xone => &[C::In, C::Datatype, C::Class, C::Node, C::Or],
        _ => &[],
    };
    on_property && earlier.iter().any(|&e| shacl::declared(g, s, e))
}

/// Report every unrendered construct declared on shape `s` (one level):
/// components, then `sh:rule` / `sh:target` (SHACL-AF rules and custom/SPARQL
/// targets, the other half of `ShapesGraph::uses_sparql`), then unknown `sh:`
/// terms (`ReadOnlyField` on a property, `FormLevelCheck` on a node) and
/// custom constraint components (`ServerValidatedOnly`).
pub(super) fn report(
    ctx: &mut Ctx<'_>,
    shape: &str,
    s: NamedOrBlankNodeRef<'_>,
    on_property: bool,
) {
    let g = ctx.g;
    for &c in Component::ALL {
        if !shacl::declared(g, s, c) {
            continue;
        }
        // Node-level sh:node / sh:and members that class_shapes merged into the
        // form report their own constructs: not a form-level check.
        if !on_property
            && ctx.prefix.is_empty()
            && matches!(c, Component::Node | Component::And)
            && ctx.flattened.contains(shape)
        {
            continue;
        }
        let t = if shadowed(g, s, c, on_property) {
            Some(Treatment::ValidatedOnly)
        } else {
            treatment(c, on_property)
        };
        if let Some(t) = t {
            note(ctx, c.predicate(), shape, t);
        }
    }
    for p in [sh::RULE, sh::TARGET] {
        if g.object_for_subject_predicate(s, p).is_some() {
            note(ctx, p, shape, Treatment::ServerValidatedOnly);
        }
    }
    let unknown = if on_property { Treatment::ReadOnlyField } else { Treatment::FormLevelCheck };
    let mut terms: Vec<NamedNodeRef<'_>> = g
        .triples_for_subject(s)
        .map(|t| t.predicate)
        .filter(|p| is_unknown_term(*p))
        .collect();
    terms.dedup();
    for p in terms {
        note(ctx, p, shape, unknown);
    }
    let custom: Vec<String> = ctx
        .custom
        .iter()
        .filter(|(_, par)| g.object_for_subject_predicate(s, par).is_some())
        .map(|(cc, _)| cc.as_str().to_owned())
        .collect();
    for cc in custom {
        note_str(ctx, cc, shape, Treatment::ServerValidatedOnly);
    }
}

/// [`report`] on `s` and on the members of its rendered `sh:or` / `sh:xone`
/// (`union_op`), one level deep.
// ponytail: deeper union members are covered only for sh:sparql / sh:rule
// (reaches_sparql); recurse here if a nested-union report matters.
pub(super) fn report_value(ctx: &mut Ctx<'_>, shape: &str, s: NamedOrBlankNodeRef<'_>) {
    report(ctx, shape, s, true);
    let g = ctx.g;
    let Some(op) = super::union_op(g, s) else { return };
    for head in g.objects_for_subject_predicate(s, op) {
        // A malformed list: value_kind reports it if the union is rendered.
        for m in read_list(g, head).unwrap_or_default() {
            if let Some(m) = subject(m) {
                report(ctx, shape, m, true);
            }
        }
    }
}

/// `sh:sparql` / `sh:rule` on a shape reached from `s` but not derived here
/// (`skip`: predicates whose shapes the caller derives itself).
pub(super) fn deep_sparql(
    ctx: &mut Ctx<'_>,
    shape: &str,
    s: NamedOrBlankNodeRef<'_>,
    skip: &[NamedNodeRef<'_>],
) {
    if let Some(t) = shacl::reaches_sparql(ctx.g, s, skip, super::MAX_NODES) {
        note(ctx, t, shape, Treatment::ServerValidatedOnly);
    }
}
