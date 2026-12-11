//! SHACL report → form errors (shape-driven step 4, "Error mapping").
//!
//! One mapper, two report sources: rudof in the browser (tier B,
//! `shape-validate` builds [`ShaclResult`]s with `sh:detail` kept) and the
//! `rust/shacl` write gate (Agrafe `validate/triples` JSON, [`GateResult`],
//! flat; only its `messages`, the shape's real `sh:message` literals, are
//! read, never the engine's English default in `message`). Both are first normalized into
//! [`ShaclResult`], then [`map`] places each result on a field of a form or
//! subform node, or on that node's banner, using the [`FormTree`] the
//! interpreter built. [`map`] drops nothing except exact duplicates in one
//! cell or banner; only [`keep_written`], called BEFORE [`map`], filters out
//! results on nodes the submission does not write.
//!
//! Pure: no leptos, no I/O, no rudof. Wasm-safe and not feature-gated.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::{FormSpec, LangMap, Path, Severity, ValueKind, local_name};

pub const SH: &str = "http://www.w3.org/ns/shacl#";
/// Local name of `sh:ClassConstraintComponent`.
pub const CLASS_COMPONENT: &str = "ClassConstraintComponent";
/// Local names of `sh:LessThanConstraintComponent` and
/// `sh:LessThanOrEqualsConstraintComponent`: reported on the owner's path,
/// also shown on the other field of the pair ([`FormTree::add_pairs`]).
pub const LESS_THAN_COMPONENT: &str = "LessThanConstraintComponent";
pub const LESS_THAN_OR_EQUALS_COMPONENT: &str = "LessThanOrEqualsConstraintComponent";

/// Local name of `sh:MinCountConstraintComponent`.
pub const MIN_COUNT_COMPONENT: &str = "MinCountConstraintComponent";

/// Local names of `sh:QualifiedMinCountConstraintComponent` and
/// `sh:QualifiedMaxCountConstraintComponent`: routed to the failing slot cell ([`FormTree::add_slots`]).
pub const QUALIFIED_MIN_COUNT_COMPONENT: &str = "QualifiedMinCountConstraintComponent";
pub const QUALIFIED_MAX_COUNT_COMPONENT: &str = "QualifiedMaxCountConstraintComponent";

/// Component local name of a cross-field kind; `None` for an unknown kind.
pub fn cross_component(kind: dolfin_ir::IrCrossKind) -> Option<&'static str> {
    match kind {
        dolfin_ir::IrCrossKind::LessThan => Some(LESS_THAN_COMPONENT),
        dolfin_ir::IrCrossKind::LessThanOrEquals => Some(LESS_THAN_OR_EQUALS_COMPONENT),
        dolfin_ir::IrCrossKind::Other => None,
    }
}

/// Local names of the components that read only the value itself: safe to
/// report on a picked stored IRI, which has no `rdf:type` in a browser-side
/// draft graph (`sh:class`, `sh:or`, `sh:node`, qualified shapes need one).
pub const VALUE_ONLY_COMPONENTS: [&str; 9] = [
    MIN_COUNT_COMPONENT,
    "MaxCountConstraintComponent",
    "NodeKindConstraintComponent",
    "InConstraintComponent",
    "HasValueConstraintComponent",
    "DatatypeConstraintComponent",
    "PatternConstraintComponent",
    "MinLengthConstraintComponent",
    "MaxLengthConstraintComponent",
];

/// `sh:resultPath`. Only a predicate or a single inverse step can name a field.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
pub enum ResultPath {
    /// Path key ([`crate::key_of`]): bare predicate IRI, or `^iri` for a
    /// single inverse step. Equal to the field's `Path::key`.
    Predicate(String),
    /// Inverse, sequence, alternative, `*`/`+`/`?`, in the source's own text.
    /// Equals a view-only [`crate::Field::id`] when it names one.
    Complex(String),
}

/// One validation result, engine-neutral.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
pub struct ShaclResult {
    /// Bare IRI or `_:label`, never `<..>`.
    pub focus_node: String,
    #[serde(default)]
    pub path: Option<ResultPath>,
    #[serde(default)]
    pub severity: Severity,
    /// Full constraint component IRI (`sh:MinCountConstraintComponent`).
    #[serde(default)]
    pub component: String,
    /// `sh:message` by language, `""` = untagged. May be empty.
    #[serde(default)]
    pub messages: LangMap,
    /// `sh:detail` (rudof). Always empty for gate reports.
    #[serde(default)]
    pub details: Vec<ShaclResult>,
    /// `sh:value`, same id format as `focus_node` (literals in N-Triples text).
    /// Rudof only; the gate report has none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
    /// `sh:sourceShape` (IRI or `_:label`). Rudof only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_shape: Option<String>,
}

/// One message shown on a field or banner.
///
/// `label` is set only when the result was demoted to a banner because its
/// predicate is not rendered (rule 4); `message` stays what the engine said.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Issue {
    pub severity: Severity,
    pub message: String,
    #[serde(default)]
    pub label: Option<String>,
}

/// The form and subform nodes the interpreter renders, with the predicate
/// IRIs rendered on each. Node ids are opaque: the root id, then
/// [`child_id`] for each owned nested instance.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FormTree {
    root: String,
    nodes: BTreeMap<String, Node>,
}

#[derive(Clone, Debug, Default, PartialEq)]
struct Node {
    /// Local name, so a class IRI and a Dolfin concept name compare equal.
    concept: String,
    /// Predicate IRIs rendered on THIS node (not its children).
    fields: BTreeSet<String>,
    /// (owner, other) predicate IRIs of the cross-field pairs on THIS node.
    pairs: Vec<(String, String)>,
    /// Slot cells of each slotted field on THIS node, keyed by its path key ([`FormTree::add_slots`]).
    slots: BTreeMap<String, Vec<SlotCell>>,
}

/// Routing facts of one slot bucket of a slotted field, computed from the draft
/// by the widget layer: its error cell and whether the bucket violates the
/// slot's own qualified min / max count.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SlotCell {
    pub cell: String,
    pub under_min: bool,
    pub over_max: bool,
}

/// Mapped errors: per (node, predicate IRI) field, and per node banner.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FormErrors {
    fields: BTreeMap<(String, String), Vec<Issue>>,
    banners: BTreeMap<String, Vec<Issue>>,
}

/// THE root id of a legacy (NestedBlock) form; pass it instead of a bare `""`.
pub const LEGACY_ROOT: &str = "";

/// Separator between a parent id and its children's suffix (`{parent}/n/…`).
const CHILD_SEGMENT: &str = "/n/";

/// The ONLY place the child node id format is spelled.
///
/// `parent` is `""` for the legacy root. `key` is the field id (spec mode) or
/// [`legacy_field_key`] (legacy); only its local name is used, plus the
/// inverse marker of a `^p` key, so children under `p` and `^p` differ.
/// `slot` is the stable row id (spec mode) or the list position (legacy), 0
/// when single-valued.
pub fn child_id(parent: &str, key: &str, slot: usize) -> String {
    let inv = if key.starts_with(crate::INVERSE_PREFIX) { crate::INVERSE_PREFIX } else { "" };
    format!("{parent}{CHILD_SEGMENT}{inv}{}-{slot}", local_name(key))
}

/// Suffix of a qualified slot, in its input id (`{FIELD_KEY}{i}{SLOT_KEY}{k}`),
/// its picker child key and its error cell key ([`slot_cell`]).
pub const SLOT_KEY: &str = "s";

/// `{base}s{k}`: the one place the slot suffix is formatted.
pub fn slot_key(base: &str, k: usize) -> String {
    format!("{base}{SLOT_KEY}{k}")
}

/// Between a path key and its slot suffix in an error cell key. A space never
/// occurs in an IRI or a view-only id, so a slot cell never collides with a predicate cell.
pub const SLOT_CELL_SEP: &str = " ";

/// Error cell key of slot `k` of a slotted field on path key `path_key`.
pub fn slot_cell(path_key: &str, k: usize) -> String {
    slot_key(&format!("{path_key}{SLOT_CELL_SEP}"), k)
}

/// True when `node` is `ancestor` or a descendant of it in the [`child_id`]
/// scheme (segment boundary required: `a/n/x-10` is not within `a/n/x-1`).
pub fn node_within(ancestor: &str, node: &str) -> bool {
    node.strip_prefix(ancestor).is_some_and(|rest| rest.is_empty() || rest.starts_with(CHILD_SEGMENT))
}

/// Key of a legacy (`IrFormLayout`) field in [`child_id`]: the property name.
pub fn legacy_field_key(prop: &str) -> String {
    prop.to_string()
}

impl FormTree {
    pub fn new(root: &str) -> Self {
        Self { root: root.to_string(), nodes: BTreeMap::new() }
    }

    /// Adds (or replaces) node `id`. `concept` is an IRI or a bare name.
    pub fn add(&mut self, id: &str, concept: &str, fields: Vec<String>) {
        let node = Node {
            concept: local_name(concept).to_string(),
            fields: fields.into_iter().collect(),
            ..Default::default()
        };
        self.nodes.insert(id.to_string(), node);
    }

    pub fn root(&self) -> &str {
        &self.root
    }

    pub fn contains(&self, id: &str) -> bool {
        self.nodes.contains_key(id)
    }

    /// Ids of the nodes whose concept has local name `concept_local`.
    pub fn nodes_of<'a>(&'a self, concept_local: &'a str) -> impl Iterator<Item = &'a str> + 'a {
        self.nodes
            .iter()
            .filter(move |(_, n)| n.concept == concept_local)
            .map(|(id, _)| id.as_str())
    }

    /// Path keys of a legacy layout: each `form.fields[].property` mapped
    /// to its [`crate::property_key`] (`predicate_iri`, `^iri` for an inverse host). Pass the flattened concept
    /// (inherited properties included); unknown names are skipped.
    pub fn layout_fields(concept: &dolfin_ir::IrConcept) -> Vec<String> {
        concept
            .form
            .fields
            .iter()
            .filter_map(|f| concept.properties.iter().find(|p| p.name == f.property))
            .map(crate::property_key)
            .collect()
    }

    /// Sets node `id`'s cross-field pairs (owner, other predicate IRI): an
    /// order result on the owner is also shown on the other field. No-op on
    /// an unknown node.
    pub fn add_pairs(&mut self, id: &str, pairs: Vec<(String, String)>) {
        if let Some(n) = self.nodes.get_mut(id) {
            n.pairs = pairs;
        }
    }

    /// Sets the slot cells of the slotted field on `path_key` of node `id`, and
    /// registers each cell as rendered (so rule 4 never demotes a slot result to
    /// a banner). No-op on an unknown node; call after [`Self::add`].
    pub fn add_slots(&mut self, id: &str, path_key: &str, slots: Vec<SlotCell>) {
        if let Some(n) = self.nodes.get_mut(id) {
            n.fields.extend(slots.iter().map(|s| s.cell.clone()));
            n.slots.insert(path_key.to_string(), slots);
        }
    }

    /// (owner, other) predicate IRIs of `spec`'s resolved cross pairs
    /// ([`FormSpec::cross_pairs`]).
    pub fn spec_pairs(spec: &FormSpec) -> Vec<(String, String)> {
        let iri = |i: usize| spec.fields[i].direct_predicate().unwrap_or_default().to_string();
        spec.cross_pairs().into_iter().map(|c| (iri(c.owner), iri(c.other))).collect()
    }

    /// Path keys of `spec`'s top-level single-step fields (`p`, `^p`), and
    /// the `id` of its view-only (7.4) fields. A nested field gives its own
    /// link predicate but not its inner fields: those belong to the child
    /// node. A view-only id contains `<`, a predicate key never does
    /// (`split_key`), so neither can mask the other. A view-only Nested field
    /// is left out: `nested_view` has no issues slot for it, its error stays
    /// in the banner. The fields of the chosen node-level `sh:or`/`sh:xone`
    /// variant (`chosen`, an index into `spec.variants`) are included too,
    /// common ones first, deduped. The other variants' fields are not
    /// rendered, so they are left out: a result on one falls to rule 4
    /// (banner, label = local name). `None` (no variants, unselected,
    /// ambiguous, no match) or out of range → common fields only. The caller
    /// infers `chosen`: this crate stays free of the widgets.
    pub fn spec_fields(spec: &FormSpec, chosen: Option<usize>) -> Vec<String> {
        let variant = chosen.and_then(|i| spec.variants.as_ref()?.variants.get(i)).into_iter().flat_map(|v| &v.fields);
        let mut out: Vec<String> = Vec::new();
        for k in spec.fields.iter().chain(variant).filter_map(|f| match &f.path {
            Path::Predicate { .. } => Some(f.path.key()),
            _ if f.view_only() && !matches!(f.value_kind, ValueKind::Nested { .. }) => Some(f.id.clone()),
            _ => None,
        }) {
            // Vec, not a set: the order (common first) is kept; a spec has few fields.
            if !out.contains(&k) {
                out.push(k);
            }
        }
        out
    }
}

/// Places every result (rules in order):
/// 1. non-empty `details` → map the details, each by its own focus and path;
///    the parent's own text is generic ("does not conform") and is dropped;
/// 2. focus not in the tree → banner of the root;
/// 3. complex path equal to a view-only field's id rendered on that node →
///    that field; any other complex path, or no path → banner of the focus node;
/// 4. predicate not rendered on that node → banner of the focus node, with
///    `label` = the predicate's local name;
/// 5. otherwise → the field (focus, predicate); a `sh:lessThan` /
///    `sh:lessThanOrEquals` result is also put on the other field of each
///    pair of that node owned by the predicate ([`FormTree::add_pairs`]), so
///    a report naming only the owner marks both sides. A
///    `sh:qualifiedMinCount` / `sh:qualifiedMaxCount` result on a slotted
///    predicate goes instead to the slot cell(s) whose own min (Min) or max
///    (Max) count the draft violates ([`FormTree::add_slots`]); if no slot
///    violates that bound, it stays on the field cell. A `sh:minCount` result
///    on that predicate is then dropped when a `sh:qualifiedMinCount` result
///    of at least its severity went to a slot cell: the slot error already
///    says a value is missing.
///
/// Then each list is stably sorted by severity (Violation, Warning, Info),
/// and identical issues (same severity, message, label) in one cell or banner
/// are shown once (a `sh:detail` leaf repeated top-level, a result repeated
/// per value node). Known limits, intended: two components rendering the same
/// text collapse into one line; gate results differing only by `value`
/// (dropped by [`GateResult`]) show once.
pub fn map(results: &[ShaclResult], tree: &FormTree, lang: &str) -> FormErrors {
    let mut out = FormErrors::default();
    place_all(results, tree, lang, &mut out);
    for v in out.fields.values_mut().chain(out.banners.values_mut()) {
        v.sort_by_key(|i| i.severity);
        // After the stable sort, so display order is unchanged.
        // ponytail: O(n²) per cell, n is a handful
        let mut seen: Vec<Issue> = Vec::new();
        v.retain(|i| !seen.contains(i) && {
            seen.push(i.clone());
            true
        });
    }
    out
}

/// The ONE ownership rule. Drops results whose focus this submission does not
/// write (the gate report covers the whole stored graph). `None` keeps all
/// (public form: Agrafe already scoped the report). Applied to `details`
/// too; a parent whose details were all foreign is dropped (its own text is
/// generic). Foci are bare IRIs / `_:` ids (post-`From`, pre-aliasing).
pub fn keep_written(results: Vec<ShaclResult>, written: Option<&BTreeSet<String>>) -> Vec<ShaclResult> {
    let Some(w) = written else { return results };
    results
        .into_iter()
        .filter_map(|mut r| {
            if r.details.is_empty() {
                return w.contains(&r.focus_node).then_some(r);
            }
            r.details = keep_written(std::mem::take(&mut r.details), Some(w));
            (!r.details.is_empty()).then_some(r)
        })
        .collect()
}

/// `sh:detail` flattened to leaves, as the gate's flat results.
pub fn leaves(rs: &[ShaclResult]) -> Vec<ShaclResult> {
    rs.iter().flat_map(|r| if r.details.is_empty() { vec![r.clone()] } else { leaves(&r.details) }).collect()
}

/// Slot cells of `p` on `node` whose own bound a qualified result names
/// (Min → `under_min`, Max → `over_max`); empty for any other component.
fn slot_targets<'a>(node: &'a Node, p: &str, component: &str) -> Vec<&'a SlotCell> {
    let comp = local_name(component);
    node.slots
        .get(p)
        .into_iter()
        .flatten()
        .filter(|s| {
            (comp == QUALIFIED_MIN_COUNT_COMPONENT && s.under_min)
                || (comp == QUALIFIED_MAX_COUNT_COMPONENT && s.over_max)
        })
        .collect()
}

fn place_all(results: &[ShaclResult], tree: &FormTree, lang: &str, out: &mut FormErrors) {
    let leaves = leaves(results);
    // (focus, predicate) whose sh:qualifiedMinCount went to an under-min slot: that slot's
    // error explains the missing value, so the field's own sh:minCount is not shown too.
    let mut explained: BTreeMap<(&str, &str), Severity> = BTreeMap::new();
    for r in &leaves {
        let (Some(node), Some(ResultPath::Predicate(p))) = (tree.nodes.get(&r.focus_node), &r.path) else { continue };
        if local_name(&r.component) == QUALIFIED_MIN_COUNT_COMPONENT
            && node.fields.contains(p)
            && !slot_targets(node, p, &r.component).is_empty()
        {
            let e = explained.entry((r.focus_node.as_str(), p.as_str())).or_insert(r.severity);
            *e = (*e).min(r.severity);
        }
    }
    for r in &leaves {
        let issue = |label| Issue { severity: r.severity, message: message(r, lang), label };
        let Some(node) = tree.nodes.get(&r.focus_node) else {
            out.banners.entry(tree.root.clone()).or_default().push(issue(None));
            continue;
        };
        match &r.path {
            Some(ResultPath::Predicate(p)) if node.fields.contains(p) => {
                // ponytail: routing reads the draft's partition (first match, stated rdf:type, no
                // qualifiedValueShapesDisjoint; an untyped picked IRI counts as "other"), not the
                // validator: rudof's sourceShape is the property shape and GateResult has none.
                // Upgrade: the validator carries the qualified value shape, matched to `Slot.shape`.
                if local_name(&r.component) == MIN_COUNT_COMPONENT
                    && explained.get(&(r.focus_node.as_str(), p.as_str())).is_some_and(|s| *s <= r.severity)
                {
                    continue;
                }
                let targets = slot_targets(node, p, &r.component);
                if !targets.is_empty() {
                    for s in targets {
                        out.fields.entry((r.focus_node.clone(), s.cell.clone())).or_default().push(issue(None));
                    }
                    continue;
                }
                out.fields.entry((r.focus_node.clone(), p.clone())).or_default().push(issue(None));
                if [LESS_THAN_COMPONENT, LESS_THAN_OR_EQUALS_COMPONENT].contains(&local_name(&r.component)) {
                    for (_, other) in node.pairs.iter().filter(|(o, x)| o == p && node.fields.contains(x)) {
                        out.fields.entry((r.focus_node.clone(), other.clone())).or_default().push(issue(None));
                    }
                }
            }
            Some(ResultPath::Predicate(p)) => {
                out.banners.entry(r.focus_node.clone()).or_default().push(issue(Some(local_name(p).to_string())));
            }
            Some(ResultPath::Complex(t)) if node.fields.contains(t) => {
                out.fields.entry((r.focus_node.clone(), t.clone())).or_default().push(issue(None));
            }
            None | Some(ResultPath::Complex(_)) => {
                out.banners.entry(r.focus_node.clone()).or_default().push(issue(None));
            }
        }
    }
}

/// Text of `r` for language `lang`: the exact tag (case-insensitive), then
/// the same primary subtag, then the first message (untagged first, then the
/// lowest tag), else the [`template`] of its component (decision 4.4).
/// Gate defaults never get here: [`GateResult::message`] is not read.
/// Differs from [`crate::pick_label`] on purpose (rule 2 of decision 4.4 puts
/// untagged before en/fr); do not merge.
pub fn message(r: &ShaclResult, lang: &str) -> String {
    let primary = |t: &str| t.split('-').next().unwrap_or("").to_ascii_lowercase();
    let m = &r.messages;
    m.iter()
        .find(|(t, _)| !t.is_empty() && t.eq_ignore_ascii_case(lang))
        .or_else(|| m.iter().find(|(t, _)| !t.is_empty() && primary(t) == primary(lang)))
        .or_else(|| m.iter().next()) // BTreeMap: "" sorts first
        .map(|(_, s)| s.clone())
        .unwrap_or_else(|| template(&r.component, lang))
}

/// (component local name, en, fr). Others fall back to their local name (decision 4.4).
/// ponytail: parameter-free; neither engine reports sh:minCount etc. Add a params
/// arg when a source carries them.
const TEMPLATES: &[(&str, &str, &str)] = &[
    (MIN_COUNT_COMPONENT, "This field is required.", "Ce champ est obligatoire."),
    ("MaxCountConstraintComponent", "Too many values.", "Trop de valeurs."),
    ("DatatypeConstraintComponent", "Wrong value type.", "Type de valeur incorrect."),
    ("PatternConstraintComponent", "The value does not match the expected format.", "La valeur ne respecte pas le format attendu."),
    ("InConstraintComponent", "The value is not one of the allowed choices.", "La valeur ne fait pas partie des choix autorisés."),
    ("NodeKindConstraintComponent", "Wrong kind of value.", "Nature de valeur incorrecte."),
    (CLASS_COMPONENT, "The value is not of the expected class.", "La valeur n'est pas de la classe attendue."),
    ("MinLengthConstraintComponent", "The value is too short.", "La valeur est trop courte."),
    ("MaxLengthConstraintComponent", "The value is too long.", "La valeur est trop longue."),
    ("MinInclusiveConstraintComponent", "The value is too small.", "La valeur est trop petite."),
    ("MinExclusiveConstraintComponent", "The value is too small.", "La valeur est trop petite."),
    ("MaxInclusiveConstraintComponent", "The value is too large.", "La valeur est trop grande."),
    ("MaxExclusiveConstraintComponent", "The value is too large.", "La valeur est trop grande."),
    ("HasValueConstraintComponent", "A required value is missing.", "Une valeur requise manque."),
    ("LanguageInConstraintComponent", "Language not allowed.", "Langue non autorisée."),
    ("UniqueLangConstraintComponent", "Only one value per language.", "Une seule valeur par langue."),
    ("ClosedConstraintComponent", "This property is not allowed here.", "Cette propriété n'est pas autorisée ici."),
    ("EqualsConstraintComponent", "The values must be equal to those of another property.", "Les valeurs doivent être égales à celles d'une autre propriété."),
    ("DisjointConstraintComponent", "The values must differ from those of another property.", "Les valeurs doivent différer de celles d'une autre propriété."),
    (LESS_THAN_COMPONENT, "The value must be less than another value.", "La valeur doit être inférieure à une autre valeur."),
    (LESS_THAN_OR_EQUALS_COMPONENT, "The value must not exceed another value.", "La valeur ne doit pas dépasser une autre valeur."),
    ("NotConstraintComponent", "The entry matches a forbidden shape.", "La saisie correspond à une forme interdite."),
    ("AndConstraintComponent", "The entry does not meet all the required conditions.", "La saisie ne remplit pas toutes les conditions requises."),
    ("OrConstraintComponent", "The entry meets none of the allowed alternatives.", "La saisie ne remplit aucune des alternatives autorisées."),
    ("XoneConstraintComponent", "The entry must meet exactly one alternative.", "La saisie doit remplir exactement une alternative."),
    ("NodeConstraintComponent", "The value does not have the expected structure.", "La valeur n'a pas la structure attendue."),
    ("PropertyConstraintComponent", "A nested value is invalid.", "Une valeur imbriquée est invalide."),
    (QUALIFIED_MIN_COUNT_COMPONENT, "Not enough values of the required kind.", "Pas assez de valeurs du type requis."),
    (QUALIFIED_MAX_COUNT_COMPONENT, "Too many values of this kind.", "Trop de valeurs de ce type."),
];
const GENERIC: (&str, &str) = ("Invalid value.", "Valeur invalide.");

/// Tier A widget-format errors read by `form_layout::value_format_error` /
/// `url_value_error`. One variant per text, so a missing text or a misspelled
/// kind is a compile error (no string keys, no [`GENERIC`] fallback).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FormatError {
    Email,
    Int,
    Number,
    Unit,
    Date,
    Time,
    DateTime,
    Duration,
    Url,
    /// A language-tagged text with no language chosen.
    Lang,
    /// A language tag that is not BCP 47.
    LangTag,
}

impl FormatError {
    /// The text in `lang` (French for `fr*`, English otherwise).
    pub fn text(self, lang: &str) -> &'static str {
        let pair = match self {
            Self::Email => ("Enter a valid email address.", "Saisissez une adresse e-mail valide."),
            Self::Int => ("Enter a whole number.", "Saisissez un nombre entier."),
            Self::Number => ("Enter a number.", "Saisissez un nombre."),
            Self::Unit => ("Choose a unit.", "Choisissez une unité."),
            Self::Date => ("Enter a date (YYYY-MM-DD).", "Saisissez une date (AAAA-MM-JJ)."),
            Self::Time => ("Enter a time (HH:MM).", "Saisissez une heure (HH:MM)."),
            Self::DateTime => ("Enter a date and time (YYYY-MM-DDTHH:MM).", "Saisissez une date et une heure (AAAA-MM-JJThh:mm)."),
            Self::Duration => ("Enter an ISO 8601 duration (e.g. P1DT2H).", "Saisissez une durée ISO 8601 (ex. P1DT2H)."),
            Self::Url => ("Enter a valid URL (e.g. https://example.org).", "Saisissez une URL valide (ex. https://exemple.org)."),
            Self::Lang => ("Choose a language.", "Choisissez une langue."),
            Self::LangTag => ("Enter a valid language tag (e.g. en, fr-CA).", "Saisissez une balise de langue valide (ex. en, fr-CA)."),
        };
        pick_lang(pair, lang)
    }
}

/// Whether `component` (with local name `local`) names a core SHACL
/// component: a bare name, a full `sh:` IRI or a `sh:` CURIE.
fn is_core(component: &str, local: &str) -> bool {
    local.len() == component.len()
        || component.strip_prefix(SH).or_else(|| component.strip_prefix(SH_PREFIX)) == Some(local)
}

/// Fallback text for a constraint component, given as a full `sh:` IRI, a
/// `sh:` CURIE or a bare local name. French for `fr*`, English otherwise. The
/// core table applies only to those; any other component (a custom
/// `ex:MinCountConstraintComponent` included) gives its local name, an empty
/// one [`GENERIC`].
pub fn template(component: &str, lang: &str) -> String {
    let local = component.rsplit(['#', '/', ':']).next().unwrap_or(component);
    let Some((_, en, fr)) = TEMPLATES.iter().find(|(c, ..)| is_core(component, local) && *c == local) else {
        return if local.is_empty() { pick_lang(GENERIC, lang) } else { local }.to_string();
    };
    pick_lang((en, fr), lang).to_string()
}

/// Languages the built-in texts ([`template`], [`FormatError::text`],
/// [`blank_instance`], [`kept_value`], [`pending_create_text`]) are written in.
/// Keep next to `TEMPLATES`: a new language is a column in every
/// `TEMPLATES`/`GENERIC`/`BLANK_INSTANCE`/`KEPT_VALUE`/`PENDING_CREATE` row, a pair
/// element in every `FormatError::text` arm, and a branch in `pick_lang`.
pub const TEMPLATE_LANGS: &[&str] = &["en", "fr"];

const BLANK_INSTANCE: (&str, &str) = ("unnamed instance", "instance sans nom");

/// How a blank-node instance reads in a message of language `lang`.
pub fn blank_instance(lang: &str) -> &'static str {
    pick_lang(BLANK_INSTANCE, lang)
}

const KEPT_VALUE: (&str, &str) = ("Stored value kept", "Valeur enregistrée conservée");

/// Prefix of a gate note on a locked field's stored values (Formol edit).
pub fn kept_value(lang: &str) -> &'static str {
    pick_lang(KEPT_VALUE, lang)
}

const PENDING_CREATE: (&str, &str) =
    ("Confirm or cancel the new {} first", "Confirmez ou annulez d'abord le nouvel élément : {}");

/// Submit-gate text of an open, unconfirmed "Create new <title>" panel.
pub fn pending_create_text(title: &str, lang: &str) -> String {
    pick_lang(PENDING_CREATE, lang).replace("{}", title)
}

/// Whether a (bracket-stripped) focus id names a blank node.
pub fn is_blank(focus: &str) -> bool {
    focus.starts_with(crate::BLANK_PREFIX)
}

fn pick_lang<'a>((en, fr): (&'a str, &'a str), lang: &str) -> &'a str {
    if lang.to_ascii_lowercase().starts_with("fr") { fr } else { en }
}

/// Only a Violation blocks; Warning and Info are shown only.
fn blocking(v: &[Issue]) -> bool {
    v.iter().any(|i| i.severity == Severity::Violation)
}

impl FormErrors {
    pub fn field(&self, node: &str, path: &str) -> &[Issue] {
        self.fields.get(&(node.to_string(), path.to_string())).map_or(&[], Vec::as_slice)
    }

    pub fn banner(&self, node: &str) -> &[Issue] {
        self.banners.get(node).map_or(&[], Vec::as_slice)
    }

    /// Only a Violation blocks submit; Warning and Info are shown only.
    pub fn blocks_submit(&self) -> bool {
        self.fields.values().chain(self.banners.values()).any(|v| blocking(v))
    }

    /// Field cells on `node` or under it ([`node_within`]) that block
    /// ([`Self::blocks_submit`]'s rule).
    pub fn blocking_cells_within<'a>(&'a self, node: &'a str) -> impl Iterator<Item = &'a (String, String)> + 'a {
        self.fields.iter().filter(move |((n, _), v)| node_within(node, n) && blocking(v)).map(|(k, _)| k)
    }

    /// Any issue on `node` or a node under it ([`node_within`]).
    pub fn subtree_has_issues(&self, node: &str) -> bool {
        self.fields.keys().any(|(n, _)| node_within(node, n)) || self.banners.keys().any(|n| node_within(node, n))
    }

    /// Replaces the issues of one field cell; empty clears it. For per-cell
    /// producers (tier A live checks) that cannot rebuild a whole report.
    pub fn set_field(&mut self, node: &str, path: &str, mut issues: Vec<Issue>) {
        let key = (node.to_string(), path.to_string());
        if issues.is_empty() {
            self.fields.remove(&key);
        } else {
            issues.sort_by_key(|i| i.severity);
            self.fields.insert(key, issues);
        }
    }
}

// ---- gate wire types (Agrafe `validation_json`), moved from formol-web ----

/// The `…/validate/triples` JSON report. `focus_node` and `path` are
/// N-Triples text; [`ShaclResult::from`] is the only place that unwraps them.
#[derive(Debug, Clone, Deserialize, Serialize, Default)]
pub struct GateReport {
    pub conforms: bool,
    #[serde(default)]
    pub results: Vec<GateResult>,
}

#[derive(Debug, Clone, Deserialize, Serialize, Default)]
pub struct GateResult {
    /// `<iri>` or `_:b0`.
    pub focus_node: String,
    /// `rust/shacl` path Display: `<iri>`, `^<..>`, `(<a>/<b>)`, `(<a>|<b>)`, ...
    #[serde(default)]
    pub path: Option<String>,
    /// Local name for `sh:` components (`MinCountConstraintComponent`), full
    /// IRI otherwise.
    #[serde(default)]
    pub component: String,
    /// Local name (`Violation`).
    #[serde(default)]
    pub severity: String,
    /// Author text OR the engine's English default, indistinguishable: never
    /// read, kept for wire compatibility (decision 4.4).
    #[serde(default)]
    pub message: Option<String>,
    /// Only real `sh:message` literals; absent in pre-4.4 JSON (empty: template shown).
    #[serde(default)]
    pub messages: Vec<GateMessage>,
    /// Local name of the owning node shape's class.
    #[serde(default)]
    pub concept: Option<String>,
}

/// Field-gate 422 of Agrafe's public submit/derive (`{"errors":[…]}`): the ONE
/// definition of its wire keys; Agrafe serializes it, Formol deserializes it.
/// Superset of the signed-in `{index, message}` shape (`api_gateway::TripleError`).
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
pub struct GateError {
    /// Position of the refused triple in the submission's triples.
    pub index: usize,
    pub message: String,
    /// Agrafe `minted` numbering (= Formol `node_ids` index) of the instance
    /// the triple belongs to. Absent: index out of range, or an older Agrafe.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub block: Option<usize>,
    /// The field's error key ([`crate::property_key`]; `^iri` for an inverse
    /// field). Absent with a `block`: that block's own `rdf:type`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
}

/// The body of the field-gate 422 (see [`GateError`]).
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
pub struct GateErrors {
    pub errors: Vec<GateError>,
}

/// One real `sh:message` literal. Untagged is `None` in `shacl`, `null` in JSON
/// and `""` in [`LangMap`]; the only conversion is in `From<&GateResult>`.
#[derive(Debug, Clone, Deserialize, Serialize, Default, PartialEq)]
pub struct GateMessage {
    #[serde(default)]
    pub lang: Option<String>,
    pub text: String,
}

/// `<inner>` → `Some(inner)`, else `None`. The one N-Triples `<>` stripper.
fn strip_angle(s: &str) -> Option<&str> {
    s.strip_prefix('<').and_then(|i| i.strip_suffix('>'))
}

/// `<iri>` → `iri`; anything else (`_:b0`) unchanged.
fn unwrap_nt(s: &str) -> &str {
    let s = s.trim();
    strip_angle(s).unwrap_or(s)
}

/// Prefix of a SHACL CURIE as the gate may spell it (`sh:Warning`).
const SH_PREFIX: &str = "sh:";

/// [`unwrap_nt`], then the text after the last `#`, `/` or `:`. Gate-only:
/// the shared `local_name` does not split on `:` (`urn:x:Foo` callers).
fn sh_local(s: &str) -> &str {
    let s = unwrap_nt(s);
    s.rsplit(['#', '/', ':']).next().unwrap_or(s)
}

impl From<&GateResult> for ShaclResult {
    fn from(g: &GateResult) -> Self {
        let path = g.path.as_deref().map(|p| {
            let p = p.trim();
            let (step, inverse) = match p.strip_prefix(crate::INVERSE_PREFIX) {
                Some(rest) => (rest, true),
                None => (p, false),
            };
            match strip_angle(step) {
                Some(iri) if !iri.contains(['<', '>']) => ResultPath::Predicate(crate::key_of(iri, inverse)),
                _ => ResultPath::Complex(p.to_string()),
            }
        });
        // Unknown severities block: the gate decides anyway.
        let severity = match sh_local(&g.severity).to_ascii_lowercase().as_str() {
            "warning" => Severity::Warning,
            "info" => Severity::Info,
            _ => Severity::Violation,
        };
        let component = unwrap_nt(&g.component);
        ShaclResult {
            focus_node: unwrap_nt(&g.focus_node).to_string(),
            path,
            severity,
            component: match component.strip_prefix(SH_PREFIX) {
                Some(local) => format!("{SH}{local}"),
                None if !component.contains(':') => format!("{SH}{component}"),
                None => component.to_string(),
            },
            messages: g.messages.iter().map(|m| (m.lang.clone().unwrap_or_default(), m.text.clone())).collect(),
            details: Vec::new(),
            value: None,
            source_shape: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Field, ValueKind, Variant, VariantMode, VariantSet};

    #[test]
    fn pending_create_text_picks_language() {
        assert_eq!(pending_create_text("Author", "en"), "Confirm or cancel the new Author first");
        for l in ["fr", "fr-CA"] {
            let t = pending_create_text("Author", l);
            assert!(t.contains("Confirmez ou annulez") && t.contains("Author"), "{t}");
        }
        assert_eq!(pending_create_text("Author", "de"), "Confirm or cancel the new Author first");
    }

    #[test]
    fn gate_errors_wire_keys_and_old_shape() {
        let e = GateError { index: 0, message: "m".into(), block: None, path: None };
        assert_eq!(serde_json::to_value(&e).unwrap(), serde_json::json!({"index": 0, "message": "m"}));
        let old: GateErrors = serde_json::from_str(r#"{"errors":[{"index":1,"message":"m"}]}"#).unwrap();
        assert_eq!(old.errors, vec![GateError { index: 1, message: "m".into(), block: None, path: None }]);
        let full: GateErrors =
            serde_json::from_str(r#"{"errors":[{"index":1,"message":"m","block":2,"path":"x#p"}]}"#).unwrap();
        assert_eq!((full.errors[0].block, full.errors[0].path.as_deref()), (Some(2), Some("x#p")));
        assert!(serde_json::from_str::<GateErrors>(r#"{"conforms":false,"results":[]}"#).is_err());
    }

    fn gres(focus: &str) -> ShaclResult {
        ShaclResult::from(&GateResult {
            focus_node: format!("<{focus}>"),
            component: "NodeConstraintComponent".into(),
            severity: "Violation".into(),
            ..Default::default()
        })
    }

    fn written(ids: &[&str]) -> BTreeSet<String> {
        ids.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn error_map_keep_written_none_keeps_all() {
        let rs = vec![gres("http://ex/old"), gres("http://ex/new")];
        assert_eq!(keep_written(rs, None).len(), 2);
    }

    #[test]
    fn error_map_keep_written_drops_foreign_focus() {
        let rs = vec![gres("http://ex/old"), gres("http://ex/new")];
        let w = written(&["http://ex/new"]);
        let out = keep_written(rs, Some(&w));
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].focus_node, "http://ex/new");
    }

    #[test]
    fn error_map_keep_written_filters_details() {
        let w = written(&["http://ex/new"]);
        let mut parent = gres("http://ex/new");
        parent.details = vec![gres("http://ex/new"), gres("http://ex/old")];
        let out = keep_written(vec![parent.clone()], Some(&w));
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].details.len(), 1);
        assert_eq!(out[0].details[0].focus_node, "http://ex/new");

        parent.details = vec![gres("http://ex/old")];
        assert!(keep_written(vec![parent], Some(&w)).is_empty());
    }

    #[test]
    fn format_error_texts_fr_en() {
        use FormatError::*;
        // Manual list: add a variant here when one is added to the enum.
        const ALL: [FormatError; 11] = [Email, Int, Number, Unit, Date, Time, DateTime, Duration, Url, Lang, LangTag];
        for e in ALL {
            assert!(!e.text("fr").is_empty(), "{e:?}");
            assert_ne!(e.text("fr"), e.text("en"), "{e:?}");
            assert_eq!(e.text("fr-CA"), e.text("fr"), "{e:?}");
            assert_eq!(e.text("de"), e.text("en"), "{e:?}");
            assert_ne!(e.text("fr"), GENERIC.1, "{e:?}");
            assert_ne!(e.text("en"), GENERIC.0, "{e:?}");
        }
        assert_eq!(Int.text("fr"), "Saisissez un nombre entier.");
    }

    #[test]
    fn blank_instance_picks_language() {
        assert_eq!(blank_instance("fr"), "instance sans nom");
        assert_eq!(blank_instance("en"), "unnamed instance");
        assert_eq!(blank_instance("de"), "unnamed instance");
    }

    #[test]
    fn kept_value_picks_language() {
        assert_eq!(kept_value("fr-FR"), "Valeur enregistrée conservée");
        assert_eq!(kept_value(""), "Stored value kept");
    }

    #[test]
    fn is_blank_matches_prefix() {
        assert!(is_blank("_:b0"));
        assert!(!is_blank("http://ex.org/x"));
        assert!(!is_blank(""));
    }

    #[test]
    fn blocking_cells_within_filters_subtree_and_severity() {
        let mut e = FormErrors::default();
        let (a0, a1) = (child_id("P", "a", 0), child_id("P", "a", 1));
        let v = |s| vec![Issue { severity: s, message: "m".into(), label: None }];
        e.set_field(&a0, "q", v(Severity::Violation));
        e.set_field(&a1, "q", v(Severity::Warning));
        e.set_field("Q", "q", v(Severity::Violation));
        let got: Vec<_> = e.blocking_cells_within("P").cloned().collect();
        assert_eq!(got, vec![(a0, "q".to_string())]);
    }

    #[test]
    fn error_map_set_field_replaces_and_clears() {
        let mut e = FormErrors::default();
        let i = Issue { severity: Severity::Violation, message: "m".into(), label: None };
        e.set_field("", "http://ex.org/p", vec![i]);
        assert_eq!(e.field("", "http://ex.org/p").len(), 1);
        assert!(e.blocks_submit());
        e.set_field("", "http://ex.org/p", vec![]);
        assert!(e.field("", "http://ex.org/p").is_empty());
        assert!(!e.subtree_has_issues(""));
    }

    #[test]
    fn node_within_matches_child_id() {
        let c = child_id("", "a", 1);
        let g = child_id(&c, "b", 0);
        assert!(node_within("", ""));
        assert!(node_within("", &c));
        assert!(node_within(&c, &c));
        assert!(node_within(&c, &g));
        assert!(!node_within(&child_id("", "a", 2), &c));
        assert!(!node_within(&child_id("", "a", 1), &child_id("", "a", 10)));
    }

    const P: &str = "http://ex/name";
    const ROOT: &str = "urn:formol:draft";

    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Placement {
        Field,
        Banner,
        NestedField,
    }

    fn tree() -> FormTree {
        let mut t = FormTree::new(ROOT);
        t.add(ROOT, "http://ex/Person", vec![P.into(), "http://ex/addr".into()]);
        t.add(&child_id(ROOT, "addr", 0), "Address", vec!["http://ex/city".into()]);
        t
    }
    fn rudof(local: &str, path: Option<&str>) -> ShaclResult {
        ShaclResult {
            focus_node: ROOT.into(),
            path: path.map(|p| ResultPath::Predicate(p.into())),
            severity: Severity::Violation,
            component: format!("{SH}{local}"),
            messages: [("en".to_string(), "m".to_string())].into(),
            details: vec![],
            ..Default::default()
        }
    }
    /// NodeConstraint on `addr` whose `sh:detail` is a MinCount on the subform's city.
    fn nested_rudof() -> ShaclResult {
        let mut leaf = rudof("MinCountConstraintComponent", Some("http://ex/city"));
        leaf.focus_node = child_id(ROOT, "addr", 0);
        let mut outer = rudof("NodeConstraintComponent", Some("http://ex/addr"));
        outer.details = vec![leaf];
        outer
    }
    /// rudof-side result with an UNTAGGED message "m", so only placement can differ from the gate.
    fn rudof_m(focus: &str, path: Option<&str>, local: &str, sev: Severity) -> ShaclResult {
        let mut r = rudof(local, path);
        r.focus_node = focus.into();
        r.severity = sev;
        r.messages = [(String::new(), "m".to_string())].into();
        r
    }
    fn gate_r(focus: &str, path: Option<&str>, comp: &str, sev: &str) -> GateResult {
        serde_json::from_value(serde_json::json!({
            "focus_node": focus, "path": path, "component": comp, "severity": sev,
            "messages": [{"lang": null, "text": "m"}]
        }))
        .unwrap()
    }
    fn gate(local: &str, path: Option<&str>) -> ShaclResult {
        let g: GateResult = serde_json::from_value(serde_json::json!({
            "focus_node": format!("<{ROOT}>"),
            "path": path.map(|p| format!("<{p}>")),
            "component": local, "severity": "Violation", "messages": [{"lang": "en", "text": "m"}], "concept": "Person"
        }))
        .unwrap();
        (&g).into()
    }
    fn place(r: &ShaclResult) -> Placement {
        let e = map(std::slice::from_ref(r), &tree(), "en");
        let nested = child_id(ROOT, "addr", 0);
        if !e.field(&nested, "http://ex/city").is_empty() {
            return Placement::NestedField;
        }
        if !e.field(ROOT, P).is_empty() {
            return Placement::Field;
        }
        assert!(!e.banner(ROOT).is_empty() || !e.banner(&nested).is_empty(), "dropped: {r:?}");
        Placement::Banner
    }

    #[test]
    fn error_map_core_components_table() {
        use Placement::*;
        // (local, rudof column, gate column). node/property differ: the gate has no sh:detail.
        let rows: &[(&str, Placement, Placement)] = &[
            (CLASS_COMPONENT, Field, Field),
            ("DatatypeConstraintComponent", Field, Field),
            ("NodeKindConstraintComponent", Field, Field),
            ("MinCountConstraintComponent", Field, Field),
            ("MaxCountConstraintComponent", Field, Field),
            ("MinExclusiveConstraintComponent", Field, Field),
            ("MinInclusiveConstraintComponent", Field, Field),
            ("MaxExclusiveConstraintComponent", Field, Field),
            ("MaxInclusiveConstraintComponent", Field, Field),
            ("MinLengthConstraintComponent", Field, Field),
            ("MaxLengthConstraintComponent", Field, Field),
            ("PatternConstraintComponent", Field, Field),
            ("LanguageInConstraintComponent", Field, Field),
            ("UniqueLangConstraintComponent", Field, Field),
            ("EqualsConstraintComponent", Field, Field),
            ("DisjointConstraintComponent", Field, Field),
            ("LessThanConstraintComponent", Field, Field),
            ("LessThanOrEqualsConstraintComponent", Field, Field),
            ("HasValueConstraintComponent", Field, Field),
            ("InConstraintComponent", Field, Field),
            ("QualifiedMinCountConstraintComponent", Field, Field),
            ("QualifiedMaxCountConstraintComponent", Field, Field),
            ("NotConstraintComponent", Banner, Banner),
            ("AndConstraintComponent", Banner, Banner),
            ("OrConstraintComponent", Banner, Banner),
            ("XoneConstraintComponent", Banner, Banner),
            ("ClosedConstraintComponent", Banner, Banner),
            ("NodeConstraintComponent", NestedField, Field),
            ("PropertyConstraintComponent", NestedField, Field),
        ];
        for (local, rcol, gcol) in rows {
            let node_level = matches!(
                *local,
                "NotConstraintComponent" | "AndConstraintComponent" | "OrConstraintComponent" | "XoneConstraintComponent"
            );
            let path = if *local == "ClosedConstraintComponent" {
                Some("http://ex/unrendered")
            } else if node_level {
                None
            } else {
                Some(P)
            };
            let mut r = rudof(local, path);
            let g = gate(local, path);
            if matches!(*local, "NodeConstraintComponent" | "PropertyConstraintComponent") {
                r.details = nested_rudof().details;
            }
            assert_eq!(place(&r), *rcol, "rudof {local}");
            assert_eq!(place(&g), *gcol, "gate {local}");
        }
    }

    #[test]
    fn error_map_nested_focus_goes_to_subform() {
        for parent in [ROOT, ""] {
            let c = child_id(parent, "addr", 0);
            let mut t = FormTree::new(parent);
            t.add(parent, "P", vec![]);
            t.add(&c, "A", vec!["http://ex/city".into()]);
            let mut r = rudof("MinCountConstraintComponent", Some("http://ex/city"));
            r.focus_node = c.clone();
            assert_eq!(map(&[r], &t, "en").field(&c, "http://ex/city").len(), 1);
        }
    }

    #[test]
    fn slot_cell_spelling() {
        assert_eq!(slot_cell("p", 2), "p s2");
        assert_eq!(slot_key("x", 1), "xs1");
    }

    /// `tree()` with three slots on `P`; slot 0 is under min (`u`) / over max (`o`).
    fn slot_tree(u: bool, o: bool) -> FormTree {
        let mut t = tree();
        t.add_slots(
            ROOT,
            P,
            vec![
                SlotCell { cell: slot_cell(P, 0), under_min: u, over_max: o },
                SlotCell { cell: slot_cell(P, 1), ..Default::default() },
                SlotCell { cell: slot_cell(P, 2), ..Default::default() },
            ],
        );
        t
    }
    /// Like `rudof`, but with its own message so per-cell dedup cannot merge two results.
    fn rudof_msg(local: &str, path: Option<&str>, msg: &str) -> ShaclResult {
        let mut r = rudof(local, path);
        r.messages = [("en".to_string(), msg.to_string())].into();
        r
    }
    fn texts(issues: &[Issue]) -> Vec<&str> {
        let mut v: Vec<&str> = issues.iter().map(|i| i.message.as_str()).collect();
        v.sort();
        v
    }

    /// 1645: a field's minCount is hidden only when a qualifiedMinCount of at least its
    /// severity was routed to an under-min slot.
    #[test]
    fn qualified_min_slot_error_suppresses_field_min_only_when_routed() {
        let q = |l: &str, m: &str| rudof_msg(l, Some(P), m);
        // minCount alone: stays.
        let m = map(&[q(MIN_COUNT_COMPONENT, "min")], &slot_tree(true, false), "en");
        assert_eq!(texts(m.field(ROOT, P)), ["min"]);
        // QualifiedMin but no under-min slot: not routed, both stay on the field cell.
        let m = map(
            &[q(QUALIFIED_MIN_COUNT_COMPONENT, "qmin"), q(MIN_COUNT_COMPONENT, "min")],
            &slot_tree(false, false),
            "en",
        );
        assert_eq!(texts(m.field(ROOT, P)), ["min", "qmin"]);
        // QualifiedMax routed to an over-max slot does not hide minCount.
        let m = map(
            &[q(QUALIFIED_MAX_COUNT_COMPONENT, "qmax"), q(MIN_COUNT_COMPONENT, "min")],
            &slot_tree(false, true),
            "en",
        );
        assert_eq!(texts(m.field(ROOT, &slot_cell(P, 0))), ["qmax"]);
        assert_eq!(texts(m.field(ROOT, P)), ["min"]);
        // A Warning qualified result must not hide a Violation minCount.
        let mut w = q(QUALIFIED_MIN_COUNT_COMPONENT, "qmin");
        w.severity = Severity::Warning;
        let m = map(&[w, q(MIN_COUNT_COMPONENT, "min")], &slot_tree(true, false), "en");
        assert_eq!(texts(m.field(ROOT, P)), ["min"]);
        assert_eq!(texts(m.field(ROOT, &slot_cell(P, 0))), ["qmin"]);
        assert!(m.blocks_submit());
        // Order independent: MinCount first, then QualifiedMin.
        let m = map(
            &[q(MIN_COUNT_COMPONENT, "min"), q(QUALIFIED_MIN_COUNT_COMPONENT, "qmin")],
            &slot_tree(true, false),
            "en",
        );
        assert!(m.field(ROOT, P).is_empty());
        assert_eq!(texts(m.field(ROOT, &slot_cell(P, 0))), ["qmin"]);
    }

    #[test]
    fn qualified_result_goes_to_failing_slot_cell() {
        let with = slot_tree;
        let m = map(
            &[rudof(QUALIFIED_MIN_COUNT_COMPONENT, Some(P)), rudof(MIN_COUNT_COMPONENT, Some(P))],
            &with(true, false),
            "en",
        );
        assert_eq!(m.field(ROOT, &slot_cell(P, 0)).len(), 1);
        assert!(m.field(ROOT, &slot_cell(P, 1)).is_empty());
        assert!(m.field(ROOT, &slot_cell(P, 2)).is_empty());
        assert!(m.field(ROOT, P).is_empty(), "slot 0's error explains the missing value");
        assert!(m.blocks_submit());

        // No slot under min: QualifiedMin falls back to the field cell.
        let m = map(&[rudof(QUALIFIED_MIN_COUNT_COMPONENT, Some(P))], &with(false, false), "en");
        assert_eq!(m.field(ROOT, P).len(), 1);
        assert!(m.field(ROOT, &slot_cell(P, 0)).is_empty());

        // QualifiedMax goes only to the over_max cell ...
        let m = map(&[rudof(QUALIFIED_MAX_COUNT_COMPONENT, Some(P))], &with(false, true), "en");
        assert_eq!(m.field(ROOT, &slot_cell(P, 0)).len(), 1);
        assert!(m.field(ROOT, P).is_empty());
        // ... and falls back to the field cell when no slot is over max.
        let m = map(&[rudof(QUALIFIED_MAX_COUNT_COMPONENT, Some(P))], &with(false, false), "en");
        assert_eq!(m.field(ROOT, P).len(), 1);
    }

    #[test]
    fn child_id_is_single_scheme() {
        assert_eq!(child_id("", "addr", 0), "/n/addr-0");
        assert_eq!(child_id("", "http://ex/addr", 0), child_id("", "addr", 0));
        assert_ne!(child_id("a", "k", 0), child_id("b", "k", 0));
        assert_ne!(child_id("a", "k", 0), child_id("a", "k", 1));
        assert_eq!(child_id("", &legacy_field_key("addr"), 2), "/n/addr-2");
    }

    #[test]
    fn child_id_keeps_inverse_marker() {
        assert_ne!(child_id("r", "^http://ex.org/x", 0), child_id("r", "http://ex.org/x", 0));
        assert_eq!(child_id("r", "http://ex.org/x", 0), "r/n/x-0");
        assert_eq!(child_id("r", "^http://ex.org/x", 0), "r/n/^x-0");
    }

    #[test]
    fn error_map_repeated_subforms_keyed_by_focus() {
        let (c0, c1) = (child_id(ROOT, "addr", 0), child_id(ROOT, "addr", 1));
        let mut t = tree();
        t.add(&c1, "Address", vec!["http://ex/city".into()]);
        let mk = |f: &str| {
            let mut r = rudof("MinCountConstraintComponent", Some("http://ex/city"));
            r.focus_node = f.into();
            r
        };
        let e = map(&[mk(&c0), mk(&c1)], &t, "en");
        assert_eq!(e.field(&c0, "http://ex/city").len(), 1);
        assert_eq!(e.field(&c1, "http://ex/city").len(), 1);
    }

    #[test]
    fn error_map_list_member_nodes_land_on_own_field() {
        // list of T: members n=0..2 each own a subform; results on member 2 must hit member 2's field,
        // from the gate adapter and from a rudof sh:detail under the parent node.
        let members: Vec<String> = (0..3).map(|n| child_id(ROOT, "addr", n)).collect();
        let mut t = tree();
        for m in &members[1..] {
            t.add(m, "Address", vec!["http://ex/city".into()]);
        }
        // gate: flat result, N-Triples focus on member 2
        let g = gate_r(&format!("<{}>", members[2]), Some("<http://ex/city>"), "MinCountConstraintComponent", "Violation");
        let e = map(&[(&g).into()], &t, "en");
        assert_eq!(e.field(&members[2], "http://ex/city").len(), 1);
        assert!(e.field(&members[0], "http://ex/city").is_empty());
        assert!(e.field(&members[1], "http://ex/city").is_empty());
        // rudof: outer node result on the root, detail on member 2
        let mut leaf = rudof("MinCountConstraintComponent", Some("http://ex/city"));
        leaf.focus_node = members[2].clone();
        let mut outer = rudof("NodeConstraintComponent", Some("http://ex/addr"));
        outer.details = vec![leaf];
        let e2 = map(&[outer], &t, "en");
        assert_eq!(e2.field(&members[2], "http://ex/city").len(), 1);
        assert!(e2.field(&members[1], "http://ex/city").is_empty());
    }

    #[test]
    fn error_map_no_path_banner_on_owner() {
        let c = child_id(ROOT, "addr", 0);
        let mut r = rudof("NotConstraintComponent", None);
        r.focus_node = c.clone();
        let e = map(&[r], &tree(), "en");
        assert_eq!(e.banner(&c).len(), 1);
        assert!(e.banner(ROOT).is_empty());
    }

    #[test]
    fn error_map_unknown_focus_top_banner() {
        let mut r = rudof("MinCountConstraintComponent", Some(P));
        r.focus_node = "_:b0".into();
        assert_eq!(map(&[r], &tree(), "en").banner(ROOT).len(), 1);
    }

    #[test]
    fn error_map_unrendered_path_banner_labelled() {
        let mut r = rudof("DatatypeConstraintComponent", Some("http://ex/hidden"));
        r.messages = [("en".to_string(), "bad".to_string())].into();
        let e = map(&[r], &tree(), "en");
        assert_eq!(e.banner(ROOT)[0].label.as_deref(), Some("hidden"));
        assert_eq!(e.banner(ROOT)[0].message, "bad");
    }

    #[test]
    fn error_map_complex_paths_banner() {
        // `^<iri>` names a field (error_map_inverse_path_to_field); the tree has none.
        for raw in ["^(<http://ex/a>/<http://ex/b>)", "(<http://ex/a>/<http://ex/b>)", "(<http://ex/a>|<http://ex/b>)", "(<http://ex/a>)*"] {
            let g = GateResult { focus_node: format!("<{ROOT}>"), path: Some(raw.into()), severity: "Violation".into(), ..Default::default() };
            let r: ShaclResult = (&g).into();
            assert!(matches!(r.path, Some(ResultPath::Complex(_))), "{raw}");
            let e = map(&[r], &tree(), "en");
            assert_eq!(e.banner(ROOT).len(), 1);
            assert!(e.banner(ROOT)[0].label.is_none());
        }
        // A tree rendering another view-only id still banners a non-matching path.
        let mut t = tree();
        t.add(ROOT, "http://ex/Person", vec!["(<http://ex/a>|<http://ex/b>)".into()]);
        let g = GateResult { focus_node: format!("<{ROOT}>"), path: Some("(<http://ex/a>/<http://ex/b>)".into()), severity: "Violation".into(), ..Default::default() };
        let e = map(&[(&g).into()], &t, "en");
        assert_eq!(e.banner(ROOT).len(), 1);
        assert!(e.field(ROOT, "(<http://ex/a>|<http://ex/b>)").is_empty());
    }

    const ALT: &str = "(<http://ex.org/works_with>|^<http://ex.org/works_with>)";
    const SEQ_ALT: &str = "((^<http://ex.org/works_with_source>/<http://ex.org/works_with_target>)|(^<http://ex.org/works_with_target>/<http://ex.org/works_with_source>))";
    const CHAIN: &str = "(^<http://ex.org/member_of_target>/<http://ex.org/member_of_source>)";

    fn view_only_field(id: &str, plain_seq: bool) -> Field {
        Field {
            id: id.into(),
            path: Path::Sequence { steps: vec![] },
            path_text: if plain_seq { None } else { Some(id.into()) },
            editable: crate::Editability::ReadOnly,
            min_count: 1,
            ..Default::default()
        }
    }

    fn min_count_gate(raw: &str) -> ShaclResult {
        let g = GateResult {
            focus_node: format!("<{ROOT}>"),
            path: Some(raw.into()),
            severity: "Violation".into(),
            component: format!("{SH}{MIN_COUNT_COMPONENT}"),
            ..Default::default()
        };
        (&g).into()
    }

    #[test]
    fn error_map_view_only_complex_to_field() {
        for (raw, plain) in [(ALT, false), (SEQ_ALT, false), (CHAIN, true)] {
            let spec = FormSpec { fields: vec![view_only_field(raw, plain)], ..Default::default() };
            let mut t = FormTree::new(ROOT);
            t.add(ROOT, "http://ex/C", FormTree::spec_fields(&spec, None));
            let r = min_count_gate(raw);
            assert!(matches!(&r.path, Some(ResultPath::Complex(x)) if x == raw), "{raw}");
            let e = map(&[r], &t, "en");
            assert_eq!(e.field(ROOT, raw).len(), 1, "{raw}");
            assert_eq!(e.field(ROOT, raw)[0].message, "This field is required.");
            assert!(e.banner(ROOT).is_empty(), "{raw}");
        }
    }

    #[test]
    fn error_map_view_only_complex_nested_node() {
        let spec = FormSpec { fields: vec![view_only_field(ALT, false)], ..Default::default() };
        let kid = child_id(ROOT, "addr", 0);
        let mut t = tree();
        t.add(&kid, "Address", FormTree::spec_fields(&spec, None));
        let mut r = min_count_gate(ALT);
        r.focus_node = kid.clone();
        let e = map(&[r], &t, "en");
        assert_eq!(e.field(&kid, ALT).len(), 1);
        assert!(e.banner(&kid).is_empty());
    }

    #[test]
    fn error_map_spec_fields_view_only_by_id() {
        let mut nested = view_only_field("(<http://ex/n>|^<http://ex/n>)", false);
        nested.value_kind = ValueKind::Nested { spec: Box::new(FormSpec::default()) };
        let pred = Field {
            id: "http://ex/p".into(),
            path: Path::Predicate { iri: "http://ex/p".into(), inverse: false },
            ..Default::default()
        };
        let spec = FormSpec { fields: vec![view_only_field(CHAIN, true), nested, pred.clone()], ..Default::default() };
        let got = FormTree::spec_fields(&spec, None);
        assert!(got.contains(&CHAIN.to_string()), "{got:?}"); // by id, not key()
        assert!(!got.contains(&spec.fields[0].key()), "{got:?}");
        assert!(!got.iter().any(|k| k.contains("/n>")), "{got:?}"); // view-only Nested excluded
        assert!(got.contains(&pred.path.key()), "{got:?}");
        assert_eq!(got.len(), 2);
    }

    fn pf(iri: &str) -> Field {
        Field { id: iri.into(), path: Path::Predicate { iri: iri.into(), inverse: false }, ..Default::default() }
    }

    /// Common `amount`, xone variants `iban` | `card`.
    fn xone_spec() -> FormSpec {
        let v = |iri: &str| Variant { fields: vec![pf(iri)], ..Default::default() };
        FormSpec {
            target_class: "http://ex/Payment".into(),
            fields: vec![pf("http://ex/amount")],
            variants: Some(VariantSet {
                mode: VariantMode::Xone,
                variants: vec![v("http://ex/iban"), v("http://ex/card")],
            }),
            ..Default::default()
        }
    }

    #[test]
    fn error_map_spec_fields_includes_variants() {
        let s = xone_spec();
        assert_eq!(FormTree::spec_fields(&s, Some(0)), ["http://ex/amount", "http://ex/iban"]);
        assert_eq!(FormTree::spec_fields(&s, Some(1)), ["http://ex/amount", "http://ex/card"]);
        assert_eq!(FormTree::spec_fields(&s, None), ["http://ex/amount"]);
        assert_eq!(FormTree::spec_fields(&s, Some(9)), ["http://ex/amount"]); // out of range
    }

    #[test]
    fn error_map_unchosen_variant_field_to_banner() {
        let s = xone_spec();
        let r = |p: &str| rudof("DatatypeConstraintComponent", Some(p));
        for (chosen, on_field, on_banner) in [
            (Some(0), vec!["http://ex/iban"], vec!["http://ex/card"]),
            (Some(1), vec!["http://ex/card"], vec!["http://ex/iban"]),
            (None, vec![], vec!["http://ex/iban", "http://ex/card"]),
        ] {
            let mut t = FormTree::new(ROOT);
            t.add(ROOT, &s.target_class, FormTree::spec_fields(&s, chosen));
            let all = ["http://ex/amount", "http://ex/iban", "http://ex/card"].map(r);
            let e = map(&all, &t, "en");
            assert_eq!(e.field(ROOT, "http://ex/amount").len(), 1, "{chosen:?}");
            for p in &on_field {
                assert_eq!(e.field(ROOT, p).len(), 1, "{chosen:?} {p}");
            }
            for p in &on_banner {
                assert!(e.field(ROOT, p).is_empty(), "{chosen:?} {p}");
            }
            let labels: Vec<_> = e.banner(ROOT).iter().map(|i| i.label.clone().unwrap()).collect();
            assert_eq!(labels, on_banner.iter().map(|p| local_name(p).to_string()).collect::<Vec<_>>(), "{chosen:?}");
        }
    }

    #[test]
    fn error_map_variant_field_violation_on_field() {
        let s = xone_spec();
        let mut t = FormTree::new(ROOT);
        t.add(ROOT, &s.target_class, FormTree::spec_fields(&s, Some(0)));
        let e = map(&[rudof("MinCountConstraintComponent", Some("http://ex/iban"))], &t, "en");
        assert_eq!(e.field(ROOT, "http://ex/iban").len(), 1);
        assert!(e.banner(ROOT).is_empty());
    }

    #[test]
    fn error_map_spec_fields_dedupes_common_and_variant() {
        let mut s = xone_spec();
        s.variants.as_mut().unwrap().variants[0].fields.push(pf("http://ex/amount"));
        let got = FormTree::spec_fields(&s, Some(0));
        assert_eq!(got.iter().filter(|k| *k == "http://ex/amount").count(), 1);
        assert_eq!(got.len(), 2);
        assert!(FormTree::spec_fields(&s, Some(1)).contains(&"http://ex/amount".to_string()));
    }

    #[test]
    fn error_map_same_cell_keeps_all_sorted() {
        let mk = |c: &str, s: Severity, m: &str| {
            let mut r = rudof(c, Some(P));
            r.severity = s;
            r.messages = [("en".to_string(), m.to_string())].into();
            r
        };
        let e = map(
            &[
                mk("MinCountConstraintComponent", Severity::Warning, "w"),
                mk("DatatypeConstraintComponent", Severity::Violation, "v1"),
                mk("PatternConstraintComponent", Severity::Info, "i"),
                mk("MaxCountConstraintComponent", Severity::Violation, "v2"),
            ],
            &tree(),
            "en",
        );
        let got: Vec<_> = e.field(ROOT, P).iter().map(|i| (i.severity, i.message.as_str())).collect();
        assert_eq!(
            got,
            [(Severity::Violation, "v1"), (Severity::Violation, "v2"), (Severity::Warning, "w"), (Severity::Info, "i")]
        );
    }

    #[test]
    fn error_map_warning_only_allows_submit() {
        let mut r = rudof("MinCountConstraintComponent", Some(P));
        r.severity = Severity::Warning;
        let mut i = rudof("NotConstraintComponent", None);
        i.severity = Severity::Info;
        let e = map(&[r, i], &tree(), "en");
        assert!(!e.field(ROOT, P).is_empty() && !e.banner(ROOT).is_empty());
        assert!(!e.blocks_submit());
    }

    #[test]
    fn error_map_violation_blocks_submit() {
        assert!(map(&[rudof("MinCountConstraintComponent", Some(P))], &tree(), "en").blocks_submit());
        assert!(map(&[rudof("NotConstraintComponent", None)], &tree(), "en").blocks_submit()); // banner-only too
        assert!(!map(&[], &tree(), "en").blocks_submit());
    }

    #[test]
    fn error_map_detail_mapped_by_own_focus() {
        let c = child_id(ROOT, "addr", 0);
        let e = map(&[nested_rudof()], &tree(), "en");
        assert_eq!(e.field(&c, "http://ex/city").len(), 1);
        assert!(e.field(ROOT, "http://ex/addr").is_empty()); // parent's generic text dropped
    }

    #[test]
    fn error_map_subtree_has_issues_root() {
        let c = child_id("", "addr", 0);
        let mut t = FormTree::new("");
        t.add("", "P", vec![]);
        t.add(&c, "A", vec!["http://ex/city".into()]);
        let mut r = rudof("MinCountConstraintComponent", Some("http://ex/city"));
        r.focus_node = c.clone();
        let e = map(&[r], &t, "en");
        assert!(e.subtree_has_issues(""));
        assert!(e.subtree_has_issues(&c));
        assert!(!e.subtree_has_issues("/n/other-0"));
    }

    #[test]
    fn error_map_message_language() {
        let mut r = rudof("MinCountConstraintComponent", Some(P));
        r.messages = [("fr".into(), "F".into()), ("en".into(), "E".into()), ("de".into(), "D".into())].into();
        assert_eq!(message(&r, "fr-CA"), "F");
        assert_eq!(message(&r, "EN"), "E");
        r.messages = [("de".into(), "D".into()), ("nl".into(), "N".into())].into();
        assert_eq!(message(&r, "fr"), "D"); // lowest tag
        // rudof's untagged generic next to tagged author messages: the tag wins
        // (shape-validate also strips the generic, rudof-spike §11.3).
        r.messages = [
            ("".into(), "MinCount(1) not satisfied".into()),
            ("en".into(), "Name required".into()),
            ("fr".into(), "Nom requis".into()),
        ]
        .into();
        assert_eq!(message(&r, "fr"), "Nom requis");
        assert_eq!(message(&r, "en"), "Name required");
        r.messages = [("".into(), "U".into())].into();
        assert_eq!(message(&r, "fr"), "U"); // untagged gate message
        r.messages.clear();
        assert_eq!(message(&r, "fr"), "Ce champ est obligatoire.");
        assert_eq!(message(&r, "en"), "This field is required.");
        r.component = format!("{SH}EqualsConstraintComponent");
        assert_ne!(message(&r, "fr"), message(&r, "en")); // FR and EN templates differ
        assert_eq!(template("EqualsConstraintComponent", "en"), message(&r, "en")); // bare local name too
        r.component = "urn:x:Unknown".into();
        assert_eq!(message(&r, "en"), "Unknown"); // rule 4: local name
        assert_eq!(message(&r, "fr"), "Unknown");
        r.component = String::new();
        assert_eq!(message(&r, "en"), GENERIC.0);
        assert_eq!(message(&r, "fr"), GENERIC.1);
    }

    const CORE: &[&str] = &[
        CLASS_COMPONENT, "DatatypeConstraintComponent", "NodeKindConstraintComponent",
        "MinCountConstraintComponent", "MaxCountConstraintComponent",
        "MinExclusiveConstraintComponent", "MinInclusiveConstraintComponent",
        "MaxExclusiveConstraintComponent", "MaxInclusiveConstraintComponent",
        "MinLengthConstraintComponent", "MaxLengthConstraintComponent", "PatternConstraintComponent",
        "LanguageInConstraintComponent", "UniqueLangConstraintComponent",
        "EqualsConstraintComponent", "DisjointConstraintComponent",
        "LessThanConstraintComponent", "LessThanOrEqualsConstraintComponent",
        "NotConstraintComponent", "AndConstraintComponent", "OrConstraintComponent",
        "XoneConstraintComponent", "NodeConstraintComponent", "PropertyConstraintComponent",
        "QualifiedMinCountConstraintComponent", "QualifiedMaxCountConstraintComponent",
        "ClosedConstraintComponent", "HasValueConstraintComponent", "InConstraintComponent",
    ];

    #[test]
    fn error_map_message_templates_all_core_fr_en() {
        for c in CORE {
            let (fr, en) = (template(c, "fr"), template(c, "en"));
            assert!(!fr.is_empty() && !en.is_empty(), "{c}");
            assert_ne!(fr, en, "{c}");
            for t in [&fr, &en] {
                assert_ne!(t, c, "{c}: local-name fallback");
                assert_ne!(t, GENERIC.0, "{c}");
                assert_ne!(t, GENERIC.1, "{c}");
            }
            assert_eq!(template(&format!("{SH}{c}"), "fr"), fr, "{c}: full IRI");
        }
        assert_eq!(template("urn:x:Unknown", "fr"), "Unknown");
        assert_eq!(template("", "en"), GENERIC.0);
    }

    #[test]
    fn error_map_message_pick_order() {
        let r = |pairs: &[(&str, &str)]| ShaclResult {
            component: format!("{SH}MinCountConstraintComponent"),
            messages: pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect(),
            ..Default::default()
        };
        let m = r(&[("en-GB", "A"), ("fr", "B"), ("", "U")]);
        assert_eq!(message(&m, "en-GB"), "A"); // exact
        assert_eq!(message(&m, "en-US"), "A"); // primary subtag
        assert_eq!(message(&m, "fr-CA"), "B");
        assert_eq!(message(&m, "de"), "U"); // untagged
        assert_eq!(message(&r(&[("nl", "N"), ("pt", "P")]), "de"), "N"); // first
    }

    fn gate_min_count(extra: serde_json::Value) -> GateResult {
        let mut v = serde_json::json!({
            "focus_node": "<urn:x:a>", "path": "<urn:x:p>",
            "component": "MinCountConstraintComponent", "severity": "Violation"
        });
        v.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        serde_json::from_value(v).unwrap()
    }

    #[test]
    fn error_map_gate_default_not_authored() {
        // pre-4.4 JSON: no `messages`; `message` holds the English default
        let r = ShaclResult::from(&gate_min_count(serde_json::json!({"message": "Fewer than 1 values"})));
        assert_eq!(r.path, Some(ResultPath::Predicate("urn:x:p".into())));
        assert_eq!(message(&r, "fr"), "Ce champ est obligatoire.");
        assert_eq!(message(&r, "en"), "This field is required.");
    }

    #[test]
    fn error_map_gate_messages_language() {
        let g = gate_min_count(serde_json::json!({"message": "Name required", "messages": [
            {"lang": "en", "text": "Name required"}, {"lang": "fr", "text": "Nom requis"}]}));
        let r = ShaclResult::from(&g);
        assert_eq!(message(&r, "fr"), "Nom requis");
        assert_eq!(message(&r, "en"), "Name required");
        let g = gate_min_count(serde_json::json!({"messages": [{"lang": null, "text": "U"}]}));
        assert_eq!(message(&ShaclResult::from(&g), "fr"), "U");
    }

    #[test]
    fn error_map_gate_and_rudof_no_message_same_template() {
        let gate = ShaclResult::from(&gate_min_count(serde_json::json!({"message": "Fewer than 1 values"})));
        let rudof = ShaclResult { messages: Default::default(), ..gate.clone() };
        assert_eq!(gate, rudof);
        assert_eq!(message(&gate, "fr"), message(&rudof, "fr"));
    }

    #[test]
    fn error_map_dedup_detail_and_top_level() {
        let c = child_id(ROOT, "addr", 0);
        let mut leaf = rudof("MinCountConstraintComponent", Some("http://ex/city"));
        leaf.focus_node = c.clone();
        let mut parent = rudof("NodeConstraintComponent", Some("http://ex/addr"));
        parent.details = vec![leaf.clone()];
        // same leaf as a detail AND as a top-level result
        let e = map(&[parent, leaf], &tree(), "en");
        assert_eq!(e.field(&c, "http://ex/city").len(), 1);

        // two identical MinCount + one Datatype with its own message -> 2
        let mut dt = rudof("DatatypeConstraintComponent", Some(P));
        dt.messages = [("en".to_string(), "bad type".to_string())].into();
        let e = map(
            &[rudof("MinCountConstraintComponent", Some(P)), rudof("MinCountConstraintComponent", Some(P)), dt],
            &tree(),
            "en",
        );
        assert_eq!(e.field(ROOT, P).len(), 2);
    }

    #[test]
    fn error_map_gate_and_rudof_reports_map_identically() {
        let a1 = "http://ex/a1";
        let mut t = FormTree::new(ROOT);
        t.add(ROOT, "http://ex/Person", vec![P.into(), "http://ex/addr".into()]);
        t.add(a1, "Address", vec!["http://ex/city".into()]);

        // gate: N-Triples wrapped, short component names, flat
        let report: GateReport = serde_json::from_value(serde_json::json!({
            // every key `validation_json` emits; the extra ones are ignored
            "conforms": false,
            "skipped": [],
            "warnings": ["w"],
            "results": [
                {"focus_node": format!("<{ROOT}>"), "path": format!("<{P}>"), "value": null,
                 "component": "MinCountConstraintComponent", "severity": "Violation",
                 "message": "Less than 1 values", "messages": [{"lang": "en", "text": "m"}],
                 "concept": "Person", "source_shape": "<http://ex/PersonShape>"},
                {"focus_node": format!("<{ROOT}>"), "path": null, "value": null,
                 "component": "NotConstraintComponent", "severity": "Warning",
                 "message": "m", "messages": [{"lang": "en", "text": "m"}],
                 "concept": "Person", "source_shape": "<http://ex/PersonShape>"},
                {"focus_node": format!("<{a1}>"), "path": "<http://ex/city>", "value": "\"x\"",
                 "component": "MinCountConstraintComponent", "severity": "Violation",
                 "message": "m", "messages": [{"lang": "en", "text": "m"}],
                 "concept": "Address", "source_shape": "<http://ex/AddressShape>"}
            ]
        }))
        .unwrap();
        let g: Vec<ShaclResult> = report.results.iter().map(ShaclResult::from).collect();

        // rudof: bare IRIs, en-tagged, full sh: components, nested in details
        let mk = |focus: &str, path: Option<&str>, local: &str, sev: Severity| ShaclResult {
            focus_node: focus.into(),
            path: path.map(|p| ResultPath::Predicate(p.into())),
            severity: sev,
            component: format!("{SH}{local}"),
            messages: [("en".to_string(), "m".to_string())].into(),
            details: vec![],
            ..Default::default()
        };
        let mut parent = mk(ROOT, Some("http://ex/addr"), "NodeConstraintComponent", Severity::Violation);
        parent.details = vec![mk(a1, Some("http://ex/city"), "MinCountConstraintComponent", Severity::Violation)];
        let r = vec![
            mk(ROOT, Some(P), "MinCountConstraintComponent", Severity::Violation),
            mk(ROOT, None, "NotConstraintComponent", Severity::Warning),
            parent,
        ];

        let (eg, er) = (map(&g, &t, "en"), map(&r, &t, "en"));
        assert!(eg.blocks_submit() && er.blocks_submit());
        assert_eq!(eg.field(a1, "http://ex/city").len(), 1);
        assert_eq!(eg.field(a1, "http://ex/city"), er.field(a1, "http://ex/city"));
        assert_eq!(eg.banner(ROOT), er.banner(ROOT));
        assert_eq!(eg, er);
    }

    #[test]
    fn error_map_gate_unwrap_and_severity() {
        let g = |sev: &str, comp: &str, fnode: &str| -> ShaclResult {
            (&GateResult {
                focus_node: fnode.into(),
                path: Some("<http://ex/a>".into()),
                component: comp.into(),
                severity: sev.into(),
                ..Default::default()
            })
                .into()
        };
        assert_eq!(g("Violation", "MinCountConstraintComponent", "<http://ex/n>").focus_node, "http://ex/n");
        assert_eq!(g("Violation", "X", "_:b0").focus_node, "_:b0");
        assert_eq!(g("Warning", "X", "_:b0").severity, Severity::Warning);
        assert_eq!(g("warning", "X", "_:b0").severity, Severity::Warning);
        assert_eq!(g("violation", "X", "_:b0").severity, Severity::Violation);
        assert_eq!(g("http://www.w3.org/ns/shacl#Info", "X", "_:b0").severity, Severity::Info);
        assert_eq!(g("Bogus", "X", "_:b0").severity, Severity::Violation);
        assert_eq!(
            g("Violation", "MinCountConstraintComponent", "_:b0").component,
            format!("{SH}MinCountConstraintComponent")
        );
        assert_eq!(g("Violation", format!("{SH}X").as_str(), "_:b0").component, format!("{SH}X"));
        assert_eq!(g("Violation", "X", "_:b0").path, Some(ResultPath::Predicate("http://ex/a".into())));
        let r = g("Violation", "X", "_:b0");
        assert!(r.details.is_empty() && r.messages.is_empty());
    }

    #[test]
    fn error_map_gate_prefixed_severity_and_component() {
        let sev = |s: &str| ShaclResult::from(&gate_r("<http://ex/a>", None, "X", s)).severity;
        assert_eq!(sev("sh:Warning"), Severity::Warning);
        assert_eq!(sev("sh:Info"), Severity::Info);
        assert_eq!(sev("sh:Violation"), Severity::Violation);
        assert_eq!(sev("<http://www.w3.org/ns/shacl#Warning>"), Severity::Warning);
        assert_eq!(sev("Bogus"), Severity::Violation);
        let comp = |c: &str| ShaclResult::from(&gate_r("_:b0", None, c, "Violation")).component;
        assert_eq!(comp("sh:MinCountConstraintComponent"), format!("{SH}MinCountConstraintComponent"));
        assert_eq!(comp("ex:Foo"), "ex:Foo");
    }

    #[test]
    fn error_map_gate_keeps_non_sh_component_iri() {
        let comp = |c: &str| ShaclResult::from(&gate_r("_:b0", None, c, "Violation")).component;
        assert_eq!(comp("http://example.org/ns#Prefixed"), "http://example.org/ns#Prefixed");
        assert_eq!(comp("<http://example.org/ns#Prefixed>"), "http://example.org/ns#Prefixed");
        assert_eq!(comp("MinCountConstraintComponent"), format!("{SH}MinCountConstraintComponent"));
    }

    #[test]
    fn error_map_template_custom_namesake_not_core() {
        let core = template(MIN_COUNT_COMPONENT, "en");
        assert_eq!(template(&format!("{SH}{MIN_COUNT_COMPONENT}"), "en"), core);
        assert_eq!(template(&format!("sh:{MIN_COUNT_COMPONENT}"), "en"), core);
        for c in ["http://example.org/ns#MinCountConstraintComponent", "ex:MinCountConstraintComponent"] {
            assert_ne!(template(c, "en"), core, "{c}");
            assert_eq!(template(c, "fr"), MIN_COUNT_COMPONENT, "{c}: local-name fallback");
        }
        assert_eq!(template("http://example.org/ns#Prefixed", "fr"), "Prefixed");
    }

    #[test]
    fn error_map_adapters_agree() {
        let nested = child_id(ROOT, "addr", 0);
        let (fr, fp, fc) = (format!("<{ROOT}>"), format!("<{P}>"), format!("<{nested}>"));
        let (vio, warn) = (Severity::Violation, Severity::Warning);
        const MIN: &str = "MinCountConstraintComponent";
        const NOT: &str = "NotConstraintComponent";
        // (case, rudof input, gate input)
        let cases: Vec<(&str, Vec<ShaclResult>, Vec<GateResult>)> = vec![
            ("field violation", vec![rudof_m(ROOT, Some(P), MIN, vio)], vec![gate_r(&fr, Some(&fp), MIN, "Violation")]),
            // the gate has no sh:detail; production aliases minted IRIs to node ids (entry::gate_results)
            (
                "nested subform field",
                vec![nested_rudof()],
                vec![gate_r(&fc, Some("<http://ex/city>"), MIN, "Violation")],
            ),
            ("no-path banner on form", vec![rudof_m(ROOT, None, NOT, vio)], vec![gate_r(&fr, None, NOT, "Violation")]),
            (
                "no-path banner on subform",
                vec![rudof_m(&nested, None, NOT, vio)],
                vec![gate_r(&fc, None, NOT, "Violation")],
            ),
            ("warning only", vec![rudof_m(ROOT, Some(P), MIN, warn)], vec![gate_r(&fr, Some(&fp), MIN, "Warning")]),
            (
                "mixed",
                vec![rudof_m(ROOT, Some(P), MIN, vio), rudof_m(ROOT, Some(P), "MaxLengthConstraintComponent", warn)],
                vec![
                    gate_r(&fr, Some(&fp), MIN, "Violation"),
                    gate_r(&fr, Some(&fp), "MaxLengthConstraintComponent", "Warning"),
                ],
            ),
            (
                "unmatched focus",
                vec![rudof_m("http://ex/stranger", Some(P), MIN, vio)],
                vec![gate_r("<http://ex/stranger>", Some(&fp), MIN, "Violation")],
            ),
            (
                "bracketed vs bare",
                vec![rudof_m(ROOT, Some(P), MIN, vio)],
                vec![gate_r(&format!(" {fr} "), Some(&format!(" {fp} ")), MIN, "sh:Violation")],
            ),
        ];
        let gate_map = |g: &[GateResult]| map(&g.iter().map(ShaclResult::from).collect::<Vec<_>>(), &tree(), "en");
        for (case, r, g) in &cases {
            assert_eq!(map(r, &tree(), "en"), gate_map(g), "{case}");
        }
        // semantic anchors, so equal-but-wrong cannot pass
        let m = |i: usize| gate_map(&cases[i].2);
        assert_eq!(m(0).field(ROOT, P).len(), 1);
        assert_eq!(m(1).field(&nested, "http://ex/city").len(), 1);
        assert_eq!(m(2).banner(ROOT).len(), 1);
        assert_eq!(m(3).banner(&nested).len(), 1);
        assert!(!m(4).blocks_submit());
        assert!(m(5).blocks_submit());
        assert_eq!(m(5).field(ROOT, P).len(), 2);
        assert_eq!(m(6).banner(ROOT).len(), 1);
        assert_eq!(m(7).field(ROOT, P).len(), 1);
    }

    #[test]
    fn error_map_gate_warning_only_not_blocking_when_conforms_false() {
        let rep: GateReport = serde_json::from_value(serde_json::json!({
            "conforms": false,
            "results": [{"focus_node": format!("<{ROOT}>"), "path": format!("<{P}>"),
                         "component": "MinCountConstraintComponent", "severity": "sh:Warning"}]
        }))
        .unwrap();
        let rs: Vec<ShaclResult> = rep.results.iter().map(ShaclResult::from).collect();
        assert!(!map(&rs, &tree(), "en").blocks_submit());
    }

    #[test]
    fn error_map_tree_concept_local() {
        let mut t = FormTree::new("r");
        t.add("r", "http://ex/Person", vec![]);
        t.add("c", "Person", vec![]);
        t.add("d", "http://ex/Address", vec![]);
        assert_eq!(t.nodes_of("Person").collect::<Vec<_>>(), ["c", "r"]);
    }

    #[test]
    fn error_map_layout_fields_by_property_name() {
        let prop = |n: &str| {
            serde_json::json!({"name": n, "predicate_iri": format!("http://ex/{n}"),
                "value_type": {"kind": "string"}, "required": false})
        };
        let field = |n: &str| {
            serde_json::json!({"property": n, "label": n, "placeholder": null, "help": null,
                "widget": "text", "row": 0, "col": 0, "group": null})
        };
        let c: dolfin_ir::IrConcept = serde_json::from_value(serde_json::json!({
            "name": "P", "iri": "http://ex/P", "properties": [prop("name"), prop("age")],
            "form": {"title": "P", "display_property": null, "fields": [field("name"), field("ghost")]}
        }))
        .unwrap();
        assert_eq!(FormTree::layout_fields(&c), ["http://ex/name"]);
        // An inverse host (`^iri` name) maps to its `^iri` key, not the bare IRI.
        let mut c = c;
        let mut inv = c.properties[0].clone();
        inv.name = "^http://ex/name".into();
        c.properties.push(inv);
        c.form.fields[1].property = "^http://ex/name".into();
        assert_eq!(FormTree::layout_fields(&c), ["http://ex/name", "^http://ex/name"]);
    }

    #[test]
    fn error_map_spec_fields_excludes_nested_inner() {
        let pred = |iri: &str| Path::Predicate { iri: iri.into(), inverse: false };
        let city = Field { id: "city".into(), path: pred("http://ex/city"), ..Default::default() };
        let inner = FormSpec { target_class: "http://ex/Address".into(), fields: vec![city], ..Default::default() };
        let addr = Field {
            id: "addr".into(),
            path: pred("http://ex/addr"),
            value_kind: ValueKind::Nested { spec: Box::new(inner) },
            ..Default::default()
        };
        let inv = Field { id: "inv".into(), path: Path::Predicate { iri: "http://ex/inv".into(), inverse: true }, ..Default::default() };
        let spec = FormSpec { target_class: "http://ex/Person".into(), fields: vec![addr, inv], ..Default::default() };
        assert_eq!(FormTree::spec_fields(&spec, None), ["http://ex/addr", "^http://ex/inv"]);

        let mut t = FormTree::new(ROOT);
        t.add(ROOT, &spec.target_class, FormTree::spec_fields(&spec, None));
        let e = map(&[rudof("MinCountConstraintComponent", Some("http://ex/city"))], &t, "en");
        assert!(e.field(ROOT, "http://ex/city").is_empty());
        assert_eq!(e.banner(ROOT)[0].label.as_deref(), Some("city"));
    }

    #[test]
    fn error_map_inverse_path_to_field() {
        let key = "^http://ex/worksFor";
        let mut t = FormTree::new(ROOT);
        t.add(ROOT, "http://ex/Org", vec!["http://ex/name".into(), key.into()]);
        let g = GateResult { focus_node: format!("<{ROOT}>"), path: Some("^<http://ex/worksFor>".into()), severity: "Violation".into(), ..Default::default() };
        let gate: ShaclResult = (&g).into();
        assert_eq!(gate.path, Some(ResultPath::Predicate(key.into())));
        let rudof_side = rudof("MinCountConstraintComponent", Some(key));
        for r in [gate, rudof_side] {
            let e = map(&[r], &t, "en");
            assert_eq!(e.field(ROOT, key).len(), 1);
            assert!(e.banner(ROOT).is_empty());
        }
    }

    #[test]
    fn class_component_const_value() {
        assert_eq!(CLASS_COMPONENT, "ClassConstraintComponent");
    }

    #[test]
    fn leaves_flattens_nested_details() {
        let leaf = |n: &str| ShaclResult { focus_node: n.into(), ..Default::default() };
        let mut mid = leaf("mid");
        mid.details = vec![leaf("c"), leaf("d")];
        let mut top = leaf("top");
        top.details = vec![leaf("a"), mid];
        let got: Vec<_> = leaves(&[top]).into_iter().map(|r| r.focus_node).collect();
        assert_eq!(got, ["a", "c", "d"]);
        let flat = leaf("x");
        assert_eq!(leaves(&[flat.clone()]), vec![flat]);
    }

    #[test]
    fn less_than_error_map_marks_both_fields() {
        const START: &str = "http://ex/start";
        const END: &str = "http://ex/end";
        let at = |focus: &str| ShaclResult {
            focus_node: focus.into(),
            path: Some(ResultPath::Predicate(START.into())),
            severity: Severity::Violation,
            component: format!("{SH}{LESS_THAN_COMPONENT}"),
            ..Default::default()
        };
        let mut t = FormTree::new(ROOT);
        t.add(ROOT, "http://ex/Trip", vec![START.into(), END.into()]);
        let e = map(&[at(ROOT)], &t, "en");
        assert_eq!(e.field(ROOT, START).len(), 1);
        assert!(e.field(ROOT, END).is_empty(), "no pairs: owner only");
        t.add_pairs(ROOT, vec![(START.into(), END.into())]);
        let e = map(&[at(ROOT)], &t, "en");
        assert_eq!(e.field(ROOT, END).len(), 1);
        assert_eq!(e.field(ROOT, START), e.field(ROOT, END));
        // Another component on the owner stays on the owner.
        let mut other = at(ROOT);
        other.component = format!("{SH}MinCountConstraintComponent");
        assert!(map(&[other], &t, "en").field(ROOT, END).is_empty());
        // A nested node's pair stays inside that node.
        let kid = child_id(ROOT, "leg", 0);
        t.add(&kid, "http://ex/Leg", vec![START.into(), END.into()]);
        t.add_pairs(&kid, vec![(START.into(), END.into())]);
        let e = map(&[at(&kid)], &t, "en");
        assert_eq!(e.field(&kid, END).len(), 1);
        assert!(e.field(ROOT, START).is_empty() && e.field(ROOT, END).is_empty());
    }
}
