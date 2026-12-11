// ponytail: single file about 800 lines after 1317-ext; split into value/constraint modules when it grows again
//! Form IR: successor of `dolfin_ir::IrFormLayout` / `IrFormField` / `IrFormWidget`.
//!
//! Plain serde structs, served as JSON and read by the runtime interpreter
//! (`ShapeView`). No RDF serialization (decision 1.1 is under review).
//! The render mode is not part of the IR: [`Mode`] is chosen at render time
//! (decision 1.4).
//!
//! Widget hints are view-kind IRIs. DASH terms are used where DASH has one
//! ([`dash`]); the gaps use the thin `dolfin:` namespace ([`ui_gap`]). The
//! DASH check is `rust/plan/shacl12-ui-vs-dash.md` (Table B): DASH has no
//! email, number, radio, time, duration or interval editor. `Number` therefore gets a
//! `ui_gap` IRI (DASH reuses `TextFieldEditor` on a numeric datatype, which
//! would make the inverse ambiguous), and so does `Radio`. `Checkbox` maps to
//! `dash:BooleanSelectEditor`, which DASH renders as a select. If a vocabulary
//! later gains a term, change the constant in [`widget_iri`] (one place).
//!
//! # Value model
//!
//! [`ValueKind`] says what a field holds (part of the IR). [`FieldValue`] is
//! one value of a field (instance data, kept out of [`FormSpec`]): an RDF
//! [`Term`] with its [`Origin`], source graph and [`Provenance`] (the fact to explain), or a
//! [`FieldValue::Draft`] for a nested instance not minted yet. Inferred values
//! belong to the value model (decision 1.5). Values are carried per field in
//! [`FieldValues`] (`Field::id → Vec<FieldValue>`).
//! A node-level `sh:or` / `sh:xone` of node shapes is [`FormSpec::variants`]:
//! alternative field sets at the same focus node, one chosen at a time.
//!
//! [`Constraint::Datatype`] (`sh:datatype` as a validation rule) and
//! [`ValueKind::Literal`]`{datatype}` (what the widget renders and builds) both
//! exist on purpose; the deriver fills both from the same `sh:datatype`.
//! Exception: quantities, see [`ValueKind::Literal`].
//!
//! Formol's form layout → Form IR:
//!
//! | Formol | Form IR |
//! |---|---|
//! | `FieldValue::Text(s)` | `FieldValue::Term{term: Term::Literal{value: s, datatype}}`. `datatype` comes from the field's `ValueKind::Literal`; the caller uses [`xsd::STRING`] when the kind is `Unspecified`. Date and time widgets use their own datatype. |
//! | `FieldValue::Bool(b)` | `Term::Literal{value: "true"/"false", datatype: xsd::BOOLEAN}` |
//! | `FieldValue::Quantity{value, unit}` | `Term::Literal{value, datatype: unit}`. The unit IRI is the datatype, as irukame renders `"42"^^unit:KiloM-PER-HR`; a dimensionless quantity uses [`xsd::DOUBLE`]. No separate variant. Field kind: `ValueKind::Literal{datatype: SI unit IRI, units}`. |
//! | `FieldValue::Interval{start, end}` | `FieldValue::Draft{class: time:Interval, values}`: `time:hasBeginning` → `[Term::Literal{value: start, datatype: xsd:date or xsd:dateTime}]`, `time:hasEnd` likewise for `end`; an empty half has no entry. Simplified OWL-Time: the strict form puts a `time:Instant` (`time:inXSDDate` / `time:inXSDDateTimeStamp`) in between. Submitted as `{"start", "end"}` JSON ([`json_rdf::interval_json`]); Agrafe stores it as a minted [`INTERVAL_NODE_PREFIX`] node of the same triples. |
//! | `FieldValue::List(vs)` | several entries in the field's `Vec<FieldValue>` ([`FieldValues`]), not an rdf:List |
//! | `RefChoice::Unset` | empty `Vec<FieldValue>` |
//! | `RefChoice::Existing(iri)` | `FieldValue::Term{term: Term::Iri{value: iri}}` |
//! | `RefChoice::Manual(iri)` | the same `Term::Iri{value: iri}` as `Existing`. Picked vs typed is widget state, not data, so there is no flag. |
//! | `RefChoice::New{concept_name, values}` | `FieldValue::Draft{class, values: FieldValues}`. `concept_name` is a Dolfin name, not an IRI: the caller looks up the concept IRI for `class`. |
//! | `IrVariant` (closed concept) | `EnumMember{iri, label: {"": label}}` in `ValueKind::Enum` |
//! | `IrValueType::Reference{concept_iri}` | `ValueKind::Reference{class}` |
//! | `IrValueType::ClassExpr` `A or B` (`union_picker.rs`) | `ValueKind::Union{kinds: [Reference A, Reference B]}`; a mixed union (literal / reference / enum members), `exclusive` for `sh:xone` and per-member `labels` exist only in the FormSpec |
//! | nested subform (`nested_block.rs`) | `ValueKind::Nested{spec}` |
//!
//! # Features
//!
//! `derive`: the SHACL → [`FormSpec`] deriver ([`derive`] module; pulls in
//! `shacl`). Server side only (Agrafe), never in the wasm build.
//! It fills [`FormSpec::capabilities`], which the wasm side reads like any
//! other field ([`FormSpec::server_validated_only`]).
//!
//! Always built (wasm-safe, no I/O): [`load_query_for()`], the CONSTRUCT query
//! that loads one instance for a form (shape-driven step 5, flow 1), and
//! [`error_map`], the SHACL report → field/banner mapper (step 4) shared by
//! the browser validator and the write gate, and [`json_rdf`], the JSON
//! value → RDF object typing (`oxrdf` terms) shared with Agrafe's write path.

use std::collections::BTreeMap;

use dolfin_ir::access::FieldRole;
use dolfin_ir::{DolfinIR, IrConcept, IrFormLayout, IrFormWidget, IrProperty, IrUnit, IrValueType};
use serde::{Deserialize, Serialize};

fn is_default<T: Default + PartialEq>(v: &T) -> bool {
    *v == T::default()
}

/// Text by language: key is a BCP 47 tag, `""` means untagged.
///
/// An empty map means "not given". A present but empty untagged value is
/// `{"": ""}`: [`form_spec_from_layout`] always fills `label` that way, and
/// maps `Some("")` placeholder/help to it, so it stays distinct from `None`.
/// `BTreeMap` keeps key order deterministic.
pub type LangMap = BTreeMap<String, String>;

/// DASH IRIs (namespace `http://datashapes.org/dash#`). Constants ending in
/// `_PROP` are predicates; the others name editor values.
pub mod dash {
    pub const EDITOR_PROP: &str = "http://datashapes.org/dash#editor";
    pub const VIEWER_PROP: &str = "http://datashapes.org/dash#viewer";
    pub const SINGLE_LINE_PROP: &str = "http://datashapes.org/dash#singleLine";
    pub const COMPOSITE_PROP: &str = "http://datashapes.org/dash#composite";
    pub const READ_ONLY_PROP: &str = "http://datashapes.org/dash#readOnly";
    pub const TEXT_FIELD_EDITOR: &str = "http://datashapes.org/dash#TextFieldEditor";
    pub const TEXT_AREA_EDITOR: &str = "http://datashapes.org/dash#TextAreaEditor";
    pub const ENUM_SELECT_EDITOR: &str = "http://datashapes.org/dash#EnumSelectEditor";
    pub const DATE_PICKER_EDITOR: &str = "http://datashapes.org/dash#DatePickerEditor";
    pub const DATE_TIME_PICKER_EDITOR: &str = "http://datashapes.org/dash#DateTimePickerEditor";
    pub const BOOLEAN_SELECT_EDITOR: &str = "http://datashapes.org/dash#BooleanSelectEditor";
    pub const INSTANCES_SELECT_EDITOR: &str = "http://datashapes.org/dash#InstancesSelectEditor";
    /// `rdf:langString` text + language picker.
    pub const TEXT_FIELD_WITH_LANG_EDITOR: &str = "http://datashapes.org/dash#TextFieldWithLangEditor";
    pub const TEXT_AREA_WITH_LANG_EDITOR: &str = "http://datashapes.org/dash#TextAreaWithLangEditor";
}

// ponytail: local SKOS copy (private copies already in mekarui and dolfin-ui, none public);
// move to a shared vocab crate with xsd/rdf below.
/// SKOS IRIs.
pub mod skos {
    pub const PREF_LABEL: &str = "http://www.w3.org/2004/02/skos/core#prefLabel";
}

// ponytail: local copy of XSD/RDF IRIs. About eight copies already exist in the tree
// (splash-web data_store.rs, explain_fact proof_tree.rs, domain/views.rs, ...) and there
// is no shared wasm-safe home; dolfin-ir must stay untouched. Move to a shared vocab crate later.
/// XSD datatype IRIs.
pub mod xsd {
    pub const NS: &str = "http://www.w3.org/2001/XMLSchema#";
    pub const STRING: &str = concat!("http://www.w3.org/2001/XMLSchema#", "string");
    pub const BOOLEAN: &str = concat!("http://www.w3.org/2001/XMLSchema#", "boolean");
    pub const DOUBLE: &str = concat!("http://www.w3.org/2001/XMLSchema#", "double");
    pub const FLOAT: &str = concat!("http://www.w3.org/2001/XMLSchema#", "float");
    pub const INTEGER: &str = concat!("http://www.w3.org/2001/XMLSchema#", "integer");
    pub const DECIMAL: &str = concat!("http://www.w3.org/2001/XMLSchema#", "decimal");
    /// A T¹ value (a `duration` field, a time quantity) is stored as this.
    pub const DAY_TIME_DURATION: &str = concat!("http://www.w3.org/2001/XMLSchema#", "dayTimeDuration");
    pub const DURATION: &str = concat!("http://www.w3.org/2001/XMLSchema#", "duration");
    pub const YEAR_MONTH_DURATION: &str = concat!("http://www.w3.org/2001/XMLSchema#", "yearMonthDuration");
    /// Raft's `duration`: `sh:or` of these three plus a check-only `sh:node [sh:sparql]`.
    pub const DURATION_FAMILY: [&str; 3] = [DURATION, DAY_TIME_DURATION, YEAR_MONTH_DURATION];

    use dolfin_ir::IrValueType;

    // ponytail: nonNegativeInteger stays Int (checked as i64) in browser and
    // server alike; SHACL tightens the sign where it runs.
    const XSD_INT: &[&str] = &["integer", "int", "long", "short", "nonNegativeInteger"];
    const XSD_FLOAT: &[&str] = &["decimal", "double", "float"];
    const XSD_BOOL: &[&str] = &["boolean"];
    /// Duration subtypes read as `Duration` (the widget and gate check the
    /// `xsd:duration` grammar, looser than the subtype's).
    const XSD_DURATION_SUBTYPES: &[&str] = &["dayTimeDuration", "yearMonthDuration"];
    const TEMPORAL: [IrValueType; 4] = [IrValueType::Date, IrValueType::Time, IrValueType::DateTime, IrValueType::Duration];

    /// `xsd:` datatype → widget value type; temporal kinds via `IrValueType::temporal_xsd`.
    pub fn literal_type(datatype: &str) -> IrValueType {
        if datatype == super::rdf::LANG_STRING {
            return IrValueType::LangString;
        }
        let local = datatype.strip_prefix(NS).unwrap_or("");
        if XSD_INT.contains(&local) {
            IrValueType::Int
        } else if XSD_FLOAT.contains(&local) {
            IrValueType::Float
        } else if XSD_BOOL.contains(&local) {
            IrValueType::Boolean
        } else if XSD_DURATION_SUBTYPES.contains(&local) {
            IrValueType::Duration
        } else {
            TEMPORAL.into_iter().find(|t| t.temporal_xsd() == Some(local)).unwrap_or(IrValueType::String)
        }
    }

    /// Inverse of [`literal_type`] (same constants): the `xsd:` datatype a draft
    /// literal of this value type carries.
    pub fn datatype_of(t: &IrValueType) -> String {
        let local = match t {
            IrValueType::Int => XSD_INT[0],
            IrValueType::Float => XSD_FLOAT[1],
            IrValueType::Boolean => XSD_BOOL[0],
            IrValueType::LangString => return super::rdf::LANG_STRING.to_string(),
            other => match other.temporal_xsd() {
                Some(l) => l,
                None => return STRING.to_string(),
            },
        };
        format!("{NS}{local}")
    }

    /// The one boolean-datatype test.
    pub fn is_bool_datatype(dt: &str) -> bool {
        matches!(literal_type(dt), IrValueType::Boolean)
    }
}
pub use xsd::DURATION_FAMILY as XSD_DURATION_FAMILY;

/// RDF vocabulary IRIs.
pub mod rdf {
    /// Datatype of every literal that has a language tag.
    pub const LANG_STRING: &str = dolfin_ir::RDF_LANG_STRING;
    pub const TYPE: &str = concat!("http://www.w3.org/1999/02/22-rdf-syntax-ns#", "type");
    pub const FIRST: &str = concat!("http://www.w3.org/1999/02/22-rdf-syntax-ns#", "first");
    pub const REST: &str = concat!("http://www.w3.org/1999/02/22-rdf-syntax-ns#", "rest");
    pub const NIL: &str = concat!("http://www.w3.org/1999/02/22-rdf-syntax-ns#", "nil");
}

/// OWL-Time vocabulary IRIs (the interval widget's nested node).
pub mod time {
    pub const INTERVAL: &str = concat!("http://www.w3.org/2006/time#", "Interval");
    pub const HAS_BEGINNING: &str = concat!("http://www.w3.org/2006/time#", "hasBeginning");
    pub const HAS_END: &str = concat!("http://www.w3.org/2006/time#", "hasEnd");
}

/// IRI prefix of the cells Agrafe mints for RDF lists: `{prefix}{hex id}:{k}`.
/// `data_store::list_cells` writes them; [`list_order_by`] sorts by `k`.
pub const LIST_CELL_PREFIX: &str = "urn:dolfin:list:";

/// IRI prefix of the `time:Interval` nodes Agrafe mints for an interval
/// value (`RdfObject::Interval`): `{prefix}{sha256 hex}`. Only splash-web
/// (`data_store`) uses it.
pub const INTERVAL_NODE_PREFIX: &str = "urn:dolfin:interval:";

/// SPARQL `ORDER BY` for a list-cell query over `?cell`: the given head cells
/// first, then Agrafe cells by numeric position `k`. Heads must already be
/// validated IRIs (the caller filters them). With no heads, only the position key.
/// Other cells fail the integer cast, sort as unbound: after the heads, before
/// the Agrafe cells.
// ponytail: the regex mirrors the `{hex id}:` shape that `list_cells` writes. If
// the naming changes, the cast errors, every cell sorts as unbound, and ordering
// is lost silently. The splash-web engine test `list_order_by_runs_on_engine` pins it.
pub fn list_order_by(heads: &[&str]) -> String {
    let pos = format!("<{}>(REPLACE(STR(?cell), \"^{}[0-9a-f]+:\", \"\"))", xsd::INTEGER, LIST_CELL_PREFIX);
    if heads.is_empty() {
        return format!("ORDER BY {pos}");
    }
    let ins = heads.iter().map(|h| format!("<{h}>")).collect::<Vec<_>>().join(", ");
    format!("ORDER BY DESC(?cell IN ({ins})) {pos}")
}

/// RDFS vocabulary IRIs.
pub mod rdfs {
    pub const LABEL: &str = "http://www.w3.org/2000/01/rdf-schema#label";
}

/// Max [`FormSpec`] nesting depth (`sh:node` / `sh:or` chain, and property
/// path length), shared by the deriver and [`load_query_for()`].
pub const MAX_NESTING: usize = 32;

/// Thin `dolfin:` view-kind namespace (decision 1.2), `https://dolfin.dev/ui#`.
/// Every constant here is a DASH gap.
pub mod ui_gap {
    /// DASH gap: no email editor.
    pub const EMAIL_FIELD_EDITOR: &str = "https://dolfin.dev/ui#EmailFieldEditor";
    /// DASH gap: DASH uses `TextFieldEditor` for numbers (SHACL 1.2 UI draft
    /// has `shui:NumberFieldEditor`). Separate IRI keeps the inverse unique.
    pub const NUMBER_FIELD_EDITOR: &str = "https://dolfin.dev/ui#NumberFieldEditor";
    /// DASH gap: no time editor.
    pub const TIME_PICKER_EDITOR: &str = "https://dolfin.dev/ui#TimePickerEditor";
    /// DASH gap: no duration editor.
    pub const DURATION_EDITOR: &str = "https://dolfin.dev/ui#DurationEditor";
    /// DASH gap: no interval editor (OWL-Time `time:Interval`, start and end
    /// via `time:hasBeginning` / `time:hasEnd`).
    pub const INTERVAL_EDITOR: &str = "https://dolfin.dev/ui#IntervalEditor";
    /// DASH gap: no radio kind (same enum kind as `EnumSelectEditor`).
    pub const RADIO_BUTTON_GROUP_EDITOR: &str = "https://dolfin.dev/ui#RadioButtonGroupEditor";
    /// DASH gap: no column rank for table views (plan 9.1). Property shape, xsd integer.
    pub const TABLE_ORDER_PROP: &str = "https://dolfin.dev/ui#tableOrder";
    /// DASH gap: no "title property" of a node shape. Node shape, IRI of a predicate.
    pub const TITLE_FIELD_PROP: &str = "https://dolfin.dev/ui#titleField";
}

/// Render mode, chosen by the caller at render time. Never a field of
/// [`FormSpec`] or [`Field`] (decision 1.4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    #[default]
    Create,
    Edit,
    View,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Editability {
    #[default]
    Editable,
    /// Shown but not editable, e.g. by shape (`dash:readOnly`), or fixed by
    /// a single `sh:hasValue` ([`FormSpec::fixed_value`]).
    ReadOnly,
    /// Rules derive the value and create never submits it. Set at deploy
    /// (`mark_computed_fields`): a required field written only by conditional
    /// rules stays `Editable`, with [`Field::derivable`] set.
    Computed,
}

/// The current user's access to one field (plan Step 10 item 2, decision
/// 10.1), resolved by the server. Rendering only, never authorization: the
/// write gate is the authority. Per user, so never a field of [`FormSpec`]
/// (like [`Mode`]); [`Editability`] is the shape's own, separate property.
/// Declaration order is strictness: `Hidden < ReadOnly < Editable`, so `min`
/// is the strictest.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FieldAccess {
    /// Absent from the load, the DOM and the draft.
    Hidden,
    /// Rendered with the view-mode widget; contributes no delta.
    ReadOnly,
    #[default]
    Editable,
}

/// Per-field [`FieldAccess`] of one [`FormSpec`] level. A missing key is
/// `Editable`, so an absent map (older servers, deployment-token and public
/// flows) renders as today.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct FieldAccessMap {
    /// By [`Field::key`] of this level's fields; variant fields share the
    /// level's map (same focus).
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub fields: BTreeMap<String, FieldAccess>,
    /// By [`Field::key`] of a [`ValueKind::Nested`] field: its inner spec's map.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub nested: BTreeMap<String, FieldAccessMap>,
}

impl FieldAccessMap {
    pub fn of(&self, f: &Field) -> FieldAccess {
        self.fields.get(&f.key()).copied().unwrap_or_default()
    }

    pub fn child(&self, f: &Field) -> FieldAccessMap {
        self.nested.get(&f.key()).cloned().unwrap_or_default()
    }

    /// The one definition of which `(node, field)` is hidden or locked.
    /// Visits every field of `spec` (common and variant) with its access,
    /// then enters each nested field that is not `Hidden` with [`Self::child`]
    /// and the inner spec, at the nodes `children(node, field)` names (the
    /// only thing a data form supplies). A `ReadOnly` block is entered, so a
    /// `Hidden` field under it is still visited; a `Hidden` one is not (its
    /// whole subtree goes with the parent's slot).
    pub fn walk<N: Clone>(
        &self,
        spec: &FormSpec,
        node: &N,
        children: &mut dyn FnMut(&N, &Field) -> Vec<N>,
        visit: &mut dyn FnMut(&N, &Field, FieldAccess),
    ) {
        for f in spec.all_fields() {
            let a = self.of(f);
            visit(node, f, a);
            if let (ValueKind::Nested { spec: inner }, false) = (&f.value_kind, a == FieldAccess::Hidden) {
                let child = self.child(f);
                for n in children(node, f) {
                    child.walk(inner, &n, children, visit);
                }
            }
        }
    }
}

/// Body of `GET /api/data/:id/form-specs`. `access` is by target class IRI;
/// absent (older Agrafe, token-only or public flows) means all `Editable`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct FormSpecs {
    pub specs: Vec<FormSpec>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub access: BTreeMap<String, FieldAccessMap>,
}

/// THE field-rights rule (plan Step 10, decision 10.1a): the form's
/// [`FieldAccessMap::resolve`] and Agrafe's write gate both come here.
/// `see` set and `role < see` → Hidden; else `edit` set and `role < edit` →
/// ReadOnly; else Editable (so an unannotated field is editable for everyone).
pub fn field_access(see: Option<FieldRole>, edit: Option<FieldRole>, role: FieldRole) -> FieldAccess {
    if see.is_some_and(|r| role < r) {
        FieldAccess::Hidden
    } else if edit.is_some_and(|r| role < r) {
        FieldAccess::ReadOnly
    } else {
        FieldAccess::Editable
    }
}

/// Whether any form field of `ir` has `see` or `edit`: without, every caller
/// gets Editable everywhere and the gate skips the role lookup.
pub fn ir_has_rights(ir: &DolfinIR) -> bool {
    ir.concepts.iter().flat_map(|c| &c.form.fields).any(|f| f.see.is_some() || f.edit.is_some())
}

/// The strictest [`field_access`] over every concept whose property has
/// `predicate`, with that field's label. `None`: no form field has that
/// predicate (`rdf:type`, `rdfs:subClassOf`, unknown), so no field check.
/// Rights sit on the declaring concept, so an instance of a subclass gets
/// its parent's.
// ponytail: strictest across concepts sharing a predicate; per-subject class (known_classes + stored types) if two concepts need different rights on one predicate.
pub fn predicate_access<'a>(ir: &'a DolfinIR, predicate: &str, role: FieldRole) -> Option<(FieldAccess, &'a str)> {
    ir.concepts
        .iter()
        .flat_map(|c| {
            c.properties
                .iter()
                .filter(|p| p.predicate_iri == predicate)
                .filter_map(|p| c.form.fields.iter().find(|f| f.property == p.name))
        })
        .map(|f| (field_access(f.see, f.edit, role), f.label.as_str()))
        .min_by_key(|(a, _)| *a)
}

/// The text of every field-rights refusal (hidden or read-only alike).
pub const NOT_EDITABLE: &str = "you cannot edit this field";

/// `"{label}: you cannot edit this field"`: the write gate's per-triple message.
pub fn not_editable(label: &str) -> String {
    format!("{label}: {NOT_EDITABLE}")
}

impl FieldAccessMap {
    /// `spec`'s map for `role`, built only on [`predicate_access`] (one entry
    /// per non-Editable predicate field, nested specs recursed), so the form
    /// and the write gate cannot disagree. An inverse field `^p` takes `p`'s
    /// rights: its triples are stored as `p`.
    pub fn resolve(spec: &FormSpec, ir: &DolfinIR, role: FieldRole) -> FieldAccessMap {
        let mut m = FieldAccessMap::default();
        for f in spec.all_fields() {
            if let Path::Predicate { iri, .. } = &f.path {
                if let Some((a, _)) = predicate_access(ir, iri, role).filter(|(a, _)| *a != FieldAccess::Editable) {
                    m.fields.insert(f.key(), a);
                }
            }
            if let ValueKind::Nested { spec: inner } = &f.value_kind {
                let child = Self::resolve(inner, ir, role);
                if child != FieldAccessMap::default() {
                    m.nested.insert(f.key(), child);
                }
            }
        }
        m
    }
}

/// Matches `sh:severity`. Ordered by declaration: Violation < Warning < Info.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    #[default]
    Violation,
    Warning,
    Info,
}

impl Severity {
    /// CSS class of a message of this severity. The only Rust source of these
    /// names; the stylesheets repeat them.
    pub fn class(self) -> &'static str {
        match self {
            Severity::Violation => "error",
            Severity::Warning => "warning",
            Severity::Info => "info",
        }
    }

    /// Exhaustive, no `_` arm.
    #[cfg(feature = "derive")]
    pub(crate) fn strictness(&self) -> u8 {
        match self {
            Severity::Violation => 2,
            Severity::Warning => 1,
            Severity::Info => 0,
        }
    }
}

/// Property path of a [`Field`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Path {
    /// Predicate. The shape deriver (later step) always emits a predicate IRI here.
    /// CAUTION: [`form_spec_from_layout`] stores the Dolfin property NAME
    /// (`IrFormField::property`) in `iri`, because the layout carries nothing else.
    /// A consumer must not treat `iri` as an absolute IRI on converted layouts until
    /// the deriver resolves it.
    Predicate {
        iri: String,
        #[serde(default, skip_serializing_if = "is_default")]
        inverse: bool,
    },
    /// `steps` empty is a placeholder only: see [`Field::path_text`].
    Sequence { steps: Vec<Path> },
}

impl Default for Path {
    fn default() -> Self {
        Path::Predicate { iri: String::new(), inverse: false }
    }
}

/// Marks an inverse single-step path key: `^iri`. No IRI starts with `^`.
pub const INVERSE_PREFIX: &str = "^";
/// Joins the steps of a sequence path key. An IRI holds no space, while `/`
/// is in every HTTP IRI, so a space keeps the key unambiguous.
pub const SEQUENCE_SEPARATOR: &str = " ";

/// Key of a single-step path: `iri`, or `^iri` when inverse.
pub fn key_of(iri: &str, inverse: bool) -> String {
    if inverse { format!("{INVERSE_PREFIX}{iri}") } else { iri.to_owned() }
}

/// `(iri, inverse)` of a single-step key ([`key_of`]); `None` for an empty
/// key, a sequence key, or a double inverse.
pub fn split_key(key: &str) -> Option<(&str, bool)> {
    if key.is_empty() || key.contains(SEQUENCE_SEPARATOR) {
        return None;
    }
    let (iri, inverse) = match key.strip_prefix(INVERSE_PREFIX) {
        Some(rest) => (rest, true),
        None => (key, false),
    };
    // A `Field::path_text` key is SPARQL syntax (`(<p>|<q>)`): no IRI holds `<`.
    (!iri.is_empty() && !iri.starts_with(INVERSE_PREFIX) && !iri.contains('<')).then_some((iri, inverse))
}

/// Operator chars that `shacl::Path`'s Display prints outside `<..>`
/// (`shacl/src/path.rs`, `impl Display for Path`): the only text of a
/// [`Field::path_text`] / [`Capability::path`] besides full `<iri>` terms.
const PATH_TEXT_OPS: &[char] = &['(', ')', '|', '/', '^', '*', '+', '?'];

/// THE scanner of SPARQL path text: the `<..>` token contents, and the
/// operator chars outside tokens in order (whitespace skipped). `None` (fail
/// closed) on an unterminated or empty `<>`, a `<` inside a token, or any
/// other char outside a token (prefixed name, `a`).
fn path_text_parts(text: &str) -> Option<(Vec<&str>, String)> {
    let (mut iris, mut ops) = (Vec::new(), String::new());
    let mut rest = text;
    while let Some(c) = rest.chars().next() {
        if c == '<' {
            let end = rest.find('>')?;
            let iri = &rest[1..end];
            if iri.is_empty() || iri.contains('<') {
                return None;
            }
            iris.push(iri);
            rest = &rest[end + 1..];
            continue;
        }
        if PATH_TEXT_OPS.contains(&c) {
            ops.push(c);
        } else if !c.is_whitespace() {
            return None;
        }
        rest = &rest[c.len_utf8()..];
    }
    Some((iris, ops))
}

/// Every IRI of a SPARQL path text, in order; `None` when it is not one
/// ([`path_text_parts`], fail closed). `""` gives `Some([])`.
pub fn path_text_iris(text: &str) -> Option<Vec<&str>> {
    path_text_parts(text).map(|p| p.0)
}

/// The one reversal point of an inverse path key: the `(s, p, o)` a value
/// `value` of the field keyed `key` on `focus` stands for. Forward:
/// `(focus, iri, value)`; inverse: `(value, iri, focus)`, only when the value
/// is a resource (a literal cannot be a subject). `None` for a sequence key,
/// a malformed key, or an inverse key with a literal value.
pub fn orient<T>(key: &str, focus: T, value: T, value_is_resource: bool) -> Option<(T, &str, T)> {
    match split_key(key)? {
        (iri, false) => Some((focus, iri, value)),
        (iri, true) => value_is_resource.then_some((value, iri, focus)),
    }
}

/// THE "object is a resource" rule of a property value type: a reference or
/// a class expression (`A or B`) holds an IRI, every other type a literal.
pub fn is_resource(vt: &IrValueType) -> bool {
    matches!(vt, IrValueType::Reference { .. } | IrValueType::ClassExpr { .. })
}

impl Path {
    /// Draft-graph / error-map key: [`key_of`] for a predicate, steps joined
    /// by [`SEQUENCE_SEPARATOR`] for a sequence. Also the deriver's `Field.id`.
    pub fn key(&self) -> String {
        match self {
            Path::Predicate { iri, inverse } => key_of(iri, *inverse),
            Path::Sequence { steps } => steps.iter().map(Path::key).collect::<Vec<_>>().join(SEQUENCE_SEPARATOR),
        }
    }

    /// Every predicate IRI of the path, in step order. Same walk as
    /// [`Path::key`] (pinned by a test).
    pub fn predicates(&self) -> Vec<&str> {
        match self {
            Path::Predicate { iri, .. } => vec![iri.as_str()],
            Path::Sequence { steps } => steps.iter().flat_map(Path::predicates).collect(),
        }
    }

    /// The predicate IRI of a single inverse step `^p`, else `None`.
    pub fn single_inverse(&self) -> Option<&str> {
        match self {
            Path::Predicate { iri, inverse: true } => Some(iri),
            _ => None,
        }
    }
}

/// RDF term. Defined in `dolfin-ir` (so `IrFormField::default_value` can
/// carry it); see [`dolfin_ir::IrTerm`] for the `lang` invariant.
pub use dolfin_ir::IrTerm as Term;

/// Where a value comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Origin {
    #[default]
    Asserted,
    Inferred,
    /// Filled from a shape default (`sh:defaultValue`), not stored yet.
    Default,
}

/// Ground triple to explain (Agrafe `POST /api/data/:id/explain`). Send it as
/// held: a literal's `datatype`/`lang` are never normalised.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Provenance(pub dolfin_ir::explain::FactTriple);

/// One value of a field (decision 1.5: inferred values are part of the model).
/// Tagged by `"kind"`; [`Term`] uses `"type"`, so the two stay visibly distinct.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum FieldValue {
    /// A stored or derived RDF value, with its origin and source. The variant
    /// shares its name with the [`Term`] type; the wire tag is `"term"`.
    Term {
        term: Term,
        #[serde(default, skip_serializing_if = "is_default")]
        origin: Origin,
        /// Named graph the value comes from; `None` = default graph.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        graph: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        provenance: Option<Provenance>,
    },
    /// Formol `RefChoice::New`: nested instance created in the form, not yet
    /// minted (`subject_id.rs`, `{base}/i/{uuid}`). It becomes an `Iri` at
    /// submit, depth-first. Not an RDF term, and has no origin/graph/provenance:
    /// it is always user input.
    Draft {
        /// Class IRI. Formol's `concept_name` is a Dolfin NAME, not an IRI;
        /// converting it needs an IrConcept → IRI lookup (caller's job).
        class: String,
        #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
        values: FieldValues,
    },
}

impl FieldValue {
    /// Origin `Asserted`, no graph, no provenance.
    pub fn asserted(term: Term) -> Self {
        FieldValue::Term { term, origin: Origin::Asserted, graph: None, provenance: None }
    }

    pub fn asserted_iri(iri: impl Into<String>) -> Self {
        Self::asserted(Term::iri(iri))
    }

    pub fn asserted_literal(v: impl Into<String>, datatype: impl Into<String>) -> Self {
        Self::asserted(Term::literal(v, datatype))
    }

    /// Origin `Default` (`sh:defaultValue`, or the SI unit of a fresh quantity).
    pub fn default_literal(v: impl Into<String>, datatype: impl Into<String>) -> Self {
        FieldValue::Term { term: Term::literal(v, datatype), origin: Origin::Default, graph: None, provenance: None }
    }

    /// Origin `Inferred`, no graph, provenance = the fact to explain.
    pub fn inferred(term: Term, fact: dolfin_ir::explain::FactTriple) -> Self {
        FieldValue::Term { term, origin: Origin::Inferred, graph: None, provenance: Some(Provenance(fact)) }
    }
}

/// Instance data keyed by [`Field::id`]. Every field holds a list of values:
/// none = unset; more than one = multi-valued. Kept out of [`FormSpec`] (the IR
/// describes the form; values are data).
pub type FieldValues = BTreeMap<String, Vec<FieldValue>>;

/// What a field holds. `PartialEq` only: it contains [`FormSpec`].
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ValueKind {
    /// Not known yet (e.g. from [`form_spec_from_layout`], which has no IrProperty).
    /// Also a derived quantity (Raft `sh:node [sh:sparql]`, README gap 5): the
    /// deriver gives `Unspecified` plus `Constraint::Other{kind:"sparql"}`; the
    /// host IR's `IrProperty::quantity` supplies the units.
    #[default]
    Unspecified,
    /// `units` is non-empty only for a quantity (`IrProperty::quantity`):
    /// suggested units, SI first (`IrQuantity::units`; Formol's
    /// `default_for_property` selects `units[0]`). A value is
    /// `Term::Literal{datatype: <chosen unit IRI>}`; a unit not listed is still
    /// valid for stored data (the list is not exhaustive), but a
    /// `Field::default_value` with an unlisted unit is dropped, never converted. Quantities are the exception to
    /// "the deriver fills `datatype` from `sh:datatype`": a quantity shape has
    /// no `sh:datatype` (it checks the dimension), so `datatype = units[0].iri`.
    /// `IrQuantity::dimension_canonical` and `unit_ns` are not carried: the
    /// validator reads the dimension from the shape. Nothing is checked here.
    /// The deriver never produces `units` (no unit source in SHACL): they come
    /// from `IrProperty::quantity` only.
    Literal {
        datatype: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        units: Vec<IrUnit>,
    },
    /// Closed list (closed concept `IrVariant`s, `sh:in` of IRIs).
    Enum { members: Vec<EnumMember> },
    /// IRI of an instance of `class`.
    Reference { class: String },
    /// Owned node with its own form.
    Nested { spec: Box<FormSpec> },
    /// One of several kinds, in `sh:or` / `sh:xone` list order (`A or B`:
    /// `Union[Reference A, Reference B]`; members may mix literal, reference, enum).
    Union {
        kinds: Vec<ValueKind>,
        /// `sh:xone`: exactly one member must conform (checked by the write gate only).
        #[serde(default, skip_serializing_if = "is_default")]
        exclusive: bool,
        /// Parallel to `kinds` (member `sh:name`, else `rdfs:label` of its `sh:class`);
        /// empty when no member has a label.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        labels: Vec<LangMap>,
    },
}

impl ValueKind {
    /// Non-exclusive union with no member labels.
    pub fn union(kinds: Vec<ValueKind>) -> Self {
        ValueKind::Union { kinds, exclusive: false, labels: Vec::new() }
    }

    /// Classes a value may reference: `[class]` for a Reference, every
    /// member's class for a Union whose members are ALL References (an empty
    /// union gives `Some([])`), `None` for any other kind.
    pub fn reference_classes(&self) -> Option<Vec<&str>> {
        match self {
            ValueKind::Reference { class } => Some(vec![class.as_str()]),
            ValueKind::Union { kinds, .. } => kinds
                .iter()
                .map(|k| if let ValueKind::Reference { class } = k { Some(class.as_str()) } else { None })
                .collect(),
            _ => None,
        }
    }

    /// True when every class the kind can reach is `visible`. `Nested` is
    /// false at any depth (its spec can name any property); a `Union` needs
    /// all members. No `_` arm: a new variant must decide. Not
    /// [`ValueKind::reference_classes`]: that is `None` for a mixed union.
    pub fn exposed_with(&self, visible: &dyn Fn(&str) -> bool) -> bool {
        match self {
            ValueKind::Unspecified | ValueKind::Literal { .. } | ValueKind::Enum { .. } => true,
            ValueKind::Reference { class } => visible(class),
            ValueKind::Nested { .. } => false,
            ValueKind::Union { kinds, .. } => kinds.iter().all(|k| k.exposed_with(visible)),
        }
    }
}

/// Member of a [`ValueKind::Enum`].
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct EnumMember {
    pub iri: String,
    #[serde(skip_serializing_if = "LangMap::is_empty")]
    pub label: LangMap,
    /// `None`: an IRI member named by `iri`. `Some`: any other `sh:in` member
    /// (literal, blank node), kept as a term; `iri` is then `""`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub term: Option<Term>,
}

/// Typed constraint, used at field and node level.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Constraint {
    Datatype(String),
    Pattern(String),
    MinLength(u32),
    MaxLength(u32),
    /// Bounds as lexical forms (no f64).
    MinInclusive(String),
    MaxInclusive(String),
    MinExclusive(String),
    MaxExclusive(String),
    In(Vec<Term>),
    HasValue(Term),
    Class(String),
    Node(String),
    /// Anything not typed yet (sh:sparql, sh:qualified*, ...): `json` is raw JSON text.
    Other { kind: String, json: String },
}

impl Constraint {
    /// Canonical position in a merged list. Exhaustive on purpose (no `_` arm):
    /// a new variant fails to compile until it is placed here.
    #[cfg(feature = "derive")]
    pub(crate) fn rank(&self) -> u8 {
        match self {
            Constraint::Datatype(_) => 0,
            Constraint::Pattern(_) => 1,
            Constraint::MinLength(_) => 2,
            Constraint::MaxLength(_) => 3,
            Constraint::MinInclusive(_) => 4,
            Constraint::MaxInclusive(_) => 5,
            Constraint::MinExclusive(_) => 6,
            Constraint::MaxExclusive(_) => 7,
            Constraint::In(_) => 8,
            Constraint::HasValue(_) => 9,
            Constraint::Class(_) => 10,
            Constraint::Node(_) => 11,
            Constraint::Other { .. } => 12,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct FieldLayout {
    pub row: u32,
    pub col: u32,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Group {
    pub id: String,
    #[serde(skip_serializing_if = "LangMap::is_empty")]
    pub label: LangMap,
    pub order: u32,
    /// Class section of a multi-typed form (`derive::derive_form_for_types`):
    /// `id` is a class IRI, `label` its label; a renderer shows it as a
    /// collapsible section. Its fields have `Field.group == id` and keep their
    /// `sh:group` in `Field.property_group`.
    #[serde(skip_serializing_if = "is_default")]
    pub class_section: bool,
}

/// One form field.
///
/// Decision 1.3: one `Field` per (path, merged property shapes); the deriver
/// merges every property shape on one path and lists them in `shapes`. `id` is
/// deterministic and derived from `path`: the deriver sets it to [`Path::key`]
/// (`iri`, `^iri` for an inverse path); a converted layout uses the property name.
/// `widget` is a [`dash`] or [`ui_gap`] view-kind IRI. `help` is kept apart
/// from `description` so the `IrFormLayout` conversion stays lossless.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Field {
    /// The path key ([`Path::key`]), or for a view-only path (decision 7.4)
    /// its SPARQL form.
    pub id: String,
    pub path: Path,
    /// SPARQL form of a path the IR [`Path`] cannot express (`|`, `*`, `+`,
    /// `?`, nested `^`); `path` is then a placeholder `Sequence { steps: [] }`
    /// for old clients. Such a field is view only (read-only, decision 7.4)
    /// and has no value route yet: consumers that keep it show it blank until
    /// the read-model todo. Consumers key cells on [`Field::key`].
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path_text: Option<String>,
    #[serde(skip_serializing_if = "LangMap::is_empty")]
    pub label: LangMap,
    #[serde(skip_serializing_if = "LangMap::is_empty")]
    pub description: LangMap,
    #[serde(skip_serializing_if = "LangMap::is_empty")]
    pub placeholder: LangMap,
    #[serde(skip_serializing_if = "LangMap::is_empty")]
    pub help: LangMap,
    pub order: u32,
    /// `sh:group` IRI; in a multi-typed form, the class section (a
    /// [`Group::class_section`] id) instead, with `sh:group` in `property_group`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
    /// `sh:group` of a field whose `group` is a class section. Set only by
    /// `derive::derive_form_for_types`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub property_group: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub layout: Option<FieldLayout>,
    /// `sh:minCount`; on an inverse path it counts incoming edges (`?x p focus`).
    #[serde(skip_serializing_if = "is_default")]
    pub min_count: u32,
    /// `sh:maxCount`; on an inverse path it counts incoming edges.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_count: Option<u32>,
    #[serde(skip_serializing_if = "is_default")]
    pub value_kind: ValueKind,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub constraints: Vec<Constraint>,
    /// `sh:defaultValue` terms, sorted (a graph has no order). Create mode
    /// only. Authoritative copy: `IrFormField::default_value` is derived from
    /// it at deploy ([`apply_spec_defaults`]).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub default_value: Vec<Term>,
    /// From the deriver: the raw `dash:editor` IRI; unknown ones are kept.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub widget: Option<String>,
    /// `dash:viewer` IRI, kept raw (widget selection is a later step).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub viewer: Option<String>,
    /// `ui:tableOrder`: column rank in a table view (plan 9.1). When any field of
    /// a spec has it, the table shows exactly those fields; else auto-derived.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub table_order: Option<u32>,
    /// `dash:singleLine`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub single_line: Option<bool>,
    /// `dash:composite`.
    #[serde(skip_serializing_if = "is_default")]
    pub composite: bool,
    /// Raft `list of T`: the stored value of `path` is an `rdf:List` (head
    /// node), and its members are the field's values (`value_kind` and
    /// `constraints` describe a member, not the head). Set by the deriver;
    /// `load_query` fetches the list cells.
    #[serde(skip_serializing_if = "is_default")]
    pub list: bool,
    #[serde(skip_serializing_if = "is_default")]
    pub editable: Editability,
    /// Some user rule concludes this direct predicate, but only conditionally,
    /// and the field is required, so it stays `Editable`. Create
    /// live-derives it ([`FormSpec::derive_predicates`]); the derived value
    /// counts toward `min_count` and is never submitted. Set at deploy
    /// (`mark_computed_fields`); an older spec reads `false`.
    #[serde(skip_serializing_if = "is_default")]
    pub derivable: bool,
    #[serde(skip_serializing_if = "is_default")]
    pub severity: Severity,
    /// Contributing property shapes, in merge order (decision 1.3). A named
    /// shape is its IRI; a blank one is `_:{path}[k]`, `k` its rank among the
    /// blank contributors on that path (raw blank labels change on every
    /// parse). Filled only by the deriver.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub shapes: Vec<String>,
    /// Node shape this field comes from (IRI, or `_:id` for a blank shape).
    /// Set only by `derive::derive_for_class`; the merge step and per-class
    /// grouping read it. Not named `origin`: that is already a JSON key
    /// (`FieldValue::Term.origin`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub origin_shape: Option<String>,
    /// Class whose shape this field comes from: the form's own class, or the
    /// `rdfs:subClassOf` ancestor whose target brought the shape in (bare IRI).
    /// Set only by `derive::derive_for_class_in`. Fields come out grouped by
    /// it, own class first, then ancestors nearest first: group consecutive
    /// runs to get Formol's sections (`form_layout::form_sections`). Not 1:1
    /// with Formol yet: Formol also dedups inherited properties by name.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub origin_class: Option<String>,
    /// Classes of a multi-typed node whose shapes give this field, in input
    /// order (`derive::derive_form_for_types`); the first is `group`.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub origin_classes: Vec<String>,
    /// The merged constraints admit no value: the deriver found a
    /// [`conflict::MergeConflict`] on this path (shape-author error). The
    /// constraints are kept as given; a renderer may show the field as broken.
    #[serde(skip_serializing_if = "is_default")]
    pub unsatisfiable: bool,
    /// Qualified slots (plan §Step 8, `sh:qualifiedValueShape` with every
    /// sibling `sh:qualifiedValueShapesDisjoint true`): one [`Slot`] per
    /// qualified shape, ordered by its `sh:order`, then an "other" slot when
    /// the field counts leave room. A view over the SHACL constraint, never a
    /// rule of its own: `min_count` / `max_count` / `constraints` stay the
    /// merged totals.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub slots: Vec<Slot>,
    /// Cross-field order constraints this field owns (`sh:lessThan`,
    /// `sh:lessThanOrEquals`), sorted per kind. A list, not an option: SHACL
    /// allows several, and pairing must see them all ([`FormSpec::cross_pairs`]).
    /// Not a [`Constraint`] variant: that enum has no catch-all, so an older
    /// client would reject the whole spec; an unknown key is ignored.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub cross: Vec<dolfin_ir::IrCrossField>,
}

/// A resolved cross-field constraint of a [`FormSpec`]: `fields[owner] <kind>
/// fields[other]` (indices into `fields`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CrossPair {
    pub owner: usize,
    pub other: usize,
    pub kind: dolfin_ir::IrCrossKind,
}

/// One qualified slot of a [`Field`]: a lens on the field's values that
/// conform to `shape`.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Slot {
    /// Qualified shape: IRI, or `_:{field id}[q{k}]` for a blank one. `None`:
    /// the synthetic "other" slot (values matching no qualified shape).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shape: Option<String>,
    #[serde(skip_serializing_if = "LangMap::is_empty")]
    pub label: LangMap,
    /// `sh:qualifiedMinCount` (the remainder lower bound for "other").
    #[serde(skip_serializing_if = "is_default")]
    pub min_count: u32,
    /// `sh:qualifiedMaxCount` (the remainder for "other").
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_count: Option<u32>,
    /// The qualified shape's own constraints (`sh:class`, `sh:hasValue`, ...).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub constraints: Vec<Constraint>,
    /// The other qualified shapes of the field (ids as in `shape`).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub siblings: Vec<String>,
}

/// Label of the synthetic "other" [`Slot`]; the only source of that text
/// (deriver and renderer). Pick the language with [`pick_label`].
pub fn other_slot_label() -> LangMap {
    [("en", "Other"), ("fr", "Autre")].into_iter().map(|(l, t)| (l.to_owned(), t.to_owned())).collect()
}

/// Card view hints (plan Step 9, decision 9.3): predicate IRIs. Unset = title only.
/// No title hint: the title is `display_property` then the label chain.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct CardHints {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub subtitle: Option<String>,
    /// Its value is an image URL (IRI or literal).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub image: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct FormSpec {
    /// Target class IRI or name.
    pub target_class: String,
    /// Every class of a multi-typed node, deduplicated, in input order
    /// (`derive::derive_form_for_types`); `target_class` is the first.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub target_classes: Vec<String>,
    /// Default pick of `label` (`pick_label(&label, "")`); kept as a String for
    /// wire / `IrFormLayout` compatibility. Never set it on its own.
    pub title: String,
    /// Title in every language; `title` is its default pick.
    #[serde(skip_serializing_if = "LangMap::is_empty")]
    pub label: LangMap,
    /// `None` means "no override", as in `IrFormLayout`.
    /// From `ui:titleField` in the deriver: a predicate IRI. A converted layout
    /// ([`form_spec_from_layout`]) stores a property name instead.
    /// [`table_query::title_field`] accepts both; any reader (Part B `display_predicate_iri`) must too.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub display_property: Option<String>,
    /// Card view hints; nothing produces them yet (the vocabulary waits for
    /// the namespace decision), callers set them directly.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub card: Option<CardHints>,
    /// Contributing shapes.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub shapes: Vec<String>,
    /// Ordered groups.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub groups: Vec<Group>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub fields: Vec<Field>,
    /// Node-level constraints.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub constraints: Vec<Constraint>,
    /// Deriver capability report (decision 2.3): every construct the form
    /// does not render, and how it degrades. Top-level spec only (nested
    /// specs leave it empty). Sorted by (path, construct, shape), one entry
    /// per key. Not round-tripped through RDF (no RDF projection). Specs are derived at deploy: an older deployment keeps
    /// the report it was deployed with.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub capabilities: Vec<Capability>,
    /// The in-browser validator (rudof, no SPARQL) cannot check this form;
    /// only the write gate (`rust/shacl`) can. Set by the deriver from the
    /// full report (before dedup) and kept when a public spec cuts the report
    /// down, so it is not recomputed from `capabilities`.
    #[serde(default, skip_serializing_if = "is_default")]
    pub server_validated_only: bool,
    /// Where each deployment rule may run for this form (decisions 6.1/6.2),
    /// set at deploy. Top-level spec only. A rule missing from the list, or
    /// an empty list (specs derived before it, public forms), is server.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub reasoning: Vec<RulePlacement>,
    /// Node-level `sh:or` / `sh:xone` of node shapes (plan §Step 8): the user
    /// picks one variant, then its fields appear, all at this focus node.
    /// Variant fields are NOT in `fields`. A path in both stays in `fields` as
    /// the common field; while a variant that has the path is chosen, the
    /// variant's field is rendered instead. The deriver tightened it against
    /// every same-id common field, so it is at least as strict.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub variants: Option<VariantSet>,
}

/// Operator of a [`VariantSet`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum VariantMode {
    Or,
    Xone,
}

/// Node-level `sh:or` / `sh:xone` ([`FormSpec::variants`]).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VariantSet {
    pub mode: VariantMode,
    /// List order.
    pub variants: Vec<Variant>,
}

/// One member of a node-level `sh:or` / `sh:xone`: its own fields at the SAME
/// focus node. Not a nested [`FormSpec`]: that would put empty
/// `target_class` / `title` keys into the goldens.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Variant {
    #[serde(skip_serializing_if = "LangMap::is_empty")]
    pub label: LangMap,
    /// `sh:class` of the member (or `sh:targetClass` of its `sh:node`): the
    /// draft carries this `rdf:type` while the variant is chosen.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub class: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub groups: Vec<Group>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub fields: Vec<Field>,
}

/// Placement of one deployment rule for one form. Running a `client` rule
/// needs the deployment T-box (domain, range, inverse, subclass) and native
/// subsumption on the client.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RulePlacement {
    /// Retox rule name, as in `explain` (`n3_rule_3`, `rdfs2-domain`, …).
    /// Stable within one deployment only.
    pub rule: String,
    pub placement: RuleSite,
    /// Why the rule is server. Always `None` for `client`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<ServerReason>,
    /// IRI of the key outside the form slice, set only for `out_of_slice`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RuleSite {
    /// May run in the browser over the draft.
    Client,
    /// Only a server dry-run commit evaluates it.
    Server,
}

/// What the browser needs to reason over a draft like the gate (plan Step 6,
/// decisions 6.1/6.3), served by Agrafe `GET /api/data/:id/client-validation`.
/// `profile` is the deployment's reasoning profile, served raw (`""` for
/// pre-profile deployments: `retox::profile_flags` decides). Not named
/// `reasoning`: that is [`FormSpec::reasoning`].
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct ClientValidation {
    pub profile: String,
    /// The deployment's N3 rules.
    pub rules_n3: String,
    /// The deployment's SHACL shapes, Turtle.
    pub shapes_ttl: String,
    /// The T-box of the deployment's base data (`retox::is_tbox_quad`) as
    /// N-Triples, graph names dropped.
    pub tbox_nt: String,
}

/// Wire mirror of `retox::ServerReason`; splash-web maps it with an
/// exhaustive `match`. Strict on purpose: wire and enum change together.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ServerReason {
    Aggregate,
    Negation,
    Path,
    Clock,
    SameAs,
    Unbounded,
    Schema,
    Join,
    OutOfSlice,
}

impl Field {
    /// Draft-graph / error key of the field: [`Field::path_text`] when set
    /// (never an IRI: `split_key` rejects it, so it emits no triple), else
    /// [`Path::key`].
    pub fn key(&self) -> String {
        self.path_text.clone().unwrap_or_else(|| self.path.key())
    }

    /// Decision 7.4 field: its path is not `p` / `^p`, so no form value
    /// writes it. Its error cell is keyed on `id` (the `shacl::Path` text,
    /// = the gate's `sh:resultPath` text), NOT on [`Field::key`]: for a
    /// plain sequence `key()` is the space-joined steps.
    pub fn view_only(&self) -> bool {
        matches!(self.path, Path::Sequence { .. })
    }

    /// Edited with the interval widget ([`ui_gap::INTERVAL_EDITOR`]): the stored
    /// object is a `time:Interval` node with `time:hasBeginning` / `time:hasEnd`.
    pub fn is_interval(&self) -> bool {
        self.widget.as_deref() == Some(ui_gap::INTERVAL_EDITOR)
    }

    /// The literal datatypes of this field: a plain `Literal`, or the
    /// `Literal` members of a `Union`. Empty for nested/class/other kinds.
    pub fn literal_datatypes(&self) -> Vec<&String> {
        match &self.value_kind {
            ValueKind::Literal { datatype, .. } => vec![datatype],
            ValueKind::Union { kinds, .. } => kinds
                .iter()
                .filter_map(|k| match k {
                    ValueKind::Literal { datatype, .. } => Some(datatype),
                    _ => None,
                })
                .collect(),
            _ => vec![],
        }
    }

    /// IRI of a direct `Path::Predicate { inverse: false }`, else `None`.
    pub fn direct_predicate(&self) -> Option<&str> {
        match &self.path {
            Path::Predicate { iri, inverse: false } => Some(iri),
            _ => None,
        }
    }

    /// Every predicate IRI of the field's path: [`path_text_iris`] of
    /// `path_text` when set (`path` is then only a placeholder), else
    /// [`Path::predicates`]. `None` when `path_text` does not parse.
    /// CAUTION (as [`Path::Predicate`]): on a [`form_spec_from_layout`]
    /// spec these are property NAMES; use it on deriver output only.
    pub fn path_predicates(&self) -> Option<Vec<&str>> {
        match &self.path_text {
            Some(t) => path_text_iris(t),
            None => Some(self.path.predicates()),
        }
    }

    /// `(p, classes)` of an EDITABLE single-inverse field `^p` whose value
    /// kind is a Reference or a union of References ([`ValueKind::reference_classes`]);
    /// `None` otherwise (read-only, computed, literal, unspecified, forward).
    /// THE rule of an inverse field a form may write.
    pub fn writable_inverse(&self) -> Option<(&str, Vec<&str>)> {
        let p = self.path.single_inverse()?;
        if self.editable != Editability::Editable {
            return None;
        }
        Some((p, self.value_kind.reference_classes()?))
    }
}

impl FormSpec {
    /// Every `cross` entry of a root field whose other property names exactly
    /// one other field of this spec (direct predicate). Unresolved or
    /// ambiguous targets, and unknown kinds, are dropped: the gate still checks them.
    pub fn cross_pairs(&self) -> Vec<CrossPair> {
        let mut out = Vec::new();
        for (owner, f) in self.fields.iter().enumerate() {
            for c in f.cross.iter().filter(|c| c.kind.strict().is_some()) {
                let mut hits = self.fields.iter().enumerate().filter(|(j, g)| {
                    *j != owner && g.direct_predicate() == Some(c.other_property.as_str())
                });
                if let (Some((other, _)), None) = (hits.next(), hits.next()) {
                    out.push(CrossPair { owner, other, kind: c.kind });
                }
            }
        }
        out
    }

    /// Predicates of root fields marked [`Editability::Computed`] with a direct
    /// predicate path. Nested specs are not read.
    ///
    /// Only correct on deriver output (`ir.rs` `form_specs_for_ir`, `deploy.rs`):
    /// [`form_spec_from_layout`] stores the property NAME in `Path::iri`.
    ///
    /// Only the form submit paths drop these predicates. Generic writes
    /// (`write_triples`, `/validate/triples`, MCP) are deliberately not guarded:
    /// they are owner or deployment-token writes, and Computed only means
    /// "a rule also derives this".
    ///
    /// Create drops these predicates; an edit keeps a field's stored values
    /// editable (Formol unlocks a computed field only when it holds one).
    /// A required field a rule writes only conditionally is never Computed,
    /// so create keeps it.
    pub fn computed_predicates(&self) -> std::collections::BTreeSet<String> {
        self.root_predicates_where(|f| f.editable == Editability::Computed)
    }

    /// What a create form live-derives and derive endpoints answer:
    /// [`Self::computed_predicates`] plus `derivable` root fields' direct
    /// predicates. Submit paths keep `computed_predicates` (a typed value of a
    /// derivable field is the user's).
    pub fn derive_predicates(&self) -> std::collections::BTreeSet<String> {
        self.root_predicates_where(|f| f.editable == Editability::Computed || f.derivable)
    }

    /// Root level: common fields and the node-level variants' fields (same focus).
    fn root_predicates_where(&self, keep: impl Fn(&Field) -> bool) -> std::collections::BTreeSet<String> {
        self.all_fields().filter(|f| keep(f)).filter_map(|f| f.direct_predicate().map(str::to_string)).collect()
    }

    /// Every field, common then each variant's ([`Self::fields_mut`], read-only).
    pub fn all_fields(&self) -> impl Iterator<Item = &Field> {
        let variants = self.variants.iter().flat_map(|vs| vs.variants.iter()).flat_map(|v| v.fields.iter());
        self.fields.iter().chain(variants)
    }

    /// Every `Variant::class` of the node-level variants (`sh:or` / `sh:xone`
    /// members with `sh:class`): the classes a form may assert for the chosen
    /// variant (Formol's filter, Agrafe's public submit check).
    pub fn variant_classes(&self) -> impl Iterator<Item = &str> {
        self.variants.iter().flat_map(|vs| &vs.variants).filter_map(|v| v.class.as_deref())
    }

    /// Every field, common then each variant's. The same traversal as
    /// [`FormSpec::retain_fields`], which needs the `Vec`s (and groups) instead.
    pub fn fields_mut(&mut self) -> impl Iterator<Item = &mut Field> {
        let variants = self.variants.iter_mut().flat_map(|vs| vs.variants.iter_mut()).flat_map(|v| v.fields.iter_mut());
        self.fields.iter_mut().chain(variants)
    }

    /// Keep only the fields `keep` accepts, common and variant ones alike, and
    /// the groups still used. `variants` becomes `None` when no variant keeps a
    /// field; a variant that loses all its fields still stays a choice.
    pub fn retain_fields(&mut self, keep: impl Fn(&Field) -> bool) {
        fn cut(fields: &mut Vec<Field>, groups: &mut Vec<Group>, keep: &impl Fn(&Field) -> bool) {
            fields.retain(keep);
            groups.retain(|g| fields.iter().any(|f| f.group.as_deref() == Some(g.id.as_str())));
        }
        cut(&mut self.fields, &mut self.groups, &keep);
        if let Some(vs) = &mut self.variants {
            for v in &mut vs.variants {
                cut(&mut v.fields, &mut v.groups, &keep);
            }
            if vs.variants.iter().all(|v| v.fields.is_empty()) {
                self.variants = None;
            }
        }
    }

    /// Fixed value of field `id` (plan Step 8, `sh:hasValue` → prefilled and
    /// read-only): `Some(t)` only when the fields of this spec with that id
    /// hold exactly one distinct [`Constraint::HasValue`] between them, none
    /// is `unsatisfiable`, and `t` is not a blank node. The full term is kept
    /// (IRI, typed or language-tagged literal).
    ///
    /// - Two different values are a value set (SHACL: the values must
    ///   contain both), never fixed; the gate checks them.
    /// - With `maxCount > 1` other values stay legal in SHACL; the form still
    ///   shows only the fixed row (`dolfin_form_widgets::with_fixed`).
    /// - `sh:not [ sh:hasValue ]` never reaches `constraints` (the deriver
    ///   does not recurse into `sh:not`), so it can never fix a field.
    ///
    /// Computed from the constraints, so a served spec without `editable`
    /// gets it too. No serde key.
    pub fn fixed_value(&self, id: &str) -> Option<&Term> {
        let mut found: Option<&Term> = None;
        for f in self.fields.iter().filter(|f| f.id == id) {
            if f.unsatisfiable {
                return None;
            }
            for c in &f.constraints {
                if let Constraint::HasValue(t) = c {
                    match found {
                        Some(prev) if prev != t => return None,
                        _ => found = Some(t),
                    }
                }
            }
        }
        found.filter(|t| !matches!(t, Term::BlankNode { .. }))
    }

    /// The form-level checks: every `FormLevelCheck` entry, node level
    /// (`path: None`) or not. The dry-run banner reads them (later todo).
    pub fn form_checks(&self) -> impl Iterator<Item = &Capability> {
        self.capabilities.iter().filter(|c| c.treatment == Treatment::FormLevelCheck)
    }
}

/// How the form degrades for a construct it does not render (decision 2.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Treatment {
    /// The field is kept with its value but not editable.
    ReadOnlyField,
    /// No field hosts it: checked on the whole form by the validator.
    FormLevelCheck,
    /// Needs SPARQL (`sh:sparql`, `sh:rule`, `sh:target`, a SPARQL-based
    /// custom constraint component, stored as its full IRI): rudof in the
    /// browser runs without it; only the write gate validates. The field stays
    /// editable.
    ServerValidatedOnly,
    /// Rendering is unaffected; the validator enforces it (`sh:pattern`,
    /// ranges, lengths, ...). The field stays editable.
    ValidatedOnly,
}

/// CURIE of `sh:node` as it appears in [`Capability::construct`]. Must equal
/// what `derive/capability.rs::curie(sh::NODE)` emits (pinned by a derive test).
pub const SH_NODE: &str = "sh:node";

/// One construct the deriver does not render, and where it is.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct Capability {
    /// SHACL term, e.g. `sh:pattern`, `sh:or`, `sh:inversePath`.
    pub construct: String,
    /// IRI or `_:label` of the contributing node shape whose form holds it
    /// (merged fields: each contributor reports itself, never the property
    /// shape). Blank labels are only stable within one derivation.
    pub shape: String,
    /// SPARQL path from the root form (`<p>`, `(<p>/<q>)`); `None` = root
    /// node level.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    pub treatment: Treatment,
    /// Why the construct is not rendered, when the treatment alone does not
    /// say (wording: `derive` `CapabilityReason::label`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<CapabilityReason>,
}

/// Typed reason of a [`Capability`] entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CapabilityReason {
    /// `sh:qualifiedValueShape` without `sh:qualifiedValueShapesDisjoint true`.
    NotDisjoint,
    /// Flags set, but the sibling sets do not cover each other (e.g. qualified
    /// shapes from different node shapes merged on one path).
    NotProvablyDisjoint,
    /// A qualified shape uses `sh:sparql` (no browser validator for it).
    Sparql,
}

impl Capability {
    /// IRIs of the steps of a PLAIN sequence path (`<a>` or `(<a>/<b>)`), root
    /// step first; the last step is the predicate on `shape`'s own concept.
    /// Empty when `path` is `None` or not a plain sequence (`^`, `|`, `*`,
    /// `+`, `?`): those name no plain field of the form. "Node level" is
    /// `path.is_none()`, never "empty".
    pub fn path_iris(&self) -> Vec<&str> {
        let p = self.path.as_deref().unwrap_or("");
        let p = p.strip_prefix('(').and_then(|q| q.strip_suffix(')')).unwrap_or(p);
        match path_text_parts(p) {
            Some((iris, ops)) if !iris.is_empty() && ops == "/".repeat(iris.len() - 1) => iris,
            _ => Vec::new(),
        }
    }

    /// `p` of a path that is exactly a single inverse step `^<p>`; `None` for
    /// anything else (`<p>`, `^(<p>)`, alternatives, sequences, `*`, node level).
    /// Read with [`path_text_parts`], so `/` inside `<>` is part of the IRI.
    pub fn inverse_iri(&self) -> Option<&str> {
        let p = self.path.as_deref()?;
        match path_text_parts(p)? {
            (iris, ops) if p.starts_with("^<") && ops == INVERSE_PREFIX && iris.len() == 1 => Some(iris[0]),
            _ => None,
        }
    }
}

pub mod default_value;
pub mod error_map;
pub mod json_rdf;
pub use json_rdf::{RdfObject, json_object, lang_json, lang_object, valid_lang_tag};
pub mod load_query;
pub use load_query::{DisplayOf, LoadQueryError, inverse_predicates, inverse_query, graph_pattern, load_query_for, sparql_iri, owned_nodes};
pub mod table_query;
pub use table_query::{
    COUNT_VAR, ColumnKind, DATE_PATTERN, DEFAULT_PAGE_SIZE, Dir, FALLBACK_KEY, MAX_CHIPS, MAX_FILTER_LEN,
    MAX_LANG_LEN, MAX_OFFSET, MAX_PAGE_SIZE, NO_COLUMN, TITLE_KEY, TableColumn, TableLabels,
    TablePage, TableQuery, TableQueryError, TableRow, TableValue, add_chips, add_interval_labels, enum_member_matches, table_chips_for,
    table_columns, table_count_for, table_footprint, table_intervals, table_rows, table_select_for, title_field,
};

/// Prefix of blank-node ids (`derive::node_id`, `Field.shapes`, report foci).
pub(crate) const BLANK_PREFIX: &str = "_:";

/// Last `#` / `/` segment of an IRI (the whole string when it has none).
pub fn local_name(iri: &str) -> &str {
    iri.rsplit(['#', '/']).next().unwrap_or(iri)
}

pub mod conflict;
mod spec_host;
pub use spec_host::{
    add_spec_properties, add_variant_properties, collapsed_literal, default_editor_iri, distinct_literal_types,
    edit_editor_iri, field_host, kind_value_type, type_widget, variant_field_host,
};
mod term_fmt;
pub use term_fmt::term_turtle;
pub mod history;
pub mod live;
pub use live::{ChangeSet, Footprint, TypedClause, touches};
#[cfg(feature = "derive")]
pub mod derive;

/// View-kind IRI for an `IrFormWidget`. Exhaustive on purpose: no `_` arm.
pub fn widget_iri(w: IrFormWidget) -> &'static str {
    use IrFormWidget as W;
    match w {
        W::Text => dash::TEXT_FIELD_EDITOR,
        W::Textarea => dash::TEXT_AREA_EDITOR,
        W::Email => ui_gap::EMAIL_FIELD_EDITOR,
        W::Number => ui_gap::NUMBER_FIELD_EDITOR,
        W::Checkbox => dash::BOOLEAN_SELECT_EDITOR,
        W::Select => dash::ENUM_SELECT_EDITOR,
        W::Radio => ui_gap::RADIO_BUTTON_GROUP_EDITOR,
        W::Date => dash::DATE_PICKER_EDITOR,
        W::Time => ui_gap::TIME_PICKER_EDITOR,
        W::DateTime => dash::DATE_TIME_PICKER_EDITOR,
        W::Duration => ui_gap::DURATION_EDITOR,
        W::Reference => dash::INSTANCES_SELECT_EDITOR,
        W::Interval => ui_gap::INTERVAL_EDITOR,
    }
}

/// Every `IrFormWidget`, in declaration order; drives [`widget_from_iri`].
///
/// Adding a variant costs three edits: an arm in [`widget_iri`] (compiler
/// enforced), an entry here, and an arm plus an `EVERY` entry in the test
/// module (`assert_listed` is compiler enforced; it fails the test when the
/// entry here is missing). Residual hole: an `assert_listed` arm with no
/// `EVERY` entry is never run, so a variant missing from both `EVERY` and this
/// array goes unnoticed.
pub const ALL_WIDGETS: [IrFormWidget; 13] = {
    use IrFormWidget as W;
    [
        W::Text,
        W::Textarea,
        W::Email,
        W::Number,
        W::Checkbox,
        W::Select,
        W::Radio,
        W::Date,
        W::Time,
        W::DateTime,
        W::Duration,
        W::Reference,
        W::Interval,
    ]
};

/// Inverse of [`widget_iri`].
pub fn widget_from_iri(iri: &str) -> Option<IrFormWidget> {
    ALL_WIDGETS.into_iter().find(|w| widget_iri(*w) == iri)
}

/// Label for `user_lang`: that tag, its primary subtag (`fr-CA` -> `fr`), `en`, `fr`,
/// untagged, then the first entry. Tags compare case-insensitively. `""` if empty.
/// No feature gate: wasm-safe, callable from Formol / ShapeView.
pub fn pick_label<'a>(m: &'a LangMap, user_lang: &str) -> &'a str {
    let base = user_lang.split('-').next().unwrap_or("");
    [user_lang, base, "en", "fr", ""]
        .iter()
        .find_map(|w| m.iter().find(|(k, _)| k.eq_ignore_ascii_case(w)))
        .or_else(|| m.iter().next())
        .map_or("", |(_, v)| v.as_str())
}

/// Help text of a spec field for `user_lang`: its `help`, else its `description`
/// (glossary definition / `sh:description`), else `host` (the host layout field's
/// `#@ form: help`, a single fixed language). [`pick_label`] falls back to the first
/// entry, so any non-empty `description` beats `host`: the language-aware text wins.
/// `None` if all three are empty.
pub fn field_help(field: &Field, user_lang: &str, host: Option<&str>) -> Option<String> {
    [pick_label(&field.help, user_lang), pick_label(&field.description, user_lang), host.unwrap_or("")]
        .into_iter()
        .find(|s| !s.is_empty())
        .map(str::to_owned)
}

pub fn untagged(s: &str) -> LangMap {
    LangMap::from([(String::new(), s.to_owned())])
}

/// `(predicate_iri, inverse)` of a host property: inverse iff its name is an
/// inverse key (`^iri`, see [`key_of`]). Forward names never start with `^`.
pub fn property_path(p: &IrProperty) -> (&str, bool) {
    (&p.predicate_iri, split_key(&p.name).is_some_and(|(_, inv)| inv))
}

/// Draft-graph / error-map key of a host property: `^iri` for an inverse
/// host, else `predicate_iri`. Never join a property by `predicate_iri` alone:
/// `p` and `^p` would collide.
pub fn property_key(p: &IrProperty) -> String {
    let (iri, inv) = property_path(p);
    key_of(iri, inv)
}

/// The host property a spec field binds to: a single-step predicate path
/// equal to the property's [`property_path`] (IRI and direction). The one
/// place that joins a spec field to the host IR (Raft's `sh:path` is the IR
/// `predicate_iri`). An inverse field binds only to an inverse host (`^p`
/// name), which Agrafe IRs never hold.
pub fn host_property<'a>(field: &Field, concept: &'a IrConcept) -> Option<&'a IrProperty> {
    let Path::Predicate { iri, inverse } = &field.path else { return None };
    concept.properties.iter().find(|p| property_path(p) == (iri.as_str(), *inverse))
}

/// Copies each spec field's `default_value` onto the IR form field of the
/// concept that declares the property: the field's `origin_class`, else the
/// spec's `target_class`, joined by [`host_property`]. Only still-empty fields
/// are filled, so the first spec wins. Returns one message per suspect default
/// (several on a single-valued field, a literal on a reference or an IRI on a
/// literal, a quantity unit not listed); those are copied through anyway, the
/// widget drops what it cannot use. Agrafe calls it once per deploy.
// ponytail: a subclass shape overriding an inherited default is ignored; Raft
// puts a property's shapes on the declaring concept's node shape.
pub fn apply_spec_defaults<'a>(ir: &mut DolfinIR, specs: impl IntoIterator<Item = &'a FormSpec>) -> Vec<String> {
    let mut msgs = Vec::new();
    for spec in specs {
        for f in spec.fields.iter().filter(|f| !f.default_value.is_empty()) {
            let class = f.origin_class.as_deref().unwrap_or(&spec.target_class);
            let Some(c) = ir.concepts.iter_mut().find(|c| c.iri == class) else { continue };
            let Some(p) = host_property(f, c) else { continue };
            if let Some(m) = suspect_default(f, p) {
                msgs.push(format!("sh:defaultValue on {class} {}: {m}", p.predicate_iri));
            }
            let name = p.name.clone();
            if let Some(ff) = c.form.fields.iter_mut().find(|ff| ff.property == name && ff.default_value.is_empty()) {
                ff.default_value = f.default_value.clone();
            }
        }
    }
    msgs
}

/// A default with more values than a single-valued field holds.
pub const SEVERAL_ON_SINGLE: &str = "several values on a single-valued field";

/// `Some(why)` when `n` defaults do not fit a field of `max_count`: the one
/// rule, shared by [`suspect_default`] and Raft's `#@form default`.
pub fn too_many_defaults(max_count: Option<u32>, n: usize) -> Option<&'static str> {
    (max_count == Some(1) && n > 1).then_some(SEVERAL_ON_SINGLE)
}

/// Why `f`'s default cannot prefill the field, if it cannot.
fn suspect_default(f: &Field, p: &IrProperty) -> Option<&'static str> {
    let single = f.max_count == Some(1) || p.max_count == Some(1);
    if let Some(why) = too_many_defaults(single.then_some(1), f.default_value.len()) {
        return Some(why);
    }
    let any = |pred: fn(&Term) -> bool| f.default_value.iter().any(pred);
    match &f.value_kind {
        ValueKind::Reference { .. } | ValueKind::Enum { .. } | ValueKind::Union { .. }
            if any(|t| matches!(t, Term::Literal { .. })) =>
        {
            Some("a literal on a reference field")
        }
        ValueKind::Literal { .. } if any(|t| !matches!(t, Term::Literal { .. })) => Some("an IRI on a literal field"),
        ValueKind::Literal { units, .. }
            if !units.is_empty()
                && f.default_value.iter().any(
                    |t| !matches!(t, Term::Literal { datatype, .. } if units.iter().any(|u| &u.iri == datatype)),
                ) =>
        {
            Some("a unit the quantity does not list")
        }
        _ => None,
    }
}

/// Lossless `IrFormLayout → FormSpec`. A function, not `From`: the layout has
/// no class. Producers (Formol's form layout, Agrafe)
/// must not emit two fields with the same property (ids would collide).
/// `value_kind` and `min/max_count` are left unset; the layout does not carry them.
pub fn form_spec_from_layout(layout: &IrFormLayout, target_class: &str) -> FormSpec {
    let mut groups: Vec<Group> = Vec::new();
    for g in layout.fields.iter().filter_map(|f| f.group.as_ref()) {
        if !groups.iter().any(|x| &x.id == g) {
            groups.push(Group { id: g.clone(), label: untagged(g), order: groups.len() as u32, ..Default::default() });
        }
    }
    let fields: Vec<Field> = layout
        .fields
        .iter()
        .enumerate()
        .map(|(i, f)| Field {
            id: f.property.clone(),
            path: Path::Predicate { iri: f.property.clone(), inverse: false },
            label: untagged(&f.label),
            placeholder: f.placeholder.as_deref().map(untagged).unwrap_or_default(),
            help: f.help.as_deref().map(untagged).unwrap_or_default(),
            order: i as u32,
            group: f.group.clone(),
            layout: Some(FieldLayout { row: f.row, col: f.col }),
            widget: Some(widget_iri(f.widget).to_owned()),
            default_value: f.default_value.clone(),
            ..Default::default()
        })
        .collect();
    debug_assert!(
        fields.iter().enumerate().all(|(i, f)| fields[..i].iter().all(|g| g.id != f.id)),
        "duplicate property in IrFormLayout"
    );
    FormSpec {
        target_class: target_class.to_owned(),
        title: layout.title.clone(),
        label: untagged(&layout.title),
        display_property: layout.display_property.clone(),
        groups,
        fields,
        ..Default::default()
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn variant_classes_lists_only_classed_variants() {
        use super::{FormSpec, Variant, VariantMode, VariantSet};
        let v = |c: Option<&str>| Variant { class: c.map(Into::into), ..Default::default() };
        let spec = FormSpec {
            variants: Some(VariantSet { mode: VariantMode::Xone, variants: vec![v(Some("x#Bank")), v(None), v(Some("x#Card"))] }),
            ..Default::default()
        };
        assert_eq!(spec.variant_classes().collect::<Vec<_>>(), ["x#Bank", "x#Card"]);
        assert_eq!(FormSpec::default().variant_classes().count(), 0);
    }

    #[test]
    fn inverse_split_key_cases() {
        use super::split_key;
        assert_eq!(split_key("http://ex.org/p"), Some(("http://ex.org/p", false)));
        assert_eq!(split_key("^http://ex.org/p"), Some(("http://ex.org/p", true)));
        assert_eq!(split_key("http://ex.org/a http://ex.org/b"), None);
        assert_eq!(split_key("^^http://ex.org/p"), None);
        assert_eq!(split_key(""), None);
        assert_eq!(split_key("^"), None);
    }

    #[test]
    fn inverse_key_round_trip() {
        use super::*;
        for inv in [false, true] {
            assert_eq!(split_key(&key_of("http://ex.org/p", inv)), Some(("http://ex.org/p", inv)));
            assert_eq!(Path::Predicate { iri: "http://ex.org/p".into(), inverse: inv }.key(), key_of("http://ex.org/p", inv));
        }
        let seq = Path::Sequence {
            steps: vec![
                Path::Predicate { iri: "http://ex.org/a".into(), inverse: false },
                Path::Predicate { iri: "http://ex.org/b".into(), inverse: true },
            ],
        };
        assert_eq!(seq.key(), "http://ex.org/a ^http://ex.org/b");
        assert_eq!(split_key(&seq.key()), None);
        assert_eq!(seq.single_inverse(), None);
    }

    #[test]
    fn inverse_orient_reverses_once() {
        use super::orient;
        assert_eq!(orient("^http://ex/p", "F", "X", true), Some(("X", "http://ex/p", "F")));
        assert_eq!(orient("http://ex/p", "F", "X", true), Some(("F", "http://ex/p", "X")));
        assert_eq!(orient("http://ex/p", "F", "lit", false), Some(("F", "http://ex/p", "lit")));
        assert_eq!(orient("^http://ex/p", "F", "lit", false), None);
        assert_eq!(orient("http://ex/a http://ex/b", "F", "X", true), None);
    }

    #[test]
    fn derive_predicates_include_derivable() {
        use super::*;
        let f = |id: &str, e, derivable| Field {
            id: id.into(),
            path: Path::Predicate { iri: format!("http://e/{id}"), inverse: false },
            editable: e,
            derivable,
            ..Default::default()
        };
        let spec = FormSpec {
            fields: vec![f("a", Editability::Computed, false), f("b", Editability::Editable, true), f("c", Editability::Editable, false)],
            ..Default::default()
        };
        let set = |xs: &[&str]| xs.iter().map(|x| format!("http://e/{x}")).collect::<std::collections::BTreeSet<_>>();
        assert_eq!(spec.derive_predicates(), set(&["a", "b"]));
        assert_eq!(spec.computed_predicates(), set(&["a"]));
        let old: Field = serde_json::from_str(r#"{"id":"x"}"#).unwrap();
        assert!(!old.derivable);
        assert!(!serde_json::to_string(&old).unwrap().contains("derivable"));
    }

    #[test]
    fn field_list_serde_default() {
        use super::*;
        let f: Field = serde_json::from_str(r#"{"id":"x"}"#).unwrap();
        assert!(!f.list);
        assert!(!serde_json::to_string(&Field::default()).unwrap().contains("\"list\""));
        let l = Field { list: true, ..Default::default() };
        let s = serde_json::to_string(&l).unwrap();
        assert!(s.contains("\"list\":true"), "{s}");
        assert_eq!(serde_json::from_str::<Field>(&s).unwrap(), l);
    }

    #[test]
    fn computed_predicates_root_direct_only() {
        use super::*;
        let pred = |i: &str, inv| Path::Predicate { iri: i.into(), inverse: inv };
        let f = |id: &str, p: Path, e| Field { id: id.into(), path: p, editable: e, ..Default::default() };
        let nested = FormSpec {
            fields: vec![f("n", pred("http://e/nested", false), Editability::Computed)],
            ..Default::default()
        };
        let mut b = f("b", pred("http://e/b", false), Editability::Editable);
        b.value_kind = ValueKind::Nested { spec: Box::new(nested) };
        let spec = FormSpec {
            fields: vec![
                f("a", pred("http://e/a", false), Editability::Computed),
                b,
                f("c", pred("http://e/c", true), Editability::Computed),
            ],
            ..Default::default()
        };
        assert_eq!(spec.computed_predicates(), std::collections::BTreeSet::from(["http://e/a".to_string()]));
        // A node-level variant's field sits at the root focus: included.
        let mut with_variant = spec.clone();
        with_variant.variants = Some(VariantSet {
            mode: VariantMode::Xone,
            variants: vec![Variant { fields: vec![f("v", pred("http://e/v", false), Editability::Computed)], ..Default::default() }],
        });
        assert_eq!(
            with_variant.computed_predicates(),
            std::collections::BTreeSet::from(["http://e/a".to_string(), "http://e/v".to_string()])
        );
        // old IR: no `editable` key -> Editable
        let old: Field = serde_json::from_str(r#"{"id":"x"}"#).unwrap();
        assert_eq!(old.editable, Editability::Editable);
        let rt: Field = serde_json::from_str(
            &serde_json::to_string(&f("a", pred("http://e/a", false), Editability::Computed)).unwrap(),
        )
        .unwrap();
        assert_eq!(rt.editable, Editability::Computed);
    }

    #[test]
    fn form_spec_without_reasoning_deserializes() {
        use super::FormSpec;
        let f: FormSpec = serde_json::from_str(r#"{"target_class":"T","title":"T"}"#).unwrap();
        assert!(f.reasoning.is_empty());
        assert!(!serde_json::to_string(&FormSpec::default()).unwrap().contains("reasoning"));
    }

    #[test]
    fn rule_placement_roundtrip_and_strict_reason() {
        use super::{RulePlacement, RuleSite, ServerReason};
        let p: RulePlacement = serde_json::from_str(
            r#"{"rule":"n3_rule_1","placement":"server","reason":"out_of_slice","key":"http://e/x"}"#,
        )
        .unwrap();
        assert_eq!(p.placement, RuleSite::Server);
        assert_eq!(p.reason, Some(ServerReason::OutOfSlice));
        let c: RulePlacement = serde_json::from_str(r#"{"rule":"r","placement":"client"}"#).unwrap();
        assert!(c.reason.is_none() && c.key.is_none());
        let s = serde_json::to_string(&c).unwrap();
        assert!(!s.contains("reason") && !s.contains("key"));
        // Unknown reason rejected on purpose (wire and enum change together).
        assert!(serde_json::from_str::<RulePlacement>(r#"{"rule":"r","placement":"server","reason":"nope"}"#).is_err());
    }

    #[test]
    fn capability_path_iris() {
        use super::{Capability, Treatment};
        let cap = |p: Option<&str>| Capability {
            construct: "sh:and".into(),
            shape: "s".into(),
            path: p.map(String::from),
            treatment: Treatment::ReadOnlyField,
            reason: None,
        };
        assert_eq!(cap(Some("<a>")).path_iris(), vec!["a"]);
        assert_eq!(cap(Some("(<http://x/a>/<http://x/b>)")).path_iris(), vec!["http://x/a", "http://x/b"]);
        assert!(cap(None).path_iris().is_empty());
        for p in ["^<a>", "(<a>)*", "(<a>|<b>)", "(^<a>/<b>)"] {
            assert!(cap(Some(p)).path_iris().is_empty(), "{p}");
        }
    }

    #[test]
    fn capability_inverse_iri_cases() {
        use super::{Capability, Treatment};
        let cap = |p: Option<&str>| Capability {
            construct: "sh:inversePath".into(),
            shape: "s".into(),
            path: p.map(String::from),
            treatment: Treatment::ReadOnlyField,
            reason: None,
        };
        assert_eq!(cap(Some("^<a>")).inverse_iri(), Some("a"));
        assert_eq!(cap(Some("^<http://x/a#b>")).inverse_iri(), Some("http://x/a#b"));
        for p in ["<a>", "(<a>)*", "^(<a>)", "^<a>|<b>", "^<a>/<b>", "^<>", "^<a>*"] {
            assert_eq!(cap(Some(p)).inverse_iri(), None, "{p}");
        }
        assert_eq!(cap(None).inverse_iri(), None);
    }

    #[test]
    fn path_text_iris_cases() {
        use super::path_text_iris;
        assert_eq!(path_text_iris("(<x#a>|^<x#b>)"), Some(vec!["x#a", "x#b"]));
        assert_eq!(path_text_iris("(<x#a>/<x#b>|<x#c>/<x#d>)"), Some(vec!["x#a", "x#b", "x#c", "x#d"]));
        assert_eq!(path_text_iris("(<x#a>)*"), Some(vec!["x#a"]));
        assert_eq!(path_text_iris("( <http://x/a> | <http://x/b> )?"), Some(vec!["http://x/a", "http://x/b"]));
        assert_eq!(path_text_iris(""), Some(vec![]));
        for bad in ["(<x#a>|ex:b)", "(<x#a", "<>", "(<x#<a>)", "a"] {
            assert_eq!(path_text_iris(bad), None, "{bad}");
        }
    }

    #[test]
    fn capability_path_iris_on_scanner() {
        use super::{Capability, Treatment};
        let cap = |p: Option<&str>| Capability {
            construct: "sh:x".into(),
            shape: "s".into(),
            path: p.map(String::from),
            treatment: Treatment::ReadOnlyField,
            reason: None,
        };
        assert_eq!(cap(Some("<a>")).path_iris(), vec!["a"]);
        assert_eq!(cap(Some("(<a>/<b>)")).path_iris(), vec!["a", "b"]);
        assert_eq!(cap(Some("<a>/<b>")).path_iris(), vec!["a", "b"]);
        for p in ["((<a>/<b>))", "(<a>|<b>)", "^<a>", "<a>*", "", "(<a>/ex:b)"] {
            assert!(cap(Some(p)).path_iris().is_empty(), "{p}");
        }
        // `|` inside `<>` is part of the IRI now, not an operator.
        assert_eq!(cap(Some("^<a|b>")).inverse_iri(), Some("a|b"));
        for p in ["<a>", "^(<a>)", "(<a>|^<b>)", "<a>^", "^<a>/<b>", "^^<a>"] {
            assert_eq!(cap(Some(p)).inverse_iri(), None, "{p}");
        }
    }

    #[test]
    fn field_path_predicates() {
        use super::{Field, Path};
        let pred = |iri: &str, inverse| Path::Predicate { iri: iri.into(), inverse };
        let f = |path: Path| Field { path, ..Default::default() };
        assert_eq!(f(pred("x#p", false)).path_predicates(), Some(vec!["x#p"]));
        assert_eq!(f(pred("x#p", true)).path_predicates(), Some(vec!["x#p"]));
        let seq = Path::Sequence { steps: vec![pred("x#a", false), pred("x#b", true)] };
        assert_eq!(f(seq.clone()).path_predicates(), Some(vec!["x#a", "x#b"]));
        // Same walk as key(): the key is the steps' keys, in order.
        let keys: Vec<String> = seq.predicates().iter().zip([false, true]).map(|(p, i)| super::key_of(p, i)).collect();
        assert_eq!(keys.join(super::SEQUENCE_SEPARATOR), seq.key());
        let text = |t: &str| Field {
            path: Path::Sequence { steps: vec![] },
            path_text: Some(t.into()),
            ..Default::default()
        };
        assert_eq!(text("(<x#a>|^<x#b>)").path_predicates(), Some(vec!["x#a", "x#b"]));
        assert_eq!(text("(ex:a)").path_predicates(), None);
    }

    #[test]
    fn value_kind_exposed_with() {
        use super::{FormSpec, ValueKind as K};
        let vis = |c: &str| c == "x#Ok";
        let r = |c: &str| K::Reference { class: c.into() };
        let lit = K::Literal { datatype: "x#string".into(), units: vec![] };
        let nested = K::Nested { spec: Box::new(FormSpec::default()) };
        assert!(lit.exposed_with(&vis));
        assert!(K::Unspecified.exposed_with(&vis));
        assert!(r("x#Ok").exposed_with(&vis));
        assert!(!r("x#Hidden").exposed_with(&vis));
        assert!(!K::union(vec![lit.clone(), r("x#Hidden")]).exposed_with(&vis));
        assert!(K::union(vec![r("x#Ok"), r("x#Ok")]).exposed_with(&vis));
        assert!(!nested.exposed_with(&vis));
        assert!(!K::union(vec![lit, nested]).exposed_with(&vis));
    }

    #[test]
    fn fields_mut_covers_variants() {
        use super::{Field, FormSpec, Variant, VariantMode, VariantSet};
        let f = |id: &str| Field { id: id.into(), ..Default::default() };
        let mut spec = FormSpec {
            fields: vec![f("c")],
            variants: Some(VariantSet {
                mode: VariantMode::Or,
                variants: vec![Variant { fields: vec![f("v1"), f("v2")], ..Default::default() }],
            }),
            ..Default::default()
        };
        assert_eq!(spec.fields_mut().count(), 3);
        spec.fields_mut().for_each(|f| f.id.push('!'));
        assert_eq!(spec.fields[0].id, "c!");
        let v = &spec.variants.as_ref().unwrap().variants[0].fields;
        assert_eq!((v[0].id.as_str(), v[1].id.as_str()), ("v1!", "v2!"));
    }

    #[test]
    fn access_serde_lowercase() {
        use super::FieldAccess;
        assert_eq!(serde_json::to_string(&FieldAccess::ReadOnly).unwrap(), r#""readonly""#);
        assert_eq!(serde_json::from_str::<FieldAccess>(r#""hidden""#).unwrap(), FieldAccess::Hidden);
        assert_eq!(serde_json::from_str::<FieldAccess>(r#""editable""#).unwrap(), FieldAccess::Editable);
    }

    #[test]
    fn access_missing_is_editable() {
        use super::{Field, FieldAccess, FieldAccessMap, FormSpecs};
        let b: FormSpecs = serde_json::from_str(r#"{"specs":[]}"#).unwrap();
        assert!(b.access.is_empty());
        let f = Field::default();
        let m = FieldAccessMap::default();
        assert_eq!(m.of(&f), FieldAccess::Editable);
        assert_eq!(m.child(&f), FieldAccessMap::default());
        assert_eq!(serde_json::to_string(&b).unwrap(), r#"{"specs":[]}"#);
    }

    /// `concepts`: (name, [(property, see, edit)]); predicate = `http://ex.org/{property}`.
    fn rights_ir(concepts: &[(&str, &[(&str, Option<dolfin_ir::access::FieldRole>, Option<dolfin_ir::access::FieldRole>)])]) -> dolfin_ir::DolfinIR {
        use dolfin_ir::{IrConcept, IrFormField, IrProperty};
        dolfin_ir::DolfinIR {
            concepts: concepts
                .iter()
                .map(|(name, props)| {
                    let mut c = IrConcept { name: (*name).into(), iri: format!("http://ex.org/{name}"), ..Default::default() };
                    for (p, see, edit) in props.iter() {
                        c.properties.push(IrProperty {
                            name: (*p).into(),
                            predicate_iri: format!("http://ex.org/{p}"),
                            value_type: dolfin_ir::IrValueType::String,
                            required: false,
                            min_count: 0,
                            max_count: None,
                            list: false,
                            quantity: None,
                        });
                        c.form.fields.push(IrFormField { property: (*p).into(), label: p.to_uppercase(), see: *see, edit: *edit, ..Default::default() });
                    }
                    c
                })
                .collect(),
            ..Default::default()
        }
    }

    #[test]
    fn permission_unannotated_is_editable() {
        use super::{field_access, FieldAccess};
        use dolfin_ir::access::FieldRole::*;
        for r in [Anonymous, Viewer, Editor, Owner] {
            assert_eq!(field_access(None, None, r), FieldAccess::Editable);
        }
    }

    #[test]
    fn permission_states() {
        use super::{field_access, FieldAccess};
        use dolfin_ir::access::FieldRole::*;
        assert_eq!(field_access(Some(Editor), None, Viewer), FieldAccess::Hidden);
        assert_eq!(field_access(None, Some(Owner), Editor), FieldAccess::ReadOnly);
        assert_eq!(field_access(None, Some(Owner), Owner), FieldAccess::Editable);
        assert_eq!(field_access(Some(Editor), Some(Owner), Viewer), FieldAccess::Hidden, "see beats edit");
        assert_eq!(super::not_editable("Isbn"), "Isbn: you cannot edit this field");
    }

    #[test]
    fn permission_predicate_strictest() {
        use super::{predicate_access, FieldAccess};
        use dolfin_ir::access::FieldRole::*;
        let ir = rights_ir(&[("A", &[("p", None, Some(Viewer))]), ("B", &[("p", None, Some(Owner))])]);
        assert_eq!(predicate_access(&ir, "http://ex.org/p", Editor), Some((FieldAccess::ReadOnly, "P")));
        assert_eq!(predicate_access(&ir, "http://ex.org/p", Owner).unwrap().0, FieldAccess::Editable);
        assert!(predicate_access(&ir, "http://ex.org/unknown", Editor).is_none());
        assert!(predicate_access(&ir, "http://www.w3.org/1999/02/22-rdf-syntax-ns#type", Editor).is_none());
    }

    #[test]
    fn permission_has_rights() {
        use dolfin_ir::access::FieldRole::*;
        assert!(!super::ir_has_rights(&rights_ir(&[("A", &[("p", None, None)])])));
        assert!(super::ir_has_rights(&rights_ir(&[("A", &[("p", None, None), ("q", None, Some(Owner))])])));
    }

    #[test]
    fn permission_resolve_matches_gate() {
        use super::{predicate_access, Field, FieldAccessMap, FormSpec, Path, ValueKind};
        use dolfin_ir::access::FieldRole::*;
        let ir = rights_ir(&[("A", &[("t", None, None), ("i", None, Some(Owner)), ("n", Some(Editor), None), ("blk", None, None), ("in", None, Some(Editor))])]);
        let mk = |p: &str, inverse: bool, k: ValueKind| Field {
            id: p.into(),
            path: Path::Predicate { iri: format!("http://ex.org/{p}"), inverse },
            value_kind: k,
            ..Default::default()
        };
        let inner = FormSpec { fields: vec![mk("in", false, ValueKind::default())], ..Default::default() };
        let spec = FormSpec {
            fields: vec![
                mk("t", false, ValueKind::default()),
                mk("i", false, ValueKind::default()),
                mk("n", true, ValueKind::default()),
                mk("blk", false, ValueKind::Nested { spec: Box::new(inner.clone()) }),
            ],
            ..Default::default()
        };
        for role in [Anonymous, Viewer, Editor, Owner] {
            let m = FieldAccessMap::resolve(&spec, &ir, role);
            let gate = |f: &Field| match &f.path {
                Path::Predicate { iri, .. } => predicate_access(&ir, iri, role).map(|x| x.0).unwrap_or_default(),
                _ => unreachable!(),
            };
            for f in &spec.fields {
                assert_eq!(m.of(f), gate(f), "{role:?} {}", f.id);
            }
            let child = m.child(&spec.fields[3]);
            assert_eq!(child.of(&inner.fields[0]), gate(&inner.fields[0]), "{role:?} nested");
        }
        let viewer = FieldAccessMap::resolve(&spec, &ir, Viewer);
        assert_eq!(viewer.of(&spec.fields[1]), super::FieldAccess::ReadOnly);
        assert_eq!(viewer.of(&spec.fields[2]), super::FieldAccess::Hidden);
        assert_eq!(FieldAccessMap::resolve(&spec, &ir, Owner), FieldAccessMap::default());
    }

    /// A ReadOnly parent is entered (a Hidden field under it is visited); a
    /// Hidden parent is not; variant fields are visited.
    #[test]
    fn access_walk_levels() {
        use super::{Field, FieldAccess, FieldAccessMap, FormSpec, Path, ValueKind, Variant, VariantMode, VariantSet};
        let mk = |id: &str, k: ValueKind| Field {
            id: id.into(),
            path: Path::Predicate { iri: id.into(), inverse: false },
            value_kind: k,
            ..Default::default()
        };
        let inner = FormSpec { fields: vec![mk("http://ex.org/in1", ValueKind::default()), mk("http://ex.org/in2", ValueKind::default())], ..Default::default() };
        let spec = FormSpec {
            fields: vec![mk("http://ex.org/root1", ValueKind::default()), mk("http://ex.org/blk", ValueKind::Nested { spec: Box::new(inner) })],
            variants: Some(VariantSet { mode: VariantMode::Or, variants: vec![Variant { fields: vec![mk("http://ex.org/var1", ValueKind::default())], ..Default::default() }] }),
            ..Default::default()
        };
        let blk = spec.fields[1].key();
        let inner_key = "http://ex.org/in1".to_string();
        let run = |m: &FieldAccessMap| {
            let mut seen: Vec<(String, FieldAccess)> = vec![];
            m.walk(&spec, &"root".to_string(), &mut |n, f| vec![format!("{n}/{}", f.key())], &mut |n, f, a| seen.push((format!("{n}:{}", f.key()), a)));
            seen
        };
        let mut m = FieldAccessMap::default();
        let all = run(&m);
        assert_eq!(all.len(), 5, "{all:?}");
        assert!(all.iter().any(|(k, _)| k.ends_with("var1")));
        m.fields.insert(blk.clone(), FieldAccess::ReadOnly);
        m.nested.entry(blk.clone()).or_default().fields.insert(inner_key.clone(), FieldAccess::Hidden);
        let ro = run(&m);
        assert!(ro.iter().any(|(k, a)| k == &format!("root/{blk}:{inner_key}") && *a == FieldAccess::Hidden), "{ro:?}");
        m.fields.insert(blk, FieldAccess::Hidden);
        assert!(!run(&m).iter().any(|(k, _)| k.ends_with(&inner_key)));
    }

    #[test]
    fn reference_classes_cases() {
        use super::ValueKind as K;
        let r = |c: &str| K::Reference { class: c.into() };
        let lit = K::Literal { datatype: "x#string".into(), units: vec![] };
        assert_eq!(r("a").reference_classes(), Some(vec!["a"]));
        assert_eq!(K::union(vec![r("a"), r("b")]).reference_classes(), Some(vec!["a", "b"]));
        assert_eq!(K::union(vec![r("a"), lit.clone()]).reference_classes(), None);
        assert_eq!(K::union(vec![]).reference_classes(), Some(vec![]));
        // A nested union is not a Reference member (as `union_classes` did).
        assert_eq!(K::union(vec![K::union(vec![r("a")])]).reference_classes(), None);
        assert_eq!(lit.reference_classes(), None);
        assert_eq!(K::Unspecified.reference_classes(), None);
    }

    #[test]
    fn writable_inverse_cases() {
        use super::{Editability, Field, Path, ValueKind};
        let f = |inverse: bool, editable: Editability, vk: ValueKind| Field {
            path: Path::Predicate { iri: "x#p".into(), inverse },
            editable,
            value_kind: vk,
            ..Default::default()
        };
        let r = ValueKind::Reference { class: "x#C".into() };
        assert_eq!(f(true, Editability::Editable, r.clone()).writable_inverse(), Some(("x#p", vec!["x#C"])));
        assert_eq!(f(true, Editability::ReadOnly, r.clone()).writable_inverse(), None);
        assert_eq!(f(true, Editability::Computed, r.clone()).writable_inverse(), None);
        assert_eq!(f(false, Editability::Editable, r).writable_inverse(), None);
        let lit = ValueKind::Literal { datatype: "x#string".into(), units: vec![] };
        assert_eq!(f(true, Editability::Editable, lit).writable_inverse(), None);
        assert_eq!(f(true, Editability::Editable, ValueKind::Unspecified).writable_inverse(), None);
    }

    use super::*;
    use dolfin_ir::{IrFormField, IrFormLayout, IrFormWidget as W};
    use serde::de::DeserializeOwned;
    use std::fmt::Debug;

    fn rt<T: Serialize + DeserializeOwned + PartialEq + Debug>(v: &T) {
        let s = serde_json::to_string(v).unwrap();
        assert_eq!(&serde_json::from_str::<T>(&s).unwrap(), v);
    }

    // Exhaustive, NO `_` arm: a new IrFormWidget variant is a compile error here.
    // Each arm gives the variant's index; a variant missing from (or misplaced
    // in) ALL_WIDGETS fails, and every listed variant must round-trip.
    fn assert_listed(w: W) {
        let idx = match w {
            W::Text => 0,
            W::Textarea => 1,
            W::Email => 2,
            W::Number => 3,
            W::Checkbox => 4,
            W::Select => 5,
            W::Radio => 6,
            W::Date => 7,
            W::Time => 8,
            W::DateTime => 9,
            W::Duration => 10,
            W::Reference => 11,
            W::Interval => 12,
        };
        assert_eq!(ALL_WIDGETS.get(idx), Some(&w), "{w:?} missing from ALL_WIDGETS");
        assert_eq!(widget_from_iri(widget_iri(w)), Some(w));
    }

    // Drives assert_listed. A new variant needs an entry here too (see the
    // ALL_WIDGETS doc for the residual hole).
    const EVERY: &[W] = &[
        W::Text,
        W::Textarea,
        W::Email,
        W::Number,
        W::Checkbox,
        W::Select,
        W::Radio,
        W::Date,
        W::Time,
        W::DateTime,
        W::Duration,
        W::Reference,
        W::Interval,
    ];

    #[test]
    fn widget_iri_round_trip() {
        for w in EVERY {
            assert_listed(*w);
        }
        for w in ALL_WIDGETS {
            assert!(EVERY.contains(&w));
        }
        assert_eq!(ALL_WIDGETS.len(), EVERY.len());
        let iris: std::collections::BTreeSet<_> = ALL_WIDGETS.iter().map(|w| widget_iri(*w)).collect();
        assert_eq!(iris.len(), ALL_WIDGETS.len());
        let names: std::collections::BTreeSet<_> =
            ALL_WIDGETS.iter().map(|w| serde_json::to_value(w).unwrap().to_string()).collect();
        assert_eq!(names.len(), ALL_WIDGETS.len());
        assert_eq!(widget_from_iri("x"), None);
    }

    fn layout(dp: Option<&str>) -> IrFormLayout {
        let gs = [Some("a"), None, Some("b"), Some("a")];
        let phs = [Some("ph"), None, Some("")];
        let hs = [None, Some("hp"), Some("")];
        let fields = ALL_WIDGETS
            .iter()
            .enumerate()
            .map(|(i, w)| IrFormField {
                property: format!("p{i}"),
                label: if i == 5 { String::new() } else { "Label".into() },
                placeholder: phs[i % 3].map(Into::into),
                help: hs[i % 3].map(Into::into),
                widget: *w,
                row: i as u32,
                col: (i * 2) as u32,
                group: gs[i % 4].map(Into::into),
                // One field with a default keeps the conversion lossless for it too.
                default_value: if i == 2 { vec![Term::literal("5", xsd::INTEGER)] } else { vec![] },
                ordered: false, // FormSpec carries no `ordered`: keeps the round trip lossless
                see: None,
                edit: None,
            })
            .collect();
        IrFormLayout { title: "T".into(), display_property: dp.map(Into::into), fields }
    }

    // Test-only inverse. IrFormLayout has no PartialEq: compare via to_value.
    fn layout_from_form_spec(s: &FormSpec) -> IrFormLayout {
        IrFormLayout {
            title: s.title.clone(),
            display_property: s.display_property.clone(),
            fields: s
                .fields
                .iter()
                .map(|f| IrFormField {
                    property: match &f.path {
                        Path::Predicate { iri, inverse: false } => iri.clone(),
                        p => panic!("{p:?}"),
                    },
                    label: f.label.get("").cloned().expect("label always present"),
                    placeholder: f.placeholder.get("").cloned(),
                    help: f.help.get("").cloned(),
                    widget: widget_from_iri(f.widget.as_deref().unwrap()).unwrap(),
                    row: f.layout.unwrap().row,
                    col: f.layout.unwrap().col,
                    group: f.group.clone(),
                    default_value: f.default_value.clone(),
                    ordered: false,
                    see: None,
                    edit: None,
                })
                .collect(),
        }
    }

    #[test]
    fn conversion_is_lossless() {
        for dp in [Some("name"), None] {
            let l = layout(dp);
            let s = form_spec_from_layout(&l, "C");
            assert_eq!(s.target_class, "C");
            assert_eq!(s.display_property.as_deref(), dp);
            let ids: Vec<_> = s.groups.iter().map(|g| g.id.as_str()).collect();
            assert_eq!(ids, ["a", "b"]);
            assert_eq!(s.groups.iter().map(|g| g.order).collect::<Vec<_>>(), [0, 1]);
            assert!(s.groups.iter().all(|g| !g.id.is_empty()));
            assert!(s.shapes.is_empty() && s.constraints.is_empty());
            for (i, f) in s.fields.iter().enumerate() {
                assert_eq!(f.order, i as u32);
                assert_eq!(f.path, Path::Predicate { iri: f.id.clone(), inverse: false });
                assert_eq!(f.value_kind, ValueKind::Unspecified);
                assert_eq!(f.min_count, 0);
                assert_eq!(f.max_count, None);
                if i % 4 == 1 {
                    assert_eq!(f.group, None);
                }
            }
            let back = layout_from_form_spec(&s);
            assert_eq!(serde_json::to_value(&l).unwrap(), serde_json::to_value(&back).unwrap());
        }
    }

    #[test]
    fn form_spec_json_round_trip() {
        let mut f = Field {
            id: "p".into(),
            path: Path::Predicate { iri: "p".into(), inverse: false },
            order: 3,
            group: Some("g".into()),
            layout: Some(FieldLayout { row: 1, col: 2 }),
            min_count: 1,
            max_count: Some(4),
            value_kind: ValueKind::Literal { datatype: "xsd:string".into(), units: vec![] },
            constraints: vec![
                Constraint::Pattern("x".into()),
                Constraint::MinLength(1),
                Constraint::MaxLength(9),
                Constraint::MinInclusive("0".into()),
                Constraint::MaxInclusive("9".into()),
                Constraint::In(vec![Term::iri("a")]),
                Constraint::HasValue(Term::iri("v")),
            ],
            widget: Some(dash::TEXT_FIELD_EDITOR.into()),
            table_order: Some(2),
            editable: Editability::ReadOnly,
            severity: Severity::Warning,
            ..Default::default()
        };
        f.label.insert("en".into(), "L".into());
        f.label.insert("".into(), "U".into());
        f.description.insert("fr".into(), "d".into());
        f.placeholder.insert("".into(), "ph".into());
        f.help.insert("en".into(), "h".into());
        let mut g = Group { id: "g".into(), order: 1, ..Default::default() };
        g.label.insert("en".into(), "G".into());
        let spec = FormSpec {
            target_class: "C".into(),
            target_classes: vec!["C".into(), "D".into()],
            title: "T".into(),
            label: LangMap::from([("fr".into(), "T".into())]),
            display_property: Some("n".into()),
            card: Some(CardHints { subtitle: Some("s".into()), image: None }),
            shapes: vec!["S".into()],
            groups: vec![g, Group { id: "h".into(), ..Default::default() }],
            fields: vec![f, Field::default()],
            constraints: vec![Constraint::HasValue(Term::iri("z"))],
            capabilities: vec![],
            server_validated_only: true,
            reasoning: vec![RulePlacement {
                rule: "n3_rule_1".into(),
                placement: RuleSite::Server,
                reason: Some(ServerReason::OutOfSlice),
                key: Some("http://e/x".into()),
            }],
            variants: None,
        };
        let j = serde_json::to_string(&spec).unwrap();
        assert_eq!(serde_json::from_str::<FormSpec>(&j).unwrap(), spec);

        // Compact JSON (skipped defaults) must read back.
        let d = FormSpec { fields: vec![Field::default()], groups: vec![Group::default()], ..Default::default() };
        assert_eq!(serde_json::from_str::<FormSpec>(&serde_json::to_string(&d).unwrap()).unwrap(), d);
        let conv = form_spec_from_layout(&layout(None), "C");
        assert_eq!(serde_json::from_str::<FormSpec>(&serde_json::to_string(&conv).unwrap()).unwrap(), conv);
        assert!(!serde_json::to_string(&conv).unwrap().contains("\"card\""), "unset card hints serialise to nothing");
        assert_eq!(serde_json::from_str::<FormSpec>("{}").unwrap(), FormSpec::default());

        let v = serde_json::to_value(Field::default()).unwrap();
        for k in ["editable", "severity", "value_kind", "min_count"] {
            assert!(v.get(k).is_none(), "{k} should be skipped");
        }
    }

    #[test]
    fn variant_set_round_trip_and_old_json() {
        let vs = VariantSet {
            mode: VariantMode::Xone,
            variants: vec![
                Variant { class: Some("http://ex/Card".into()), label: untagged("Card"), ..Default::default() },
                Variant::default(),
            ],
        };
        let spec = FormSpec { variants: Some(vs.clone()), ..Default::default() };
        let json = serde_json::to_string(&spec).unwrap();
        assert!(json.contains("\"mode\":\"xone\""), "{json}");
        let back: FormSpec = serde_json::from_str(&json).unwrap();
        assert_eq!(back.variants, Some(vs));

        let old: FormSpec = serde_json::from_str(r#"{"target_class":"A","title":"A"}"#).unwrap();
        assert!(old.variants.is_none());
        assert!(!serde_json::to_string(&old).unwrap().contains("\"variants\""));
    }

    #[test]
    fn variant_retain_fields_filters_all() {
        let f = |id: &str, group: Option<&str>| Field {
            id: id.into(),
            path: Path::Predicate { iri: id.into(), inverse: false },
            group: group.map(str::to_string),
            ..Default::default()
        };
        let g = |id: &str| Group { id: id.into(), ..Default::default() };
        let spec = FormSpec {
            fields: vec![f("a", None), f("b", Some("g1"))],
            groups: vec![g("g1")],
            variants: Some(VariantSet {
                mode: VariantMode::Or,
                variants: vec![Variant {
                    fields: vec![f("b", None), f("c", Some("g2"))],
                    groups: vec![g("g2")],
                    ..Default::default()
                }],
            }),
            ..Default::default()
        };
        let mut ab = spec.clone();
        ab.retain_fields(|x| x.id != "c");
        let ids = |fs: &[Field]| fs.iter().map(|x| x.id.clone()).collect::<Vec<_>>();
        assert_eq!(ids(&ab.fields), ["a", "b"]);
        let v = &ab.variants.as_ref().unwrap().variants[0];
        assert_eq!(ids(&v.fields), ["b"]);
        assert!(v.groups.is_empty());
        assert!(!serde_json::to_string(&ab).unwrap().contains("\"c\""));
        let mut a = spec;
        a.retain_fields(|x| x.id == "a");
        assert!(a.variants.is_none());
        assert!(a.groups.is_empty());
    }

    #[test]
    fn field_help_order() {
        let m = |v: &[(&str, &str)]| -> LangMap { v.iter().map(|(k, t)| (k.to_string(), t.to_string())).collect() };
        let mut f = Field::default();
        assert_eq!(field_help(&f, "fr", None), None, "all empty");
        assert_eq!(field_help(&f, "fr", Some("H")).as_deref(), Some("H"), "host only");
        f.description = m(&[("fr", "Aide")]);
        assert_eq!(field_help(&f, "fr", Some("H")).as_deref(), Some("Aide"), "description beats host");
        f.description = m(&[("", "Aide2")]);
        assert_eq!(field_help(&f, "fr", None).as_deref(), Some("Aide2"), "untagged shows under any lang");
        f.help = m(&[("", "S")]);
        assert_eq!(field_help(&f, "fr", Some("H")).as_deref(), Some("S"), "help beats description");
    }

    #[test]
    fn pick_label_order() {
        let m = |v: &[(&str, &str)]| -> LangMap {
            v.iter().map(|(k, t)| (k.to_string(), t.to_string())).collect()
        };
        let all = m(&[("", "U"), ("de", "D"), ("en", "E"), ("fr", "F")]);
        assert_eq!(pick_label(&all, "de"), "D");
        assert_eq!(pick_label(&all, "DE"), "D");
        assert_eq!(pick_label(&all, "fr-CA"), "F");
        assert_eq!(pick_label(&all, "es"), "E");
        assert_eq!(pick_label(&m(&[("", "U"), ("de", "D"), ("fr", "F")]), "es"), "F");
        assert_eq!(pick_label(&m(&[("", "U"), ("de", "D")]), "es"), "U");
        assert_eq!(pick_label(&m(&[("de", "D"), ("it", "I")]), "es"), "D");
        assert_eq!(pick_label(&LangMap::new(), "es"), "");
        assert_eq!(pick_label(&m(&[("", "U"), ("en", "E")]), ""), "U");
    }

    #[test]
    fn mode_serde_and_not_in_spec() {
        for (m, s) in [(Mode::Create, "\"create\""), (Mode::Edit, "\"edit\""), (Mode::View, "\"view\"")] {
            assert_eq!(serde_json::to_string(&m).unwrap(), s);
            assert_eq!(serde_json::from_str::<Mode>(s).unwrap(), m);
        }
        let mut spec = form_spec_from_layout(&layout(Some("n")), "C");
        spec.fields[0].value_kind = ValueKind::Nested { spec: Box::new(spec.clone()) };
        let v = serde_json::to_value(&spec).unwrap();
        assert!(v.get("mode").is_none());
        assert!(v["fields"][0]["value_kind"]["spec"].get("mode").is_none());
        for f in v["fields"].as_array().unwrap() {
            assert!(f.get("mode").is_none());
        }
        for g in v["groups"].as_array().unwrap() {
            assert!(g.get("mode").is_none());
        }
    }

    #[test]
    fn qualified_slots_backcompat() {
        let f: Field = serde_json::from_str(r#"{"id":"a"}"#).unwrap();
        assert!(f.slots.is_empty());
        assert!(!serde_json::to_string(&Field::default()).unwrap().contains("\"slots\""));
        let c: Capability =
            serde_json::from_str(r#"{"construct":"sh:x","shape":"s","treatment":"validated_only"}"#).unwrap();
        assert_eq!(c.reason, None);
        assert!(!serde_json::to_string(&c).unwrap().contains("\"reason\""));
        let c = Capability { reason: Some(CapabilityReason::NotDisjoint), ..c };
        let json = serde_json::to_string(&c).unwrap();
        assert!(json.contains(r#""reason":"not_disjoint""#), "{json}");
        assert_eq!(serde_json::from_str::<Capability>(&json).unwrap(), c);
    }

    #[test]
    fn qualified_slots_roundtrip() {
        let slots = vec![
            Slot {
                shape: Some("http://example.org/ns#S".into()),
                label: untagged("Primary"),
                min_count: 1,
                max_count: Some(1),
                constraints: vec![Constraint::Class("http://example.org/ns#P".into())],
                siblings: vec![],
            },
            Slot { shape: None, label: other_slot_label(), ..Default::default() },
        ];
        let f = Field { id: "a".into(), slots, ..Default::default() };
        let back: Field = serde_json::from_str(&serde_json::to_string(&f).unwrap()).unwrap();
        assert_eq!(back, f);
    }

    #[test]
    fn form_spec_json_round_trip_full() {
        let inner = FormSpec {
            target_class: "Inner".into(),
            fields: vec![Field {
                id: "q".into(),
                path: Path::Predicate { iri: "q".into(), inverse: false },
                ..Default::default()
            }],
            ..Default::default()
        };
        let mut f1 = Field {
            id: "p".into(),
            path: Path::Predicate { iri: "p".into(), inverse: true },
            editable: Editability::Computed,
            constraints: vec![
                Constraint::Datatype(xsd::STRING.into()),
                Constraint::Pattern("^a".into()),
                Constraint::MinLength(1),
                Constraint::MaxLength(5),
                Constraint::MinInclusive("1".into()),
                Constraint::MaxInclusive("9".into()),
                Constraint::MinExclusive("0".into()),
                Constraint::MaxExclusive("10".into()),
                Constraint::In(vec![Term::iri("a"), Term::literal("x", xsd::STRING), Term::lang_literal("y", "fr")]),
                Constraint::HasValue(Term::iri("v")),
                Constraint::Class("C".into()),
                Constraint::Node("N".into()),
                Constraint::Other { kind: "sparql".into(), json: "{\"select\":\"…\"}".into() },
            ],
            ..Default::default()
        };
        f1.value_kind = ValueKind::Enum {
            members: vec![
            EnumMember { iri: "i".into(), label: LangMap::from([("en".into(), "I".into())]), term: None },
            EnumMember { iri: String::new(), label: LangMap::new(), term: Some(Term::literal("x", xsd::STRING)) },
        ],
        };
        let f2 = Field {
            id: "seq".into(),
            path: Path::Sequence {
                steps: vec![
                    Path::Predicate { iri: "p".into(), inverse: false },
                    Path::Predicate { iri: "q".into(), inverse: false },
                ],
            },
            value_kind: ValueKind::Nested { spec: Box::new(inner) },
            ..Default::default()
        };
        let f3 = Field {
            id: "u".into(),
            path: Path::Predicate { iri: "u".into(), inverse: false },
            viewer: Some("http://datashapes.org/dash#LabelViewer".into()),
            single_line: Some(false),
            composite: true,
            value_kind: ValueKind::union(vec![
                    ValueKind::Reference { class: "A".into() },
                    ValueKind::Reference { class: "B".into() },
                    ValueKind::Literal { datatype: xsd::STRING.into(), units: vec![] },
                ]),
            ..Default::default()
        };
        let spec = FormSpec {
            target_class: "C".into(),
            groups: vec![Group { id: "g".into(), order: 1, ..Default::default() }],
            fields: vec![f1, f2, f3],
            constraints: vec![Constraint::Other { kind: "k".into(), json: "{}".into() }],
            ..Default::default()
        };
        let s = serde_json::to_string(&spec).unwrap();
        assert_eq!(serde_json::from_str::<FormSpec>(&s).unwrap(), spec);
    }

    fn fact() -> dolfin_ir::explain::FactTriple {
        use dolfin_ir::explain::{FactObject, FactTriple};
        FactTriple { s: "s".into(), p: "p".into(), o: FactObject::Iri("x".into()) }
    }

    #[test]
    fn field_value_inferred_ctor() {
        match FieldValue::inferred(Term::iri("x"), fact()) {
            FieldValue::Term { origin, graph, provenance, .. } => {
                assert_eq!(origin, Origin::Inferred);
                assert!(graph.is_none());
                assert_eq!(provenance.unwrap().0, fact());
            }
            _ => panic!("not a term"),
        }
    }

    #[test]
    fn field_value_provenance_keeps_lang_no_normalisation() {
        use dolfin_ir::explain::{FactObject, FactTriple};
        let p = Provenance(FactTriple {
            s: "s".into(),
            p: "p".into(),
            o: FactObject::Literal { value: "chat".into(), datatype: None, lang: Some("fr".into()) },
        });
        let back: Provenance = serde_json::from_str(&serde_json::to_string(&p).unwrap()).unwrap();
        assert_eq!(back, p);
    }

    #[test]
    fn field_value_round_trip() {
        for o in [Origin::Asserted, Origin::Inferred, Origin::Default] {
            rt(&FieldValue::Term {
                term: Term::iri("x"),
                origin: o,
                graph: Some("g".into()),
                provenance: Some(Provenance(fact())),
            });
            rt(&FieldValue::Term { term: Term::iri("x"), origin: o, graph: None, provenance: None });
        }
        let lang = Term::lang_literal("x", "fr");
        match &lang {
            Term::Literal { datatype, lang, .. } => {
                assert_eq!(datatype, rdf::LANG_STRING);
                assert_eq!(lang.as_deref(), Some("fr"));
            }
            t => panic!("{t:?}"),
        }
        rt(&FieldValue::asserted(lang));
        rt(&FieldValue::asserted(Term::BlankNode { id: "b0".into() }));
        let inner = FieldValue::Draft { class: "Inner".into(), values: FieldValues::new() };
        let outer =
            FieldValue::Draft { class: "Outer".into(), values: FieldValues::from([("n".to_string(), vec![inner])]) };
        rt(&outer);

        let min = serde_json::to_value(FieldValue::asserted(Term::iri("x"))).unwrap();
        for k in ["origin", "graph", "provenance"] {
            assert!(min.get(k).is_none(), "{k} must be skipped");
        }
        let d = serde_json::to_value(&outer).unwrap();
        for k in ["origin", "graph", "provenance"] {
            assert!(d.get(k).is_none(), "draft has no {k}");
        }
        assert_eq!(serde_json::to_string(&Provenance(fact())).unwrap(), r#"{"s":"s","p":"p","o":{"Iri":"x"}}"#);
    }

    #[test]
    fn sparse_json_defaults() {
        let v: FieldValue = serde_json::from_str(r#"{"kind":"term","term":{"type":"iri","value":"x"}}"#).unwrap();
        assert_eq!(v, FieldValue::Term { term: Term::iri("x"), origin: Origin::Asserted, graph: None, provenance: None });
        let d: FieldValue = serde_json::from_str(r#"{"kind":"draft","class":"C"}"#).unwrap();
        assert_eq!(d, FieldValue::Draft { class: "C".into(), values: FieldValues::new() });
        let s: FormSpec =
            serde_json::from_str(r#"{"fields":[{"id":"a","path":{"kind":"predicate","iri":"a"}}]}"#).unwrap();
        let f = &s.fields[0];
        assert_eq!(f.path, Path::Predicate { iri: "a".into(), inverse: false });
        assert_eq!(f.min_count, 0);
        assert_eq!(f.value_kind, ValueKind::Unspecified);
        assert_eq!(f.editable, Editability::Editable);
        assert_eq!(f.severity, Severity::Violation);
        let k: ValueKind = serde_json::from_str(r#"{"kind":"enum","members":[{"iri":"i"}]}"#).unwrap();
        assert_eq!(k, ValueKind::Enum { members: vec![EnumMember { iri: "i".into(), label: LangMap::new(), term: None }] });
        let t: Term = serde_json::from_str(r#"{"type":"literal","value":"v","datatype":"d"}"#).unwrap();
        assert_eq!(t, Term::literal("v", "d"));
        // wire pins
        assert_eq!(
            serde_json::to_string(&Constraint::HasValue(Term::iri("x"))).unwrap(),
            r#"{"has_value":{"type":"iri","value":"x"}}"#
        );
        assert_eq!(
            serde_json::to_string(&Constraint::In(vec![Term::iri("x")])).unwrap(),
            r#"{"in":[{"type":"iri","value":"x"}]}"#
        );
    }

    #[test]
    fn formol_mapping_is_expressible() {
        let unit = "http://qudt.org/vocab/unit/KiloM-PER-HR";
        let b = FieldValue::asserted(Term::literal("true", xsd::BOOLEAN));
        let q = FieldValue::asserted(Term::literal("42", unit));
        match &q {
            FieldValue::Term { term: Term::Literal { value, datatype, .. }, .. } => {
                assert_eq!((value.as_str(), datatype.as_str()), ("42", unit));
            }
            v => panic!("{v:?}"),
        }
        let list = vec![
            FieldValue::asserted(Term::literal("a", xsd::STRING)),
            FieldValue::asserted(Term::literal("b", xsd::STRING)),
        ];
        let unset: Vec<FieldValue> = vec![];
        let existing = FieldValue::asserted(Term::iri("http://e/1"));
        let manual = FieldValue::asserted(Term::iri("http://e/1"));
        assert_eq!(existing, manual); // no flag: Existing == Manual
        let new = FieldValue::Draft {
            class: "http://e/C".into(),
            values: FieldValues::from([("n".to_string(), vec![b.clone()])]),
        };
        assert!(matches!(new, FieldValue::Draft { .. }));
        let all = FieldValues::from([
            ("bool".to_string(), vec![b]),
            ("qty".to_string(), vec![q]),
            ("list".to_string(), list),
            ("unset".to_string(), unset),
            ("ref".to_string(), vec![existing]),
            ("new".to_string(), vec![new]),
        ]);
        let s = serde_json::to_string(&all).unwrap();
        assert_eq!(serde_json::from_str::<FieldValues>(&s).unwrap(), all);
    }

    #[test]
    fn capab_serde_roundtrip_and_old_json() {
        let spec = FormSpec {
            target_class: "http://x/A".into(),
            capabilities: vec![
                Capability {
                    construct: "sh:pattern".into(),
                    shape: "http://x/S".into(),
                    path: Some("<http://x/p>".into()),
                    treatment: Treatment::ValidatedOnly,
                    reason: None,
                },
                Capability {
                    construct: "sh:sparql".into(),
                    shape: "http://x/S".into(),
                    path: None,
                    treatment: Treatment::ServerValidatedOnly,
                    reason: None,
                },
            ],
            ..Default::default()
        };
        let j = serde_json::to_string(&spec).unwrap();
        assert!(j.contains(r#""treatment":"validated_only""#), "{j}");
        assert!(j.contains(r#""treatment":"server_validated_only""#), "{j}");
        let v: serde_json::Value = serde_json::from_str(&j).unwrap();
        assert!(v["capabilities"][1].get("path").is_none());
        let back = serde_json::from_str::<FormSpec>(&j).unwrap();
        assert_eq!(back, spec);
        assert!(!back.server_validated_only, "set by the deriver only");
        let old: FormSpec =
            serde_json::from_str(r#"{"target_class":"http://x/A","title":"A"}"#).unwrap();
        assert!(old.capabilities.is_empty() && !old.server_validated_only);
        assert!(!serde_json::to_string(&old).unwrap().contains("capabilities"));
    }

    #[test]
    fn capability_flag_and_path_text_serde() {
        let spec = FormSpec {
            target_class: "http://x/A".into(),
            server_validated_only: true,
            fields: vec![Field {
                id: "(<http://x/p>|<http://x/q>)".into(),
                path: Path::Sequence { steps: vec![] },
                path_text: Some("(<http://x/p>|<http://x/q>)".into()),
                ..Default::default()
            }],
            ..Default::default()
        };
        let j = serde_json::to_string(&spec).unwrap();
        assert!(j.contains(r#""server_validated_only":true"#) && j.contains(r#""path_text""#), "{j}");
        assert_eq!(serde_json::from_str::<FormSpec>(&j).unwrap(), spec);
        let plain = serde_json::to_string(&FormSpec::default()).unwrap();
        assert!(!plain.contains("server_validated_only"), "{plain}");
        // Old JSON (no flag, no path_text) parses to the defaults.
        let old: Field =
            serde_json::from_str(r#"{"id":"p","path":{"kind":"predicate","iri":"p"},"order":0}"#).unwrap();
        assert_eq!(old.path_text, None);
    }

    #[test]
    fn capability_field_key_is_no_triple_key() {
        let mut f = Field { path: Path::Sequence { steps: vec![] }, ..Default::default() };
        f.path_text = Some("(<http://x/p>)*".into());
        assert_eq!(f.key(), "(<http://x/p>)*");
        assert_eq!(split_key(&f.key()), None, "a view-only key emits no triple");
        let g = Field { path: Path::Predicate { iri: "http://x/p".into(), inverse: false }, ..Default::default() };
        assert_eq!(g.key(), "http://x/p");
        assert_eq!(f.direct_predicate(), None);
    }

    #[test]
    fn capability_form_checks_include_property_level() {
        let c = |path: Option<&str>, t| Capability {
            construct: "sh:x".into(),
            shape: "http://x/S".into(),
            path: path.map(str::to_owned),
            treatment: t,
            reason: None,
        };
        let spec = FormSpec {
            capabilities: vec![
                c(None, Treatment::FormLevelCheck),
                c(Some("<http://x/p>"), Treatment::FormLevelCheck),
                c(Some("<http://x/q>"), Treatment::ReadOnlyField),
            ],
            ..Default::default()
        };
        assert_eq!(spec.form_checks().count(), 2);
    }

    #[test]
    fn multi_type_ir_additions_backcompat() {
        let f: FormSpec = serde_json::from_str(
            r#"{"target_class":"A","title":"A","groups":[{"id":"g","order":0}],"fields":[{"id":"p","path":{"kind":"predicate","iri":"p"},"order":0}]}"#,
        )
        .unwrap();
        assert!(f.target_classes.is_empty() && !f.groups[0].class_section);
        assert!(f.fields[0].origin_classes.is_empty() && f.fields[0].property_group.is_none());
        assert!(f.fields[0].table_order.is_none());
        let j = serde_json::to_string(&f).unwrap();
        for k in ["target_classes", "class_section", "origin_classes", "property_group", "table_order"] {
            assert!(!j.contains(k), "{k} in {j}");
        }
    }

    #[test]
    fn value_kind_each_variant_round_trip() {
        rt(&ValueKind::Unspecified);
        rt(&ValueKind::Literal { datatype: xsd::STRING.into(), units: vec![] });
        rt(&ValueKind::Enum {
            members: vec![EnumMember {
                iri: "i".into(),
                label: LangMap::from([("en".to_string(), "I".to_string())]),
                ..Default::default()
            }],
        });
        rt(&ValueKind::Reference { class: "C".into() });
        rt(&ValueKind::Nested {
            spec: Box::new(FormSpec { target_class: "N".into(), ..Default::default() }),
        });
        // a mixed union is allowed
        rt(&ValueKind::union(vec![
                ValueKind::Reference { class: "A".into() },
                ValueKind::Literal { datatype: xsd::STRING.into(), units: vec![] },
            ]));
    }

    #[test]
    fn union_exclusive_labels_serde() {
        let v = ValueKind::union(vec![ValueKind::Literal { datatype: xsd::STRING.into(), units: vec![] }]);
        let s = serde_json::to_string(&v).unwrap();
        assert!(!s.contains("exclusive") && !s.contains("labels"), "{s}");
        assert_eq!(serde_json::from_str::<ValueKind>(&s).unwrap(), v);
        match serde_json::from_str::<ValueKind>(r#"{"kind":"union","kinds":[]}"#).unwrap() {
            ValueKind::Union { kinds, exclusive, labels } => {
                assert!(kinds.is_empty() && !exclusive && labels.is_empty())
            }
            k => panic!("{k:?}"),
        }
        let x = ValueKind::Union {
            kinds: vec![ValueKind::Reference { class: "A".into() }],
            exclusive: true,
            labels: vec![LangMap::from([("en".to_string(), "A".to_string())])],
        };
        let sx = serde_json::to_string(&x).unwrap();
        assert!(sx.contains(r#""exclusive":true"#) && sx.contains("labels"), "{sx}");
        assert_eq!(serde_json::from_str::<ValueKind>(&sx).unwrap(), x);
    }

    #[test]
    fn nested_union_of_references() {
        let inner = FormSpec {
            target_class: "N".into(),
            fields: vec![Field {
                id: "f".into(),
                value_kind: ValueKind::union(vec![
                        ValueKind::Reference { class: "A".into() },
                        ValueKind::Reference { class: "B".into() },
                    ]),
                ..Default::default()
            }],
            ..Default::default()
        };
        let k = ValueKind::Nested { spec: Box::new(inner) };
        rt(&k);
        let v = serde_json::to_value(&k).unwrap();
        assert_eq!(v["spec"]["fields"][0]["value_kind"]["kinds"][1]["class"], "B");
    }

    #[test]
    fn quantity_kind_and_value() {
        let u = |s: &str| IrUnit { iri: format!("http://qudt.org/vocab/unit/{s}"), symbol: s.into() };
        let kind = ValueKind::Literal { datatype: u("M").iri, units: vec![u("M"), u("CentiM")] };
        let val = FieldValue::default_literal("", u("M").iri);
        rt(&kind);
        rt(&val);
        let bare = serde_json::to_value(ValueKind::Literal { datatype: u("M").iri, units: vec![] }).unwrap();
        assert!(bare.get("units").is_none());
    }

    #[test]
    fn field_value_constructors() {
        assert_eq!(FieldValue::asserted_iri("x"), FieldValue::asserted(Term::iri("x")));
        match FieldValue::default_literal("1", xsd::STRING) {
            FieldValue::Term { origin, .. } => assert_eq!(origin, Origin::Default),
            _ => panic!("expected Term"),
        }
    }

    #[test]
    fn field_value_stable_json() {
        assert_eq!(
            serde_json::to_string(&FieldValue::asserted_literal("42", "http://qudt.org/vocab/unit/KiloM-PER-HR"))
                .unwrap(),
            r#"{"kind":"term","term":{"type":"literal","value":"42","datatype":"http://qudt.org/vocab/unit/KiloM-PER-HR"}}"#
        );
        let full = FieldValue::Term {
            term: Term::iri("x"),
            origin: Origin::Inferred,
            graph: Some("g".into()),
            provenance: Some(Provenance(fact())),
        };
        assert_eq!(
            serde_json::to_string(&full).unwrap(),
            r#"{"kind":"term","term":{"type":"iri","value":"x"},"origin":"inferred","graph":"g","provenance":{"s":"s","p":"p","o":{"Iri":"x"}}}"#
        );
    }

    #[test]
    fn default_value_too_many_defaults_rules() {
        assert_eq!(too_many_defaults(Some(1), 2), Some(SEVERAL_ON_SINGLE));
        assert_eq!(too_many_defaults(Some(1), 1), None);
        assert_eq!(too_many_defaults(None, 5), None);
    }

    #[test]
    fn field_default_value_serde_and_old_json() {
        let f: Field = serde_json::from_str("{}").unwrap();
        assert!(f.default_value.is_empty());
        assert!(!serde_json::to_string(&f).unwrap().contains("default_value"));
        let g = Field { default_value: vec![Term::literal("5", xsd::INTEGER)], ..Default::default() };
        assert_eq!(serde_json::from_str::<Field>(&serde_json::to_string(&g).unwrap()).unwrap(), g);
    }

    #[test]
    fn rdf_lang_string_single_copy() {
        assert_eq!(rdf::LANG_STRING, dolfin_ir::RDF_LANG_STRING);
    }

    const A: &str = "http://ex/A";
    const B: &str = "http://ex/B";

    fn dprop(name: &str, max: Option<u32>) -> dolfin_ir::IrProperty {
        dolfin_ir::IrProperty {
            name: name.into(),
            predicate_iri: format!("http://ex/{name}"),
            value_type: dolfin_ir::IrValueType::String,
            required: false,
            min_count: 0,
            max_count: max,
            list: false,
            quantity: None,
        }
    }

    /// A declares `p` (single) and `q`; B is a subclass with no own properties.
    fn dir() -> DolfinIR {
        let ff = |n: &str| IrFormField { property: n.into(), label: n.into(), ..Default::default() };
        let a = IrConcept {
            name: "A".into(),
            iri: A.into(),
            properties: vec![dprop("p", Some(1)), dprop("q", None)],
            form: IrFormLayout { fields: vec![ff("p"), ff("q")], ..Default::default() },
            ..Default::default()
        };
        let b = IrConcept { name: "B".into(), iri: B.into(), parents: vec!["A".into()], ..Default::default() };
        DolfinIR { base_iri: "http://ex/".into(), concepts: vec![a, b], ..Default::default() }
    }

    fn dfield(name: &str, origin: Option<&str>, kind: ValueKind, dv: Vec<Term>) -> Field {
        Field {
            id: format!("http://ex/{name}"),
            path: Path::Predicate { iri: format!("http://ex/{name}"), inverse: false },
            origin_class: origin.map(Into::into),
            value_kind: kind,
            default_value: dv,
            ..Default::default()
        }
    }

    fn lit() -> ValueKind {
        ValueKind::Literal { datatype: xsd::STRING.into(), units: vec![] }
    }

    fn spec(class: &str, fields: Vec<Field>) -> FormSpec {
        FormSpec { target_class: class.into(), fields, ..Default::default() }
    }

    fn form_default<'a>(ir: &'a DolfinIR, prop: &str) -> &'a [Term] {
        &ir.concepts[0].form.fields.iter().find(|f| f.property == prop).unwrap().default_value
    }

    #[test]
    fn apply_spec_defaults_fills_declaring_concept() {
        let x = vec![Term::literal("x", xsd::STRING)];
        let y = vec![Term::literal("y", xsd::STRING)];
        // Own field of A; inherited field of B joined through origin_class.
        let own = spec(A, vec![dfield("p", None, lit(), x.clone())]);
        let inherited = spec(B, vec![dfield("q", Some(A), lit(), y.clone())]);
        let rival = spec(A, vec![dfield("p", None, lit(), y.clone())]);
        let mut ir = dir();
        assert!(apply_spec_defaults(&mut ir, [&own, &inherited, &rival]).is_empty());
        assert_eq!(form_default(&ir, "p"), x, "first spec wins");
        assert_eq!(form_default(&ir, "q"), y);
        // Spec and host agree for every filled field.
        assert_eq!(form_default(&ir, "p"), own.fields[0].default_value);
        assert_eq!(form_default(&ir, "q"), inherited.fields[0].default_value);
        // No specs: IR JSON unchanged, no new key.
        let mut ir = dir();
        let before = serde_json::to_string(&ir).unwrap();
        assert!(apply_spec_defaults(&mut ir, []).is_empty());
        assert_eq!(serde_json::to_string(&ir).unwrap(), before);
        assert!(!before.contains("default_value"));
    }

    #[test]
    fn apply_spec_defaults_reports_suspect_defaults() {
        let msgs = |f: Field| apply_spec_defaults(&mut dir(), [&spec(A, vec![f])]);
        let two = vec![Term::literal("a", xsd::STRING), Term::literal("b", xsd::STRING)];
        let m = msgs(dfield("p", None, lit(), two.clone()));
        assert_eq!(m.len(), 1);
        assert!(m[0].contains("http://ex/p") && m[0].contains("single-valued"), "{m:?}");
        assert!(msgs(dfield("q", None, lit(), two)).is_empty(), "multi-valued q takes two");
        let m = msgs(dfield("q", None, ValueKind::Reference { class: B.into() }, vec![Term::literal("a", xsd::STRING)]));
        assert!(m.len() == 1 && m[0].contains("http://ex/q") && m[0].contains("reference"), "{m:?}");
        let units = vec![IrUnit { iri: "u:m".into(), symbol: "m".into() }];
        let q = |dt: &str| dfield("q", None, ValueKind::Literal { datatype: "u:m".into(), units: units.clone() }, vec![Term::literal("5", dt)]);
        let m = msgs(q("u:km"));
        assert!(m.len() == 1 && m[0].contains("http://ex/q") && m[0].contains("unit"), "{m:?}");
        assert!(msgs(q("u:m")).is_empty());
        assert!(msgs(dfield("p", None, lit(), vec![Term::literal("a", xsd::STRING)])).is_empty());
    }

    #[test]
    fn is_resource_matches_reference_and_classexpr() {
        use dolfin_ir::IrValueType as V;
        assert!(super::is_resource(&V::Reference { concept_iri: A.into() }));
        assert!(super::is_resource(&V::ClassExpr { expr: dolfin_ir::ClassExpr::Class { concept_iri: A.into() } }));
        assert!(!super::is_resource(&V::String));
        assert!(!super::is_resource(&V::Int));
    }

    #[test]
    fn property_key_and_path_by_name() {
        let mut p = dprop("worksFor", None);
        assert_eq!(property_path(&p), ("http://ex/worksFor", false));
        assert_eq!(property_key(&p), "http://ex/worksFor");
        p.name = key_of("http://ex/worksFor", true);
        assert_eq!(property_path(&p), ("http://ex/worksFor", true));
        assert_eq!(property_key(&p), "^http://ex/worksFor");
    }

    #[test]
    fn host_property_binds_by_direction_ir() {
        let fwd = dprop("p", None);
        let mut inv = dprop("p", None);
        inv.name = key_of(&inv.predicate_iri, true);
        let both = IrConcept { properties: vec![fwd, inv], ..Default::default() };
        let mut f = dfield("p", None, lit(), vec![]);
        assert_eq!(host_property(&f, &both).unwrap().name, "p");
        f.path = Path::Predicate { iri: "http://ex/p".into(), inverse: true };
        assert_eq!(host_property(&f, &both).unwrap().name, "^http://ex/p");
        let forward_only = IrConcept { properties: vec![dprop("p", None)], ..Default::default() };
        assert!(host_property(&f, &forward_only).is_none());
    }

    #[test]
    fn apply_spec_defaults_ignores_inverse_field() {
        let mut f = dfield("q", None, ValueKind::Reference { class: B.into() }, vec![Term::iri("http://ex/b1")]);
        f.path = Path::Predicate { iri: "http://ex/q".into(), inverse: true };
        let mut ir = dir();
        let before = serde_json::to_string(&ir).unwrap();
        assert!(apply_spec_defaults(&mut ir, [&spec(A, vec![f])]).is_empty());
        assert_eq!(serde_json::to_string(&ir).unwrap(), before);
    }

    #[test]
    fn client_validation_serde_roundtrip() {
        use super::ClientValidation;
        let v = ClientValidation {
            profile: "rdfs".into(),
            rules_n3: "{ } => { } .".into(),
            shapes_ttl: "@prefix sh: <http://www.w3.org/ns/shacl#> .".into(),
            tbox_nt: "<urn:a> <urn:b> <urn:c> .\n".into(),
        };
        let j = serde_json::to_value(&v).unwrap();
        for k in ["profile", "rules_n3", "shapes_ttl", "tbox_nt"] {
            assert!(j.get(k).is_some(), "{k}");
        }
        assert!(j.get("reasoning").is_none());
        assert_eq!(serde_json::from_value::<ClientValidation>(j).unwrap(), v);
    }

    fn pred_field(iri: &str, cross: &[(dolfin_ir::IrCrossKind, &str)]) -> super::Field {
        super::Field {
            id: iri.into(),
            path: super::Path::Predicate { iri: iri.into(), inverse: false },
            cross: cross
                .iter()
                .map(|(kind, o)| dolfin_ir::IrCrossField { kind: *kind, other_property: (*o).into() })
                .collect(),
            ..Default::default()
        }
    }

    #[test]
    fn less_than_field_json_compat() {
        use super::Field;
        let mut v = serde_json::to_value(Field::default()).unwrap();
        assert!(v.get("cross").is_none(), "empty list not serialized");
        v.as_object_mut().unwrap().remove("cross");
        assert!(serde_json::from_value::<Field>(v).unwrap().cross.is_empty());
        let g = pred_field("http://ex/a", &[(dolfin_ir::IrCrossKind::LessThan, "http://ex/b")]);
        let back: Field = serde_json::from_str(&serde_json::to_string(&g).unwrap()).unwrap();
        assert_eq!(back.cross, g.cross);
    }

    #[test]
    fn less_than_cross_pairs_resolve() {
        use super::{CrossPair, FormSpec};
        use dolfin_ir::IrCrossKind::{LessThan, Other};
        let spec = |fields| FormSpec { fields, ..Default::default() };
        let s = spec(vec![pred_field("http://ex/a", &[(LessThan, "http://ex/b")]), pred_field("http://ex/b", &[])]);
        assert_eq!(s.cross_pairs(), vec![CrossPair { owner: 0, other: 1, kind: LessThan }]);
        let missing = spec(vec![pred_field("http://ex/a", &[(LessThan, "http://ex/missing")])]);
        assert!(missing.cross_pairs().is_empty());
        let ambiguous = spec(vec![
            pred_field("http://ex/a", &[(LessThan, "http://ex/b")]),
            pred_field("http://ex/b", &[]),
            pred_field("http://ex/b", &[]),
        ]);
        assert!(ambiguous.cross_pairs().is_empty());
        let other = spec(vec![pred_field("http://ex/a", &[(Other, "http://ex/b")]), pred_field("http://ex/b", &[])]);
        assert!(other.cross_pairs().is_empty());
    }

    fn has_value_spec(fields: &[(&str, Vec<super::Constraint>)]) -> super::FormSpec {
        super::FormSpec {
            fields: fields
                .iter()
                .map(|(id, cs)| super::Field { id: id.to_string(), constraints: cs.clone(), ..Default::default() })
                .collect(),
            ..Default::default()
        }
    }

    #[test]
    fn has_value_fixed_value_rule() {
        use super::{xsd, Constraint::HasValue, Term};
        let iri = Term::iri("http://ex/A");
        let lit = Term::literal("5", xsd::INTEGER);
        let fr = Term::lang_literal("bonjour", "fr");
        let one = |t: &Term| has_value_spec(&[("p", vec![HasValue(t.clone())])]);
        assert_eq!(one(&iri).fixed_value("p"), Some(&iri));
        assert_eq!(one(&lit).fixed_value("p"), Some(&lit));
        assert_eq!(one(&fr).fixed_value("p"), Some(&fr), "a language-tagged value is fixed, full term kept");
        assert_eq!(one(&iri).fixed_value("q"), None);
        let two = has_value_spec(&[("p", vec![HasValue(iri.clone()), HasValue(lit.clone())])]);
        assert_eq!(two.fixed_value("p"), None, "two values = value set");
        let same = has_value_spec(&[("p", vec![HasValue(iri.clone())]), ("p", vec![HasValue(iri.clone())])]);
        assert_eq!(same.fixed_value("p"), Some(&iri));
        let diff = has_value_spec(&[("p", vec![HasValue(iri.clone())]), ("p", vec![HasValue(lit.clone())])]);
        assert_eq!(diff.fixed_value("p"), None);
        let mut u = one(&iri);
        u.fields[0].unsatisfiable = true;
        assert_eq!(u.fixed_value("p"), None);
        assert_eq!(one(&Term::BlankNode { id: "b0".into() }).fixed_value("p"), None);
        assert_eq!(has_value_spec(&[("p", vec![])]).fixed_value("p"), None);
    }

    #[test]
    fn has_value_terms_round_trip() {
        use super::{rdf, xsd, Constraint, FormSpec, Term};
        for t in [Term::iri("http://ex/A"), Term::literal("5", xsd::INTEGER), Term::lang_literal("bonjour", "fr")] {
            let c = Constraint::HasValue(t);
            let back: Constraint = serde_json::from_str(&serde_json::to_string(&c).unwrap()).unwrap();
            assert_eq!(back, c);
        }
        let j = serde_json::to_string(&Constraint::HasValue(Term::lang_literal("bonjour", "fr"))).unwrap();
        assert!(j.contains(r#""lang":"fr""#) && j.contains(rdf::LANG_STRING), "{j}");
        // An older served spec: `has_value` present, no `editable` key.
        let old = r#"{"target_class":"C","title":"C","fields":[{"id":"p","path":{"kind":"predicate","iri":"p"},"order":0,
            "constraints":[{"has_value":{"type":"literal","value":"EUR","datatype":"http://www.w3.org/2001/XMLSchema#string"}}]}]}"#;
        let spec: FormSpec = serde_json::from_str(old).unwrap();
        assert_eq!(spec.fixed_value("p"), Some(&Term::literal("EUR", xsd::STRING)));
    }
}
