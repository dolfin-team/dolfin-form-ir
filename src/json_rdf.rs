//! JSON value → RDF object, typed by the property's [`IrValueType`]: the one
//! typing shared by Agrafe's write path (`api_gateway::resolve_rdf_object`)
//! and the browser (plan Step 6). A string is a node only when the property
//! says so (`Reference` / `ClassExpr`, or a `list` given as its head IRI),
//! never because it looks like an IRI.
//!
//! Two entries over one conversion: [`json_object`] (strict, `Err` for what
//! the write gate rejects, through the same [`scalar_type_ok`]) and
//! [`json_object_or_default`] (the server's write path after validation,
//! keeping its old fallbacks).

use dolfin_ir::{DolfinIR, IrProperty, IrValueType};
use oxrdf::{Literal, NamedNode, NamedNodeRef, Term};
use serde_json::Value;
use std::collections::BTreeMap;

use crate::{rdf, xsd};

/// An RDF object value as produced by the API gateway after IR validation.
/// Serialized (externally tagged: `{"Iri": "…"}`, `{"TypedLiteral":
/// ["lexical", "datatype"]}`, `{"List": [...]}`) by `GET /pending`.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum RdfObject {
    /// An IRI (used for Reference-typed properties).
    Iri(String),
    StringLiteral(String),
    IntLiteral(i64),
    FloatLiteral(f64),
    BoolLiteral(bool),
    /// `"lexical"^^<datatype IRI>` (the temporal `xsd:` kinds), lexical
    /// form already checked by `validate_triple`.
    TypedLiteral(String, String),
    /// A `list of T` value given as members: stored as an `rdf:List` of
    /// cells (`rdf:first` / `rdf:rest`, ending in `rdf:nil`), as `.dlf`
    /// list facts write it. Members are never `List`s themselves.
    List(Vec<RdfObject>),
    /// `"lexical"@lang` (an `IrValueType::LangString` value), tag checked by
    /// [`valid_lang_tag`]. Appended. Stored lang literals read back as this
    /// from `/pending` and the commit log (splash-web `term_object`), and from
    /// SPARQL in Formol (`agrafe::term_to_object`).
    LangLiteral(String, String),
    /// An OWL-Time interval (`{"start", "end"}` JSON, [`interval_object`]):
    /// each half `(lexical, datatype IRI)`, `None` when blank, never both.
    /// Like `List`, Agrafe's `quads_in` expands it into a minted
    /// `urn:dolfin:interval:` node (`rdf:type time:Interval`,
    /// `time:hasBeginning` / `time:hasEnd`) and `fold_triples` folds it back.
    /// Appended.
    Interval { start: Option<(String, String)>, end: Option<(String, String)> },
}

/// Key of the language tag in a lang-string JSON object `{"value", "lang"}`.
pub const LANG_KEY: &str = "lang";
const VALUE_KEY: &str = "value";
/// Keys of an interval JSON object ([`interval_json`]).
pub const INTERVAL_START_KEY: &str = "start";
pub const INTERVAL_END_KEY: &str = "end";
/// Datetime marker of an `xsd:dateTime` lexical form: an interval half
/// holding it is a `dateTime`, else a `date` ([`interval_half_type`]).
pub const TIME_MARK: char = 'T';

/// Whether `tag` is a well-formed BCP 47 language tag: the one rule of the
/// browser (form check before submit) and the write gate (oxrdf's own parser).
pub fn valid_lang_tag(tag: &str) -> bool {
    Literal::new_language_tagged_literal("", tag).is_ok()
}

/// The `(value, lang)` of a lang-string JSON object: exactly the two keys,
/// both strings. Never matches a quantity's `{"value","unit"}` or a typed literal.
pub fn lang_object(o: &Value) -> Option<(&str, &str)> {
    let o = o.as_object().filter(|o| o.len() == 2)?;
    Some((o.get(VALUE_KEY)?.as_str()?, o.get(LANG_KEY)?.as_str()?))
}

/// The JSON object of a lang-string value (the user's tag casing kept).
pub fn lang_json(value: &str, lang: &str) -> Value {
    serde_json::json!({ VALUE_KEY: value, LANG_KEY: lang })
}

/// The xsd datatype of a stored literal. `None` for an IRI, a list and a
/// language-tagged literal (`rdf:langString`: its tag has no datatype to keep).
pub fn literal_datatype(o: &RdfObject) -> Option<&str> {
    Some(match o {
        RdfObject::StringLiteral(_) => xsd::STRING,
        RdfObject::IntLiteral(_) => xsd::INTEGER,
        RdfObject::FloatLiteral(_) => xsd::DOUBLE,
        RdfObject::BoolLiteral(_) => xsd::BOOLEAN,
        RdfObject::TypedLiteral(_, d) if d != rdf::LANG_STRING => d.as_str(),
        _ => return None,
    })
}

/// The lexical text of a stored object; a list joins its members.
pub fn literal_lexical(o: &RdfObject) -> String {
    match o {
        RdfObject::Iri(s) | RdfObject::StringLiteral(s) | RdfObject::TypedLiteral(s, _) | RdfObject::LangLiteral(s, _) => {
            s.clone()
        }
        RdfObject::IntLiteral(n) => n.to_string(),
        RdfObject::FloatLiteral(f) => f.to_string(),
        RdfObject::BoolLiteral(b) => b.to_string(),
        RdfObject::List(items) => items.iter().map(literal_lexical).collect::<Vec<_>>().join(", "),
        RdfObject::Interval { start, end } => {
            let lex = |h: &Option<(String, String)>| h.as_ref().map_or("", |(l, _)| l.as_str()).to_owned();
            format!("{}/{}", lex(start), lex(end))
        }
    }
}

/// The RDF term of a scalar object (`List` is expanded by the caller).
pub fn scalar_term(o: &RdfObject) -> Result<Term, String> {
    Ok(match o {
        RdfObject::Iri(iri) => Term::NamedNode(
            NamedNode::new(iri).map_err(|e| format!("invalid object IRI <{iri}>: {e}"))?,
        ),
        RdfObject::StringLiteral(s) => Term::Literal(Literal::new_simple_literal(s)),
        RdfObject::IntLiteral(_) | RdfObject::FloatLiteral(_) | RdfObject::BoolLiteral(_) => Term::Literal(
            Literal::new_typed_literal(
                literal_lexical(o),
                NamedNodeRef::new_unchecked(literal_datatype(o).expect("int/float/bool literals have a datatype")),
            ),
        ),
        RdfObject::TypedLiteral(s, dt) => Term::Literal(Literal::new_typed_literal(
            s,
            NamedNode::new(dt).map_err(|e| format!("invalid datatype IRI <{dt}>: {e}"))?,
        )),
        RdfObject::LangLiteral(s, l) => Term::Literal(
            Literal::new_language_tagged_literal(s, l).map_err(|e| format!("invalid language tag {l:?}: {e}"))?,
        ),
        RdfObject::List(_) => return Err("a list member cannot be a list".into()),
        RdfObject::Interval { .. } => return Err("an interval is not a scalar".into()),
    })
}

/// The value type of one interval half: `DateTime` when it holds
/// [`TIME_MARK`], else `Date`.
pub fn interval_half_type(s: &str) -> IrValueType {
    if s.contains(TIME_MARK) { IrValueType::DateTime } else { IrValueType::Date }
}

/// The JSON object of an interval value; a blank half's key is left out.
pub fn interval_json(start: &str, end: &str) -> Value {
    let mut o = serde_json::Map::new();
    for (k, v) in [(INTERVAL_START_KEY, start), (INTERVAL_END_KEY, end)] {
        if !v.trim().is_empty() {
            o.insert(k.to_owned(), Value::String(v.to_owned()));
        }
    }
    Value::Object(o)
}

/// The `(start, end)` lexical forms of a stored interval node: `half(p)`
/// gives the `(lexical, datatype)` literals of `time:hasBeginning` /
/// `time:hasEnd`. A half is `""` without a literal, else its one literal,
/// whose datatype must be the one its lexical form implies
/// ([`interval_half_type`]). Anything else (two literals, another datatype),
/// or both halves blank, is `None`: not an interval this code wrote.
pub fn interval_from_halves(half: impl Fn(&str) -> Vec<(String, String)>) -> Option<(String, String)> {
    let one = |p: &str| -> Option<String> {
        match half(p).as_slice() {
            [] => Some(String::new()),
            [(lex, dt)] if *dt == xsd::datatype_of(&interval_half_type(lex)) => Some(lex.clone()),
            _ => None,
        }
    };
    let (start, end) = (one(crate::time::HAS_BEGINNING)?, one(crate::time::HAS_END)?);
    (!(start.is_empty() && end.is_empty())).then_some((start, end))
}

/// Whether `prop` is edited with the interval widget: some concept has a
/// property of its predicate whose form field is `IrFormWidget::Interval`.
/// (irukame decides the same from its AST: `form::explicit_widget`.)
pub fn is_interval_property(ir: &DolfinIR, prop: &IrProperty) -> bool {
    ir.concepts.iter().any(|c| {
        c.properties.iter().any(|p| {
            p.predicate_iri == prop.predicate_iri
                && c.form.fields.iter().any(|f| f.property == p.name && f.widget == dolfin_ir::IrFormWidget::Interval)
        })
    })
}

/// The RDF object of an interval JSON object (`{"start", "end"}`, at least
/// one, each a `xsd:date` or `xsd:dateTime` lexical form) on a non-list
/// interval-widget property ([`is_interval_property`]), or why it is invalid;
/// `None` for any other value or property (their checks are unchanged).
// ponytail: reference-typed interval properties (range `time:Interval`) are
// not covered: an object there goes to `resolve` on the public path.
pub fn interval_object(o: &Value, prop: &IrProperty, ir: &DolfinIR) -> Option<Result<RdfObject, String>> {
    let obj = o.as_object().filter(|_| !prop.list && is_interval_property(ir, prop))?;
    Some((|| {
        if obj.is_empty() || obj.keys().any(|k| k != INTERVAL_START_KEY && k != INTERVAL_END_KEY) {
            return Err(format!(
                "expected an interval object {{\"{INTERVAL_START_KEY}\": <date>, \"{INTERVAL_END_KEY}\": <date>}} (at least one), got {o}"
            ));
        }
        let half = |k: &str| -> Result<Option<(String, String)>, String> {
            let Some(v) = obj.get(k) else { return Ok(None) };
            let s = v.as_str().filter(|s| !s.is_empty()).ok_or_else(|| format!("interval {k} {v} is not a date string"))?;
            let t = interval_half_type(s);
            let local = t.temporal_xsd().ok_or_else(|| format!("interval {k} {v}: no xsd type"))?;
            if !dolfin_ir::xsd::is_lexical(local, s) {
                return Err(format!("interval {k} \"{s}\" is not a valid xsd:{local}"));
            }
            Ok(Some((s.to_owned(), xsd::datatype_of(&t))))
        };
        Ok(RdfObject::Interval { start: half(INTERVAL_START_KEY)?, end: half(INTERVAL_END_KEY)? })
    })())
}

/// Any QUDT vocabulary IRI (`unit/`, legacy `currency/`); which ones are
/// units is the dolfin-units resolver's call.
const QUDT_VOCAB_BASE: &str = "http://qudt.org/vocab/";

/// The declared property of `predicate`, if any concept has it.
pub fn find_property<'a>(ir: &'a DolfinIR, predicate: &str) -> Option<&'a IrProperty> {
    ir.concepts.iter().flat_map(|c| c.properties.iter()).find(|p| p.predicate_iri == predicate)
}

/// A quantity value's unit, resolved through dolfin-units.
pub struct ResolvedUnit {
    /// The stored datatype IRI: QUDT when QUDT has the unit, else a
    /// project-namespace one.
    pub iri: String,
    pub canon: String,
    pub scale: f64,
    pub dim: dolfin_units::Dimensions,
}

/// Resolve the `unit` of a quantity value of `prop`.
/// Accepted: a QUDT unit IRI, a project-namespace `<ns>unit/<canonical>`
/// IRI (under `ir.base_iri`), or a legacy `https://dolfin.dev/unit/…` one,
/// rewritten to its QUDT IRI, else to `IrQuantity::unit_ns` (as
/// `canonical_datatype_iri` mints it, the compiled Turtle's datatype),
/// or the predicate's namespace for an IR compiled before `unit_ns`. A project IRI QUDT has is rewritten
/// to QUDT too. Anything else is refused.
pub fn resolve_unit(unit: &str, prop: &IrProperty, ir: &DolfinIR) -> Result<ResolvedUnit, String> {
    let legacy = unit.starts_with(dolfin_units::UNIT_IRI_BASE);
    if !(legacy || unit.starts_with(QUDT_VOCAB_BASE) || unit.starts_with(&ir.base_iri)) {
        return Err(format!(
            "quantity unit <{unit}> is not a QUDT unit IRI (<{}…>), a unit IRI of this project (<{}…unit/…>) \
             or a legacy <{}…> one",
            dolfin_units::QUDT_UNIT_BASE,
            ir.base_iri,
            dolfin_units::UNIT_IRI_BASE
        ));
    }
    let unresolved = |e: dolfin_units::UnitError| format!("quantity unit <{unit}> cannot be resolved: {e}");
    let canon = dolfin_units::canonical_unit(&dolfin_units::unit_input_to_canonical(unit).map_err(unresolved)?);
    // ponytail: default registry, so user `unit` declarations are refused
    // (as before); thread the project's registry when Agrafe needs them.
    let (scale, dim) = dolfin_units::resolve_unit_datatype(&canon).map_err(unresolved)?;
    let iri = match dolfin_units::qudt_unit_iri(&canon) {
        Some(q) => q,
        None if legacy => {
            let predicate = prop.predicate_iri.as_str();
            let ns = match prop.quantity.as_ref().map(|q| q.unit_ns.as_str()) {
                Some(ns) if !ns.is_empty() => ns,
                _ => dolfin_units::vocab::iri_namespace(predicate),
            };
            if ns.is_empty() {
                return Err(format!("quantity unit <{unit}>: predicate <{predicate}> has no namespace"));
            }
            dolfin_units::canonical_datatype_iri(&canon, ns)
        }
        None => unit.to_owned(),
    };
    Ok(ResolvedUnit { iri, canon, scale, dim })
}

/// Whether values of `prop` are T¹ (a `duration` field, or a time
/// quantity such as legacy `Time`): stored as `xsd:dayTimeDuration`.
pub fn is_time(prop: &IrProperty) -> bool {
    let t1 = || dolfin_units::named_dimension("duration").expect("built-in").canonical_string();
    matches!(prop.value_type, IrValueType::Duration)
        || prop.quantity.as_ref().is_some_and(|q| q.dimension_canonical == t1())
}

/// The RDF object of one value (or list member) of a quantity or T¹
/// property, or why it is invalid; `None` for any other property.
/// A quantity is `{"value": <number>, "unit": "<unit IRI>"}` of the
/// property's dimension (any unit of it, compound too, not only
/// `IrQuantity::units`): `"value"^^<unit>`, the lexical form as sent and
/// the unit as `resolve_unit` rewrites it. A T¹ value is that with a time
/// unit, or an `xsd:duration` string (`"PT20M"`): an
/// `xsd:dayTimeDuration`. Calendar values (`P1Y`, `mo`) are refused.
pub fn quantity_object(o: &Value, prop: &IrProperty, ir: &DolfinIR) -> Option<Result<RdfObject, String>> {
    let time = is_time(prop);
    let (dimension, canonical) = match &prop.quantity {
        Some(q) => (q.dimension.clone(), q.dimension_canonical.clone()),
        None if time => ("duration".to_owned(), dolfin_units::named_dimension("duration")?.canonical_string()),
        None => return None,
    };
    let day_time = |q: &dolfin_units::Quantity| {
        dolfin_units::quantity_to_day_time_duration(q)
            .map(|iso| RdfObject::TypedLiteral(iso, xsd::DAY_TIME_DURATION.to_owned()))
            .map_err(|e| format!("duration {o}: {e}"))
    };
    Some((|| {
        if let (true, Some(s)) = (time, o.as_str()) {
            let q = dolfin_units::day_time_duration_to_quantity(s).map_err(|e| format!("duration {o}: {e}"))?;
            return day_time(&q);
        }
        let shape = || {
            format!(
                "expected {}a quantity object {{\"value\": <number>, \"unit\": \"<unit IRI>\"}} of dimension {dimension} ({canonical}), got {o}",
                if time { "an xsd:dayTimeDuration string (\"PT20M\") or " } else { "" }
            )
        };
        let obj = o.as_object().filter(|obj| obj.len() == 2).ok_or_else(shape)?;
        let (Some(value), Some(unit)) = (obj.get("value"), obj.get("unit")) else { return Err(shape()) };
        let (lexical, qty) = match value {
            Value::Number(n) => (n.to_string(), n.as_f64()),
            Value::String(s) => (s.clone(), s.parse::<f64>().ok()),
            _ => (String::new(), None),
        };
        let Some(qty) = qty.filter(|v| v.is_finite()) else {
            return Err(format!("quantity value {value} is not a finite number"));
        };
        let Some(unit) = unit.as_str() else { return Err(format!("quantity unit {unit} must be an IRI string")) };
        if NamedNode::new(unit).is_err() {
            return Err(format!("quantity unit <{unit}> is not an IRI"));
        }
        let u = resolve_unit(unit, prop, ir)?;
        if u.dim.canonical_string() != canonical {
            return Err(format!(
                "quantity unit <{unit}> has dimension {}, expected {canonical} ({dimension})",
                u.dim.canonical_string()
            ));
        }
        if time {
            return day_time(&dolfin_units::Quantity {
                qty,
                scale: u.scale,
                dimensions: u.dim,
                display_unit: u.canon,
                si_name: None,
                nominal: None,
            });
        }
        Ok(RdfObject::TypedLiteral(lexical, u.iri))
    })())
}

/// Whether a JSON scalar fits a property (or list member) type: the one
/// acceptance rule of the write gate (`validate_triple`) and [`json_object`].
pub fn scalar_type_ok(o: &Value, value_type: &IrValueType) -> bool {
    match value_type {
        IrValueType::String => o.is_string(),
        // Stored as `i64`: a larger JSON integer is rejected, not truncated.
        IrValueType::Int => o.is_i64(),
        IrValueType::Float => o.is_f64() || o.is_i64(),
        IrValueType::Boolean => o.is_boolean(),
        IrValueType::Date | IrValueType::Time | IrValueType::DateTime => o
            .as_str()
            .is_some_and(|s| dolfin_ir::xsd::is_lexical(value_type.temporal_xsd().unwrap(), s)),
        // IRI as string; class membership (incl. `not T`) is not checked.
        IrValueType::Reference { .. } | IrValueType::ClassExpr { .. } => o.is_string(),
        // Checked by `quantity_object` instead.
        IrValueType::Quantity | IrValueType::Duration => o.is_object(),
        IrValueType::LangString => lang_tag_ok(o),
        // A kind newer than this build: reject rather than guess.
        IrValueType::Other => false,
    }
}

/// A plain JSON string on a `LangString` property whose union also allows
/// `xsd:string` (`has x: (rdf:langString or string)`); `allowed` is its
/// predicate-keyed union literal allow-list (splash-web `ir::union_literal_map`).
/// A bare `rdf:langString` field has no entry, so it still needs
/// `{"value", "lang"}`. Stored as an `xsd:string` literal by [`typed`].
// ponytail: the allow-list is keyed by predicate IRI, shared by same-named
// fields of concepts in one namespace (as for mixed unions): a bare field then
// accepts a plain string a sibling's union allows; SHACL still rejects it.
// Key by (concept, predicate) if that matters.
pub fn lang_union_plain_string(o: &Value, prop: &IrProperty, allowed: &[String]) -> bool {
    o.is_string() && lang_takes_plain_string(prop, allowed)
}

/// A `{"value","lang"}` object with a well-formed tag: the one tag rule of a
/// `LangString` field and of a tag-allowing `String` one.
pub fn lang_tag_ok(o: &Value) -> bool {
    lang_object(o).is_some_and(|(_, l)| valid_lang_tag(l))
}

/// A `{"value","lang"}` object on a `String` property whose served union
/// carries `rdf:langString` (Raft's `string`, recorded by
/// Agrafe's `ir::union_literals_with_shapes`). No entry (an older
/// deployment) = refused, as its SHACL would. Stored as a
/// `rdf:langString` literal by [`typed`].
pub fn string_union_lang_object(o: &Value, prop: &IrProperty, allowed: &[String]) -> bool {
    matches!(prop.value_type, IrValueType::String) && allowed.iter().any(|d| d == rdf::LANG_STRING) && lang_tag_ok(o)
}

/// The one rule for "a plain or a tagged string the served union allows beyond
/// the host's own type": [`lang_union_plain_string`] or
/// [`string_union_lang_object`]. Every acceptance site calls this.
pub fn plain_or_lang_string_ok(o: &Value, prop: &IrProperty, allowed: &[String]) -> bool {
    lang_union_plain_string(o, prop, allowed) || string_union_lang_object(o, prop, allowed)
}

/// `(rdf:langString or string)`: a `LangString` property whose served union
/// also allows `xsd:string`, so an untagged text is a plain `xsd:string`.
/// One predicate for the gate, the Formol read path and the form check.
pub fn lang_takes_plain_string(prop: &IrProperty, allowed: impl IntoIterator<Item = impl AsRef<str>>) -> bool {
    matches!(prop.value_type, IrValueType::LangString) && allowed.into_iter().any(|d| d.as_ref() == xsd::STRING)
}

/// Per predicate IRI, the served literal datatypes of its field: the members
/// of a mixed `sh:or` / `sh:xone` union (`has x: string or Person`), or a
/// plain `xsd:decimal` literal (a Turtle-source shape on a `Float` property,
/// [`stores_decimal`]). The write gate's allow-list for typed-literal objects
/// ([`union_literal_object`]). splash-web adds `rdf:langString` for a Raft
/// `string` field (the `(string or rdf:langString)` pair in its SHACL), which
/// lets it take `{"value","lang"}` ([`string_union_lang_object`]).
pub type UnionLiterals = BTreeMap<String, Vec<String>>;

/// [`UnionLiterals`] of `specs`: every forward predicate field, nested specs
/// and node-level variants included, merged across specs. A plain literal is
/// recorded only when `xsd:decimal`: a `String` host reads any non-empty
/// entry as a union, so recording `xsd:string` would widen every string field.
pub fn union_literal_map<'a>(specs: impl IntoIterator<Item = &'a crate::FormSpec>) -> UnionLiterals {
    use crate::{Field, Path, ValueKind};
    fn walk(fields: &[Field], out: &mut UnionLiterals) {
        for f in fields {
            let dts = match &f.value_kind {
                ValueKind::Nested { spec } => {
                    walk_spec(spec, out);
                    continue;
                }
                ValueKind::Literal { datatype, .. } if datatype != xsd::DECIMAL => continue,
                ValueKind::Literal { .. } | ValueKind::Union { .. } => f.literal_datatypes(),
                _ => continue,
            };
            let Path::Predicate { iri, inverse: false } = &f.path else { continue };
            merge_dts(out, iri.clone(), dts.into_iter().cloned());
        }
    }
    fn walk_spec(spec: &crate::FormSpec, out: &mut UnionLiterals) {
        walk(&spec.fields, out);
        for v in spec.variants.iter().flat_map(|vs| &vs.variants) {
            walk(&v.fields, out);
        }
    }
    let mut out = UnionLiterals::new();
    for spec in specs {
        walk_spec(spec, &mut out);
    }
    out.retain(|_, dts| !dts.is_empty());
    out
}

/// Add `dts` to the entry of `pred`, kept sorted and deduped.
pub fn merge_dts(out: &mut UnionLiterals, pred: String, dts: impl IntoIterator<Item = String>) {
    let entry = out.entry(pred).or_default();
    entry.extend(dts);
    entry.sort();
    entry.dedup();
}

/// The served literal datatypes of `predicate`; empty when none is recorded.
pub fn allowed_datatypes<'a>(m: &'a UnionLiterals, predicate: &str) -> &'a [String] {
    m.get(predicate).map_or(&[], Vec::as_slice)
}

/// A plain JSON number on `prop` is stored as `xsd:decimal`: a `Float` host
/// whose served datatypes include decimal but not double (a Turtle-source
/// `sh:datatype xsd:decimal`, no Dolfin `has` line). A union listing both
/// keeps double; Raft's own `[double, float]` never triggers it.
pub fn stores_decimal(prop: &IrProperty, allowed: &[String]) -> bool {
    matches!(prop.value_type, IrValueType::Float)
        && allowed.iter().any(|d| d == xsd::DECIMAL)
        && !allowed.iter().any(|d| d == xsd::DOUBLE)
}

/// `"lexical"^^xsd:decimal` of a JSON number, never an exponent (`i64`
/// `to_string`, `f64` Display); `None` for a non-number or a non-finite value.
// ponytail: f64 Display of |x| >= ~1.7e20 or > 18 fractional digits is a valid
// xsd lexical form beyond oxigraph's decimal (i128, 18 fractional digits);
// pinned by `float_decimal_out_of_range` and splash-web `decimal_store_round_trip`.
// Reject out-of-range values here if it bites.
fn decimal_object(v: &Value) -> Option<RdfObject> {
    let lex = match v.as_i64() {
        Some(i) => i.to_string(),
        None => v.as_f64().filter(|f| f.is_finite())?.to_string(),
    };
    Some(RdfObject::TypedLiteral(lex, xsd::DECIMAL.into()))
}

/// A [`dolfin_ir::TypedLiteralJson`] object on a union property: a
/// `ClassExpr` one (a literal member of a mixed union, `has x: string or
/// Person`), or a `String` one with served union datatypes (a literal-only
/// union, `string or int`, a source `sh:xone` of datatypes). `None` when `o`
/// is not that shape or `prop` is neither, else the typed literal or why it
/// is refused. Accepted only if `datatype` is one of `allowed` (the
/// property's served union literal datatypes) and the lexical form is valid
/// for it. A bare JSON number on a `String` host stays a type error.
/// A `Float` host whose served datatypes include `xsd:decimal` (a Turtle-source
/// `sh:datatype xsd:decimal`) takes a decimal object, and only that datatype.
pub fn union_literal_object(o: &Value, prop: &IrProperty, allowed: &[String]) -> Option<Result<RdfObject, String>> {
    let float = matches!(prop.value_type, IrValueType::Float);
    let union = match prop.value_type {
        IrValueType::ClassExpr { .. } => true,
        // A `rdf:langString`-only entry (Raft's `string`) is not a typed-literal union.
        IrValueType::String => allowed.iter().any(|d| d != rdf::LANG_STRING),
        IrValueType::Float => allowed.iter().any(|d| d == xsd::DECIMAL),
        _ => false,
    };
    if !union {
        return None;
    }
    let t = dolfin_ir::TypedLiteralJson::from_json(o)?;
    Some(if t.datatype == rdf::LANG_STRING {
        Err(LANG_DATATYPE_REFUSED.to_owned())
    } else if !allowed.contains(&t.datatype) || (float && t.datatype != xsd::DECIMAL) {
        Err(format!("datatype <{}> is not a literal member of this field", t.datatype))
    } else if !union_lexical_ok(&t.datatype, &t.value) {
        Err(format!("\"{}\" is not a valid <{}>", t.value, t.datatype))
    } else {
        Ok(RdfObject::TypedLiteral(t.value, t.datatype))
    })
}

/// `{"value", "datatype": rdf:langString}` would be a tagless `rdf:langString`
/// literal, which RDF does not allow.
const LANG_DATATYPE_REFUSED: &str = r#"rdf:langString needs {"value", "lang"}, not a datatype"#;

/// Lexical check of a union literal member, by its widget value type.
// ponytail: `dayTimeDuration` / `yearMonthDuration` go through `Duration`, so the
// check is the `xsd:duration` grammar, looser than the subtype's; SHACL tightens
// it where it runs.
fn union_lexical_ok(datatype: &str, s: &str) -> bool {
    match xsd::literal_type(datatype) {
        // `xsd:decimal` has no exponent, `INF` or `NaN` (f64's parse takes them).
        IrValueType::Float if datatype == xsd::DECIMAL => {
            !s.is_empty()
                && s.bytes().all(|b| b.is_ascii_digit() || matches!(b, b'.' | b'+' | b'-'))
                && s.parse::<f64>().is_ok()
        }
        IrValueType::Int => s.parse::<i64>().is_ok(),
        IrValueType::Float => s.parse::<f64>().is_ok_and(f64::is_finite),
        IrValueType::Boolean => matches!(s, "true" | "false" | "1" | "0"),
        vt => vt.temporal_xsd().is_none_or(|local| dolfin_ir::xsd::is_lexical(local, s)),
    }
}

/// The one conversion, lenient (input validated already): a wrong value
/// falls back to a default rather than failing. `allowed`: the union literal
/// datatypes of `prop` ([`union_literal_object`]).
// A plain number on a decimal-shape `Float` host ([`stores_decimal`]) is
// stored as `xsd:decimal`. The browser's `local_validation::to_graph` goes
// through the checked [`json_object_with`] with the spec's allow-list: a
// typed-literal object fails the check there, so that draft is not validated
// client-side at all and the server decides.
fn typed(value: &Value, prop: Option<&IrProperty>, ir: &DolfinIR, allowed: &[String]) -> RdfObject {
    if let Some(Ok(o)) = prop.and_then(|p| union_literal_object(value, p, allowed)) {
        return o;
    }
    // An interval object (validated already).
    if let Some(Ok(o)) = prop.and_then(|p| interval_object(value, p, ir)) {
        return o;
    }
    // A quantity or T¹ value (validated already).
    if let Some(Ok(o)) = prop.and_then(|p| quantity_object(value, p, ir)) {
        return o;
    }
    // A tagged value on a tag-allowing `String` host (accepted by `plain_or_lang_string_ok`).
    if let Some(p) = prop
        && string_union_lang_object(value, p, allowed)
        && let Some((v, l)) = lang_object(value)
    {
        return RdfObject::LangLiteral(v.to_owned(), l.to_owned());
    }
    match prop.map(|p| &p.value_type) {
        Some(IrValueType::Reference { .. } | IrValueType::ClassExpr { .. }) => {
            RdfObject::Iri(value.as_str().unwrap_or("").to_owned())
        }
        Some(IrValueType::Int) => RdfObject::IntLiteral(value.as_i64().unwrap_or_default()),
        Some(IrValueType::Float) if prop.is_some_and(|p| stores_decimal(p, allowed)) => {
            decimal_object(value).unwrap_or(RdfObject::FloatLiteral(0.0))
        }
        Some(IrValueType::Float) => RdfObject::FloatLiteral(value.as_f64().unwrap_or_default()),
        Some(IrValueType::Boolean) => RdfObject::BoolLiteral(value.as_bool().unwrap_or_default()),
        Some(vt @ (IrValueType::Date | IrValueType::Time | IrValueType::DateTime)) => RdfObject::TypedLiteral(
            value.as_str().unwrap_or("").to_owned(),
            format!("{}{}", xsd::NS, vt.temporal_xsd().unwrap()),
        ),
        Some(IrValueType::LangString) => match lang_object(value) {
            Some((v, l)) => RdfObject::LangLiteral(v.to_owned(), l.to_owned()),
            None => RdfObject::StringLiteral(value.as_str().unwrap_or("").to_owned()),
        },
        // A quantity / duration is handled above.
        Some(IrValueType::String | IrValueType::Quantity | IrValueType::Duration | IrValueType::Other) | None => {
            RdfObject::StringLiteral(value.as_str().unwrap_or("").to_owned())
        }
    }
}

/// The server's write path (after `validate_triple`): `prop` is the declared
/// property of the predicate, `None` if there is none. A `list of T` array is
/// built into an `rdf:List`, a string is the IRI of a list node, never a
/// literal. Keeps the old fallbacks (a wrong value becomes a default
/// literal or an empty IRI); [`json_object`] is the checked entry.
pub fn json_object_or_default(value: &Value, prop: Option<&IrProperty>, ir: &DolfinIR) -> RdfObject {
    json_object_allowing(value, prop, ir, &[])
}

/// [`json_object_or_default`] that also stores the typed-literal objects of
/// `allowed` datatypes on a union property ([`union_literal_object`]).
pub fn json_object_allowing(value: &Value, prop: Option<&IrProperty>, ir: &DolfinIR, allowed: &[String]) -> RdfObject {
    match prop {
        Some(p) if p.list => match value {
            Value::Array(members) => RdfObject::List(members.iter().map(|m| typed(m, Some(p), ir, allowed)).collect()),
            _ => RdfObject::Iri(value.as_str().unwrap_or("").to_owned()),
        },
        p => typed(value, p, ir, allowed),
    }
}

/// The RDF object of `value` for `prop`, or why the write gate would reject
/// it (wrong JSON type, bad lexical form, bad IRI, wrong quantity unit…).
pub fn json_object(value: &Value, prop: &IrProperty, ir: &DolfinIR) -> Result<RdfObject, String> {
    json_object_with(value, prop, ir, &[])
}

/// [`json_object`] typed with `prop`'s served literal datatypes
/// ([`allowed_datatypes`]): a decimal-shape number is stored as `xsd:decimal`.
pub fn json_object_with(value: &Value, prop: &IrProperty, ir: &DolfinIR, allowed: &[String]) -> Result<RdfObject, String> {
    if !plain_or_lang_string_ok(value, prop, allowed) {
        check(value, prop, ir, allowed)?;
    }
    Ok(json_object_allowing(value, Some(prop), ir, allowed))
}

fn check(value: &Value, prop: &IrProperty, ir: &DolfinIR, allowed: &[String]) -> Result<(), String> {
    if !prop.list {
        return check_scalar(value, prop, ir);
    }
    match value {
        Value::Array(members) => members
            .iter()
            .enumerate()
            .filter(|(_, m)| !plain_or_lang_string_ok(m, prop, allowed))
            .try_for_each(|(i, m)| check_scalar(m, prop, ir).map_err(|e| format!("member {i}: {e}"))),
        Value::String(iri) => NamedNode::new(iri).map(|_| ()).map_err(|e| format!("invalid list IRI <{iri}>: {e}")),
        _ => Err(format!(
            "expected a JSON array of {:?} members or the IRI of an rdf:List node, got {value}",
            prop.value_type
        )),
    }
}

fn check_scalar(m: &Value, prop: &IrProperty, ir: &DolfinIR) -> Result<(), String> {
    if let Some(r) = interval_object(m, prop, ir) {
        return r.map(|_| ());
    }
    if let Some(r) = quantity_object(m, prop, ir) {
        return r.map(|_| ());
    }
    // `quantity_object` is `None` only without an IR dimension: `scalar_type_ok`
    // would pass any object and the conversion yield `""`.
    if matches!(prop.value_type, IrValueType::Quantity | IrValueType::Duration) {
        return Err(format!("quantity property <{}> has no dimension in the IR", prop.predicate_iri));
    }
    if !scalar_type_ok(m, &prop.value_type) {
        return Err(format!("expected {:?}, got {m}", prop.value_type));
    }
    if let (true, Some(s)) = (crate::is_resource(&prop.value_type), m.as_str()) {
        scalar_term(&RdfObject::Iri(s.to_owned()))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use dolfin_ir::IrQuantity;
    use serde_json::json;

    const NS: &str = "http://ex/ns#";

    #[test]
    fn literal_datatype_maps_every_variant() {
        assert_eq!(literal_datatype(&RdfObject::StringLiteral("a".into())), Some(xsd::STRING));
        assert_eq!(literal_datatype(&RdfObject::IntLiteral(1)), Some(xsd::INTEGER));
        assert_eq!(literal_datatype(&RdfObject::FloatLiteral(1.5)), Some(xsd::DOUBLE));
        assert_eq!(literal_datatype(&RdfObject::BoolLiteral(true)), Some(xsd::BOOLEAN));
        let date = format!("{}date", xsd::NS);
        assert_eq!(literal_datatype(&RdfObject::TypedLiteral("2024-01-02".into(), date.clone())), Some(date.as_str()));
        assert_eq!(literal_datatype(&RdfObject::TypedLiteral("chat".into(), rdf::LANG_STRING.into())), None);
        assert_eq!(literal_datatype(&RdfObject::Iri("http://ex.org/x".into())), None);
        assert_eq!(literal_datatype(&RdfObject::List(vec![])), None);
    }

    #[test]
    fn lang_string_gate_and_term() {
        let p = prop(IrValueType::LangString);
        assert!(scalar_type_ok(&json!({"value": "x", "lang": "fr-CA"}), &p.value_type));
        for bad in [json!("x"), json!({"value": "x"}), json!({"value": "x", "lang": "f r"}), json!({"value": "x", "lang": "fr", "extra": 1})] {
            assert!(!scalar_type_ok(&bad, &p.value_type), "{bad}");
            assert!(json_object(&bad, &p, &ir()).is_err(), "{bad}");
        }
        let o = json_object(&lang_json("Salut", "FR-ca"), &p, &ir()).unwrap();
        assert_eq!(o, RdfObject::LangLiteral("Salut".into(), "FR-ca".into()));
        assert_eq!(literal_datatype(&o), None);
        let Term::Literal(l) = scalar_term(&o).unwrap() else { panic!() };
        assert_eq!((l.value(), l.language()), ("Salut", Some("fr-ca")));
        let list = IrProperty { list: true, ..prop(IrValueType::LangString) };
        let o = json_object(&json!([{"value": "a", "lang": "fr"}, {"value": "b", "lang": "en"}]), &list, &ir()).unwrap();
        assert!(matches!(o, RdfObject::List(ref m) if m.len() == 2), "{o:?}");
    }

    /// `(rdf:langString or string)`: a plain string passes only with
    /// `xsd:string` served for the predicate (a bare field has none).
    #[test]
    fn lang_union_plain_string_cases() {
        let p = prop(IrValueType::LangString);
        let allowed = vec![xsd::STRING.to_string(), rdf::LANG_STRING.to_string()];
        assert!(lang_union_plain_string(&json!("hello"), &p, &allowed));
        assert!(!lang_union_plain_string(&json!("hello"), &p, &[]));
        assert!(!lang_union_plain_string(&json!("hello"), &p, &[rdf::LANG_STRING.to_string()]));
        assert!(!lang_union_plain_string(&json!(3), &p, &allowed));
        assert!(!lang_union_plain_string(&json!({"value": "a", "lang": "fr"}), &p, &allowed));
        assert!(!lang_union_plain_string(&json!("hello"), &prop(IrValueType::String), &allowed));
        // Stored as an xsd:string literal.
        assert_eq!(json_object_allowing(&json!("hello"), Some(&p), &ir(), &allowed), RdfObject::StringLiteral("hello".into()));
        // lang_takes_plain_string is the shared predicate
        assert!(lang_takes_plain_string(&p, &allowed));
        assert!(!lang_takes_plain_string(&p, &[rdf::LANG_STRING.to_string()]));
        assert!(!lang_takes_plain_string(&prop(IrValueType::String), &allowed));
        // json_object_with accepts the plain string only when allowed
        assert_eq!(json_object_with(&json!("hello"), &p, &ir(), &allowed), Ok(RdfObject::StringLiteral("hello".into())));
        assert!(json_object_with(&json!("hello"), &p, &ir(), &[]).is_err());
    }

    /// Raft's `string`: `{"value","lang"}` passes only with
    /// `rdf:langString` served for the predicate, and only on a `String` host.
    #[test]
    fn string_union_lang_object_cases() {
        let allowed = vec![xsd::STRING.to_string(), rdf::LANG_STRING.to_string()];
        let fr = json!({"value": "a", "lang": "fr"});
        let s = prop(IrValueType::String);
        assert!(string_union_lang_object(&fr, &s, &allowed));
        assert!(plain_or_lang_string_ok(&fr, &s, &allowed));
        assert!(plain_or_lang_string_ok(&json!("a"), &prop(IrValueType::LangString), &[xsd::STRING.to_string()]));
        assert!(!string_union_lang_object(&json!({"value": "a"}), &s, &allowed));
        assert!(!string_union_lang_object(&json!({"value": "a", "lang": "not a tag!"}), &s, &allowed));
        assert!(!string_union_lang_object(&fr, &s, &[]));
        assert!(!string_union_lang_object(&fr, &s, &[xsd::STRING.to_string()]));
        for vt in [IrValueType::LangString, IrValueType::Int, IrValueType::ClassExpr { expr: dolfin_ir::ClassExpr::Or { members: vec![] } }] {
            assert!(!string_union_lang_object(&fr, &prop(vt), &allowed));
        }
        assert!(!plain_or_lang_string_ok(&fr, &s, &[]));
        assert_eq!(json_object_allowing(&fr, Some(&s), &ir(), &allowed), RdfObject::LangLiteral("a".into(), "fr".into()));
        assert_eq!(json_object_with(&fr, &s, &ir(), &allowed), Ok(RdfObject::LangLiteral("a".into(), "fr".into())));
        assert!(json_object_with(&fr, &s, &ir(), &[]).is_err());
    }

    /// `{"value", "datatype": rdf:langString}` is refused on every union host,
    /// and a `rdf:langString`-only entry is no typed-literal union.
    #[test]
    fn lang_datatype_object_refused() {
        let only_lang = vec![rdf::LANG_STRING.to_string()];
        let bad = json!({"value": "a", "datatype": rdf::LANG_STRING});
        let s = prop(IrValueType::String);
        assert!(matches!(union_literal_object(&bad, &s, &[xsd::STRING.to_string(), rdf::LANG_STRING.to_string(), xsd::INTEGER.to_string()]), Some(Err(_))));
        assert_eq!(union_literal_object(&bad, &s, &only_lang), None);
        let int = typed_json("5", xsd::INTEGER);
        assert_eq!(union_literal_object(&int, &s, &only_lang), union_literal_object(&int, &s, &[]));
        let cx = prop(IrValueType::ClassExpr { expr: dolfin_ir::ClassExpr::Or { members: vec![] } });
        assert!(matches!(union_literal_object(&bad, &cx, &only_lang), Some(Err(_))));
    }

    /// A tagged member of a `list of string` passes the checked entry as the gate does.
    #[test]
    fn tagged_list_member_passes_json_object_with() {
        let allowed = vec![xsd::STRING.to_string(), rdf::LANG_STRING.to_string()];
        let l = IrProperty { list: true, ..prop(IrValueType::String) };
        let v = json!([{"value": "a", "lang": "fr"}, "x"]);
        assert_eq!(
            json_object_with(&v, &l, &ir(), &allowed),
            Ok(RdfObject::List(vec![RdfObject::LangLiteral("a".into(), "fr".into()), RdfObject::StringLiteral("x".into())]))
        );
        assert!(json_object_with(&v, &l, &ir(), &[]).is_err());
    }

    #[test]
    fn merge_dts_sorted_dedup() {
        let mut m = UnionLiterals::new();
        merge_dts(&mut m, "p".into(), [rdf::LANG_STRING.to_string(), xsd::STRING.to_string()]);
        merge_dts(&mut m, "p".into(), [xsd::STRING.to_string()]);
        let mut want = vec![rdf::LANG_STRING.to_string(), xsd::STRING.to_string()];
        want.sort();
        assert_eq!(m["p"], want);
    }

    #[test]
    fn union_lexical_ok_cases() {
        use crate::xsd::*;
        assert!(union_lexical_ok(INTEGER, "12") && !union_lexical_ok(INTEGER, "abc"));
        assert!(!union_lexical_ok(DOUBLE, "NaN") && !union_lexical_ok(DOUBLE, "inf") && union_lexical_ok(DOUBLE, "1.5"));
        assert!(union_lexical_ok(BOOLEAN, "true") && !union_lexical_ok(BOOLEAN, "yes"));
        assert!(!union_lexical_ok(&format!("{}date", crate::xsd::NS), "nope") && union_lexical_ok(&format!("{}date", crate::xsd::NS), "2024-01-02"));
        assert!(union_lexical_ok(DAY_TIME_DURATION, "PT1H") && !union_lexical_ok(DAY_TIME_DURATION, "1h"));
        assert!(union_lexical_ok("http://ex.org/unknown", "anything"));
        for ok in ["12.5", "-3", ".5", "+7"] {
            assert!(union_lexical_ok(DECIMAL, ok), "{ok}");
        }
        for bad in ["1e3", "NaN", "inf", "", "1E3"] {
            assert!(!union_lexical_ok(DECIMAL, bad), "{bad}");
        }
    }

    fn typed_json(v: &str, d: &str) -> Value {
        dolfin_ir::TypedLiteralJson { value: v.into(), datatype: d.into() }.to_json()
    }
    fn dec(lex: &str) -> RdfObject {
        RdfObject::TypedLiteral(lex.into(), xsd::DECIMAL.into())
    }

    /// A Float host with a served `xsd:decimal` (Turtle-source shape) stores
    /// numbers as decimal; without it, or with double served, a double.
    #[test]
    fn float_decimal_host_stores_decimal() {
        let p = prop(IrValueType::Float);
        let d = vec![xsd::DECIMAL.to_string()];
        assert_eq!(json_object_allowing(&json!(12.5), Some(&p), &ir(), &d), dec("12.5"));
        assert_eq!(json_object_allowing(&json!(3), Some(&p), &ir(), &d), dec("3"));
        assert_eq!(json_object_allowing(&json!(1e15), Some(&p), &ir(), &d), dec("1000000000000000"));
        for a in [vec![], vec![xsd::DOUBLE.to_string()], vec![xsd::DECIMAL.to_string(), xsd::DOUBLE.to_string()]] {
            assert_eq!(json_object_allowing(&json!(12.5), Some(&p), &ir(), &a), RdfObject::FloatLiteral(12.5), "{a:?}");
        }
        let typed = typed_json("12.5", xsd::DECIMAL);
        assert_eq!(union_literal_object(&typed, &p, &d), Some(Ok(dec("12.5"))));
        for bad in ["1e3", "NaN", "inf"] {
            assert!(matches!(union_literal_object(&typed_json(bad, xsd::DECIMAL), &p, &d), Some(Err(_))), "{bad}");
        }
        // Raft's own float union and an empty list stay untouched.
        assert!(union_literal_object(&typed, &p, &[]).is_none());
        assert!(union_literal_object(&typed, &p, &[xsd::DOUBLE.to_string(), xsd::FLOAT.to_string()]).is_none());
        let d2 = vec![xsd::DECIMAL.to_string(), xsd::DOUBLE.to_string()];
        assert!(matches!(union_literal_object(&typed_json("1.5", xsd::DOUBLE), &p, &d2), Some(Err(_))));
        assert!(matches!(union_literal_object(&typed_json("1.5", xsd::DOUBLE), &p, &d), Some(Err(_))));
        let lp = IrProperty { list: true, ..prop(IrValueType::Float) };
        assert_eq!(json_object_allowing(&json!([1.5, 2]), Some(&lp), &ir(), &d), RdfObject::List(vec![dec("1.5"), dec("2")]));
        assert_eq!(json_object_with(&json!(12.5), &p, &ir(), &d), Ok(dec("12.5")));
        assert_eq!(json_object(&json!(12.5), &p, &ir()), Ok(RdfObject::FloatLiteral(12.5)));
    }

    /// Beyond oxigraph's decimal (i128, 18 fractional digits) the lexical form
    /// is still exponent-free; see `decimal_object`'s ponytail.
    #[test]
    fn float_decimal_out_of_range() {
        let p = prop(IrValueType::Float);
        let d = vec![xsd::DECIMAL.to_string()];
        for v in [json!(1e21), json!(1e-19)] {
            match json_object_allowing(&v, Some(&p), &ir(), &d) {
                RdfObject::TypedLiteral(lex, _) => assert!(!lex.contains(['e', 'E']), "{lex}"),
                o => panic!("{o:?}"),
            }
        }
    }

    #[test]
    fn allowed_datatypes_lookup() {
        let m = UnionLiterals::from([("http://x/q".to_string(), vec![xsd::DECIMAL.to_string()])]);
        assert!(allowed_datatypes(&m, "http://x/p").is_empty());
        assert_eq!(allowed_datatypes(&m, "http://x/q"), [xsd::DECIMAL.to_string()]);
    }

    fn field(iri: &str, kind: crate::ValueKind) -> crate::Field {
        crate::Field {
            id: iri.into(),
            path: crate::Path::Predicate { iri: iri.into(), inverse: false },
            value_kind: kind,
            ..Default::default()
        }
    }
    fn lit(dt: &str) -> crate::ValueKind {
        crate::ValueKind::Literal { datatype: dt.into(), units: vec![] }
    }

    #[test]
    fn field_literal_datatypes() {
        use crate::ValueKind;
        assert_eq!(field("http://x/a", lit(xsd::DECIMAL)).literal_datatypes(), [xsd::DECIMAL]);
        let u = ValueKind::union(vec![lit(xsd::STRING), ValueKind::Reference { class: "http://x/C".into() }]);
        assert_eq!(field("http://x/a", u).literal_datatypes(), [xsd::STRING]);
        let n = ValueKind::Nested { spec: Box::default() };
        assert!(field("http://x/a", n).literal_datatypes().is_empty());
    }

    #[test]
    fn union_literal_map_records_plain_decimal_only() {
        use crate::{FormSpec, ValueKind, Variant, VariantMode, VariantSet};
        let nested = FormSpec { fields: vec![field("http://x/n", lit(xsd::DECIMAL))], ..Default::default() };
        let spec = FormSpec {
            fields: vec![
                field("http://x/dec", lit(xsd::DECIMAL)),
                field("http://x/str", lit(xsd::STRING)),
                field("http://x/dbl", lit(xsd::DOUBLE)),
                field("http://x/nest", ValueKind::Nested { spec: Box::new(nested) }),
            ],
            variants: Some(VariantSet {
                mode: VariantMode::Xone,
                variants: vec![Variant { fields: vec![field("http://x/v", lit(xsd::DECIMAL))], ..Default::default() }],
            }),
            ..Default::default()
        };
        let m = union_literal_map(std::iter::once(&spec));
        let want = vec![xsd::DECIMAL.to_string()];
        assert_eq!(m, UnionLiterals::from([("http://x/dec".into(), want.clone()), ("http://x/n".into(), want.clone()), ("http://x/v".into(), want)]));
    }
    const KG: &str = "http://qudt.org/vocab/unit/KiloGM";
    const M: &str = "http://qudt.org/vocab/unit/M";

    fn ir() -> DolfinIR {
        DolfinIR { base_iri: NS.into(), concepts: vec![], inverses: vec![] }
    }
    fn prop(vt: IrValueType) -> IrProperty {
        IrProperty {
            name: "p".into(),
            predicate_iri: format!("{NS}p"),
            value_type: vt,
            required: false,
            min_count: 0,
            max_count: None,
            list: false,
            quantity: None,
        }
    }
    fn mass() -> IrProperty {
        let mut p = prop(IrValueType::Quantity);
        let dim = resolve_unit(KG, &p, &ir()).unwrap().dim.canonical_string();
        p.quantity = Some(IrQuantity {
            dimension: "Mass".into(),
            dimension_canonical: dim,
            units: vec![],
            unit_ns: String::new(),
        });
        p
    }
    fn reference() -> IrProperty {
        prop(IrValueType::Reference { concept_iri: format!("{NS}C") })
    }

    #[test]
    fn iri_shaped_string_is_a_literal() {
        let o = json_object(&json!("http://ex/a"), &prop(IrValueType::String), &ir()).unwrap();
        assert_eq!(o, RdfObject::StringLiteral("http://ex/a".into()));
    }
    #[test]
    fn reference_is_named_node() {
        let o = json_object(&json!("http://ex/a"), &reference(), &ir()).unwrap();
        assert_eq!(o, RdfObject::Iri("http://ex/a".into()));
        assert!(matches!(scalar_term(&o).unwrap(), Term::NamedNode(_)));
    }
    #[test]
    fn reference_bad_iri_errs() {
        assert!(json_object(&json!("not an iri"), &reference(), &ir()).is_err());
    }
    #[test]
    fn int_typed() {
        let o = json_object(&json!(42), &prop(IrValueType::Int), &ir()).unwrap();
        assert_eq!(o, RdfObject::IntLiteral(42));
        match scalar_term(&o).unwrap() {
            Term::Literal(l) => {
                assert_eq!(l.value(), "42");
                assert_eq!(l.datatype().as_str(), xsd::INTEGER);
            }
            t => panic!("{t:?}"),
        }
    }
    #[test]
    fn int_from_string_errs() {
        assert!(json_object(&json!("42"), &prop(IrValueType::Int), &ir()).is_err());
    }
    #[test]
    fn date_typed() {
        let o = json_object(&json!("2026-11-30"), &prop(IrValueType::Date), &ir()).unwrap();
        assert_eq!(o, RdfObject::TypedLiteral("2026-11-30".into(), format!("{}date", xsd::NS)));
    }
    #[test]
    fn bad_date_errs() {
        assert!(json_object(&json!("30/11/2026"), &prop(IrValueType::Date), &ir()).is_err());
    }
    #[test]
    fn quantity_typed() {
        let o = json_object(&json!({"value": "2", "unit": KG}), &mass(), &ir()).unwrap();
        assert_eq!(o, RdfObject::TypedLiteral("2".into(), KG.into()));
    }
    #[test]
    fn wrong_dimension_errs() {
        let e = json_object(&json!({"value": "2", "unit": M}), &mass(), &ir()).unwrap_err();
        assert!(e.contains("has dimension"), "{e}");
    }
    #[test]
    fn quantity_without_ir_dimension_errs() {
        let e = json_object(&json!({"value": "2", "unit": KG}), &prop(IrValueType::Quantity), &ir()).unwrap_err();
        assert!(e.contains("no dimension"), "{e}");
    }
    #[test]
    fn duration_string() {
        let o = json_object(&json!("PT20M"), &prop(IrValueType::Duration), &ir()).unwrap();
        assert_eq!(o, RdfObject::TypedLiteral("PT20M".into(), xsd::DAY_TIME_DURATION.into()));
    }
    #[test]
    fn list_of_int_is_rdf_list() {
        let mut p = prop(IrValueType::Int);
        p.list = true;
        assert_eq!(
            json_object(&json!([1, 2]), &p, &ir()).unwrap(),
            RdfObject::List(vec![RdfObject::IntLiteral(1), RdfObject::IntLiteral(2)])
        );
    }
    #[test]
    fn list_member_errs() {
        let mut p = prop(IrValueType::Int);
        p.list = true;
        let e = json_object(&json!([1, "x"]), &p, &ir()).unwrap_err();
        assert!(e.starts_with("member 1: "), "{e}");
    }
    #[test]
    fn list_iri_ok_nonstring_errs() {
        let mut p = prop(IrValueType::Int);
        p.list = true;
        assert_eq!(json_object(&json!("http://ex/l"), &p, &ir()).unwrap(), RdfObject::Iri("http://ex/l".into()));
        assert!(json_object(&json!(5), &p, &ir()).is_err());
    }
    #[test]
    fn unconvertible_errs() {
        assert!(json_object(&json!({}), &prop(IrValueType::Boolean), &ir()).is_err());
    }
    #[test]
    fn other_kind_errs_strict_literal_lenient() {
        let p = prop(IrValueType::Other);
        assert!(json_object(&json!("x"), &p, &ir()).is_err());
        assert_eq!(json_object_or_default(&json!("x"), Some(&p), &ir()), RdfObject::StringLiteral("x".into()));
    }
    #[test]
    fn scalar_type_ok_matches_gate() {
        assert!(!scalar_type_ok(&json!(1.5), &IrValueType::Int));
        assert!(!scalar_type_ok(&json!("1"), &IrValueType::Int));
        assert!(scalar_type_ok(&json!(1), &IrValueType::Float));
        assert!(scalar_type_ok(&json!(true), &IrValueType::Boolean));
        assert!(!scalar_type_ok(&json!("x"), &IrValueType::Other));
        assert!(scalar_type_ok(&json!("x"), &IrValueType::String));
        assert!(scalar_type_ok(&json!({}), &IrValueType::Quantity));
    }
    /// Concept `A` with `plain: string` and `iv: string` edited with the
    /// interval widget.
    fn interval_ir() -> (DolfinIR, IrProperty, IrProperty) {
        use dolfin_ir::{IrConcept, IrFormField, IrFormLayout, IrFormWidget};
        let named = |n: &str| IrProperty { name: n.into(), predicate_iri: format!("{NS}{n}"), ..prop(IrValueType::String) };
        let (plain, iv) = (named("plain"), named("iv"));
        let field = |n: &str, widget| IrFormField { property: n.into(), widget, ..Default::default() };
        let c = IrConcept {
            name: "A".into(),
            iri: format!("{NS}A"),
            properties: vec![plain.clone(), iv.clone()],
            form: IrFormLayout { fields: vec![field("plain", IrFormWidget::Text), field("iv", IrFormWidget::Interval)], ..Default::default() },
            ..Default::default()
        };
        (DolfinIR { concepts: vec![c], ..ir() }, plain, iv)
    }

    #[test]
    fn interval_object_gated_by_widget() {
        let (ir, plain, iv) = interval_ir();
        let o = interval_json("2026-03-10", "2026-03-20");
        assert!(interval_object(&o, &plain, &ir).is_none());
        assert!(json_object(&o, &plain, &ir).is_err(), "a plain string field keeps refusing objects");
        let date = format!("{}date", xsd::NS);
        assert_eq!(
            interval_object(&o, &iv, &ir).unwrap().unwrap(),
            RdfObject::Interval { start: Some(("2026-03-10".into(), date.clone())), end: Some(("2026-03-20".into(), date)) }
        );
        let list = IrProperty { list: true, ..iv };
        assert!(interval_object(&o, &list, &ir).is_none(), "never a list member");
    }

    #[test]
    fn interval_object_halves() {
        let (ir, _, iv) = interval_ir();
        let date = format!("{}date", xsd::NS);
        let ok = |o: Value| json_object(&o, &iv, &ir).unwrap();
        assert_eq!(ok(interval_json("2026-03-10", "")), RdfObject::Interval { start: Some(("2026-03-10".into(), date.clone())), end: None });
        assert_eq!(ok(interval_json("", "2026-03-20")), RdfObject::Interval { start: None, end: Some(("2026-03-20".into(), date)) });
        assert_eq!(
            ok(interval_json("2026-03-10T10:00:00", "")),
            RdfObject::Interval { start: Some(("2026-03-10T10:00:00".into(), format!("{}dateTime", xsd::NS))), end: None }
        );
        for bad in [interval_json("2026-13-40", ""), json!({"foo": "x"}), json!({}), json!({"start": 3}), json!({"start": ""})] {
            assert!(json_object(&bad, &iv, &ir).is_err(), "{bad}");
        }
        // Old data: a plain string still stores as a string literal.
        assert_eq!(ok(json!("x")), RdfObject::StringLiteral("x".into()));
        let Err(e) = scalar_term(&ok(interval_json("2026-03-10", ""))) else { panic!() };
        assert!(e.contains("interval"), "{e}");
    }

    #[test]
    fn interval_from_halves_strict() {
        use crate::time;
        let d = format!("{}date", xsd::NS);
        let lit = |l: &str, dt: &str| vec![(l.to_owned(), dt.to_owned())];
        let only = |p0: &'static str, v: Vec<(String, String)>| move |p: &str| if p == p0 { v.clone() } else { vec![] };
        let mut two = lit("2026-01-01", &d);
        two.extend(lit("2026-01-02", &d));
        assert!(interval_from_halves(only(time::HAS_BEGINNING, two)).is_none());
        assert!(interval_from_halves(only(time::HAS_BEGINNING, lit("2026-01-01", xsd::STRING))).is_none());
        assert_eq!(interval_from_halves(only(time::HAS_BEGINNING, lit("2026-01-01", &d))), Some(("2026-01-01".into(), "".into())));
        assert_eq!(interval_from_halves(only(time::HAS_END, lit("2026-01-02", &d))), Some(("".into(), "2026-01-02".into())));
        assert!(interval_from_halves(|_| vec![]).is_none());
    }

    #[test]
    fn lenient_keeps_server_fallbacks() {
        assert_eq!(
            json_object_or_default(&json!({"value": "2", "unit": M}), Some(&mass()), &ir()),
            RdfObject::StringLiteral(String::new())
        );
        assert_eq!(json_object_or_default(&json!("x"), Some(&prop(IrValueType::Int)), &ir()), RdfObject::IntLiteral(0));
    }

    #[test]
    fn union_literal_on_string_host() {
        let p = prop(IrValueType::String);
        let allowed = vec![xsd::INTEGER.to_string(), xsd::STRING.to_string()];
        let typed = |v: &str, dt: &str| dolfin_ir::TypedLiteralJson { value: v.into(), datatype: dt.into() }.to_json();
        assert_eq!(
            union_literal_object(&typed("5", xsd::INTEGER), &p, &allowed),
            Some(Ok(RdfObject::TypedLiteral("5".into(), xsd::INTEGER.into())))
        );
        assert_eq!(union_literal_object(&json!("red"), &p, &allowed), None, "a plain string is no union object");
        assert_eq!(
            json_object_allowing(&json!("red"), Some(&p), &ir(), &allowed),
            RdfObject::StringLiteral("red".into())
        );
        let bad = union_literal_object(&typed("true", xsd::BOOLEAN), &p, &allowed).unwrap().unwrap_err();
        assert!(bad.contains("is not a literal member"), "{bad}");
        // A bare JSON number is no typed-literal object; the gate's scalar check refuses it.
        assert_eq!(union_literal_object(&json!(5), &p, &allowed), None);
        assert!(!scalar_type_ok(&json!(5), &p.value_type));
        // No served union datatypes: an ordinary String property is unchanged.
        assert_eq!(union_literal_object(&typed("5", xsd::INTEGER), &p, &[]), None);
    }
}
