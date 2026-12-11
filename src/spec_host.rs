//! Host IR properties for spec fields the IR has no property for: the one
//! `ValueKind` → value type / editor table, [`field_host`] (shared by Formol's
//! `variant_host`) and [`add_spec_properties`] (Agrafe deploy: a
//! Turtle source shape's path with no Dolfin `has` becomes an IR property, so
//! Formol's `ShapeView` and the `/triples` gate know it).

use dolfin_ir::{ClassExpr, DolfinIR, IrConcept, IrFormField, IrFormWidget, IrProperty, IrValueType};

use crate::xsd::{datatype_of, literal_type};
use crate::{
    Field, FormSpec, Path, ValueKind, dash, local_name, pick_label, property_path, rdf, widget_from_iri, widget_iri,
};

/// Name for a spec field whose IRI has no usable local name.
const FALLBACK_FIELD_NAME: &str = "field";
/// First numeric suffix of a clashing property name: `code`, `code_2`, `code_3`.
const NAME_SUFFIX_START: u32 = 2;

/// The plain widget of a literal value type.
pub fn type_widget(t: &IrValueType) -> IrFormWidget {
    use IrFormWidget as W;
    match t {
        IrValueType::Int | IrValueType::Float => W::Number,
        IrValueType::Boolean => W::Checkbox,
        IrValueType::Date => W::Date,
        IrValueType::Time => W::Time,
        IrValueType::DateTime => W::DateTime,
        IrValueType::Duration => W::Duration,
        _ => W::Text,
    }
}

/// The first datatype of each distinct widget value type among the literal
/// kinds: `double` / `float`, or the duration family, count once.
pub fn distinct_literal_types(kinds: &[ValueKind]) -> Vec<&str> {
    let mut seen: Vec<String> = Vec::new();
    let mut out = Vec::new();
    for k in kinds {
        if let ValueKind::Literal { datatype, .. } = k {
            let key = datatype_of(&literal_type(datatype));
            if !seen.contains(&key) {
                seen.push(key);
                out.push(datatype.as_str());
            }
        }
    }
    out
}

/// The one datatype a union of literals of a single widget type renders as
/// (`double or float`); `None` for any other union.
pub fn collapsed_literal(kinds: &[ValueKind]) -> Option<&str> {
    match distinct_literal_types(kinds)[..] {
        [dt] if kinds.iter().all(|k| matches!(k, ValueKind::Literal { .. })) => Some(dt),
        _ => None,
    }
}

/// Editor IRI of a value shape with no `dash:editor` hint.
pub fn default_editor_iri(vk: &ValueKind) -> &'static str {
    match vk {
        ValueKind::Literal { datatype, .. } if datatype == rdf::LANG_STRING => dash::TEXT_FIELD_WITH_LANG_EDITOR,
        ValueKind::Literal { datatype, .. } => widget_iri(type_widget(&literal_type(datatype))),
        ValueKind::Enum { .. } => dash::ENUM_SELECT_EDITOR,
        ValueKind::Reference { .. } => dash::INSTANCES_SELECT_EDITOR,
        ValueKind::Union { .. } if vk.reference_classes().is_some() => dash::INSTANCES_SELECT_EDITOR,
        ValueKind::Union { kinds, .. } => match collapsed_literal(kinds) {
            Some(dt) => widget_iri(type_widget(&literal_type(dt))),
            None => dash::TEXT_FIELD_EDITOR,
        },
        _ => dash::TEXT_FIELD_EDITOR,
    }
}

/// The Edit-mode editor IRI of a field: its `dash:editor` hint verbatim, else
/// [`default_editor_iri`]. The one widget rule of a spec field with no host
/// form field (Formol's `spec_widget`, [`add_spec_properties`]).
pub fn edit_editor_iri(field: &Field) -> &str {
    field.widget.as_deref().unwrap_or_else(|| default_editor_iri(&field.value_kind))
}

/// The host value type of a value kind, `None` when the IR cannot host it:
/// a literal is its datatype's type; a reference or a union of references
/// needs every class `is_known`; a union of literals is its collapsed type,
/// else text (`string or int`); `Unspecified` is text. A mixed union
/// (literal + class: a text host would refuse the IRIs), an enum (its concept
/// would live in a scratch IR only) and a nested node have none.
pub fn kind_value_type(kind: &ValueKind, is_known: impl Fn(&str) -> bool) -> Option<IrValueType> {
    match kind {
        ValueKind::Literal { datatype, .. } => Some(literal_type(datatype)),
        ValueKind::Reference { class } => {
            is_known(class).then(|| IrValueType::Reference { concept_iri: class.clone() })
        }
        ValueKind::Union { kinds, .. } => match kind.reference_classes() {
            Some(classes) => classes.iter().all(|c| is_known(c)).then(|| IrValueType::ClassExpr {
                expr: ClassExpr::Or {
                    members: classes.into_iter().map(|c| ClassExpr::Class { concept_iri: c.into() }).collect(),
                },
            }),
            None if kinds.iter().all(|k| matches!(k, ValueKind::Literal { .. })) => {
                Some(collapsed_literal(kinds).map_or(IrValueType::String, literal_type))
            }
            None => None,
        },
        ValueKind::Unspecified => Some(IrValueType::String),
        ValueKind::Enum { .. } | ValueKind::Nested { .. } => None,
    }
}

/// The host property + form field of a forward single-predicate field, typed
/// by [`kind_value_type`]; `None` for any other path or an unhostable kind.
/// Named by the path key (the predicate IRI): a caller may rename both halves,
/// since a spec field binds by predicate ([`crate::host_property`]), not name.
pub fn field_host(
    field: &Field,
    lang: &str,
    widget: IrFormWidget,
    is_known: impl Fn(&str) -> bool,
) -> Option<(IrProperty, IrFormField)> {
    let Path::Predicate { iri, inverse: false } = &field.path else { return None };
    let value_type = kind_value_type(&field.value_kind, is_known)?;
    let name = field.key();
    let prop = IrProperty {
        name: name.clone(),
        predicate_iri: iri.clone(),
        value_type,
        required: field.min_count >= 1,
        min_count: field.min_count,
        max_count: field.max_count,
        list: false,
        quantity: None,
    };
    let form = IrFormField {
        property: name,
        label: pick_label(&field.label, lang).to_string(),
        widget,
        help: crate::field_help(field, lang, None),
        ..Default::default()
    };
    Some((prop, form))
}

/// [`field_host`] for a node-level variant field (`FormSpec.variants[*].fields`):
/// the property is never required (`required = false`, `min_count = 0`), so the
/// IR-side required check never flags a field of a variant that is not chosen.
/// `Unspecified` is refused (conservative: an untyped path of one branch would
/// admit any literal); `Enum` and `Nested` are already unhostable in
/// [`kind_value_type`]. Shared by [`add_variant_properties`] and Formol's `variant_host`.
pub fn variant_field_host(
    field: &Field,
    lang: &str,
    widget: IrFormWidget,
    is_known: impl Fn(&str) -> bool,
) -> Option<(IrProperty, IrFormField)> {
    if matches!(field.value_kind, ValueKind::Unspecified) {
        return None;
    }
    let (mut prop, form) = field_host(field, lang, widget, is_known)?;
    prop.required = false;
    prop.min_count = 0;
    Some((prop, form))
}

/// [`field_host`] or [`variant_field_host`], as [`host_spec_field`] takes it.
type HostFn = fn(&Field, &str, IrFormWidget, &dyn Fn(&str) -> bool) -> Option<(IrProperty, IrFormField)>;

/// Adds an `IrProperty` + `IrFormField` for every common spec field whose
/// forward predicate the IR lacks (a Turtle source shape's path with no Dolfin
/// `has`), on the field's `origin_class` when it names a concept, else on the
/// spec's `target_class`. Skipped: concepts with `one of` variants, quantity
/// literals (no `IrQuantity` to give them), unhostable kinds
/// ([`kind_value_type`]), and a predicate the concept, an ancestor or a
/// descendant already has (a Dolfin-declared field is never duplicated or
/// overridden). The property is named by the IRI's local name, made unique
/// over the concept's hierarchy (`_2`, `_3`…). Node-level variant fields: see
/// [`add_variant_properties`] (read time only). Idempotent; Agrafe runs it at
/// deploy, before [`crate::apply_spec_defaults`].
// ponytail: a name clash with another root's property in a multi-type flatten is left unhandled.
pub fn add_spec_properties<'a>(ir: &mut DolfinIR, specs: impl IntoIterator<Item = &'a FormSpec>) {
    for spec in specs {
        for f in &spec.fields {
            host_spec_field(ir, spec, f, |f, l, w, k| field_host(f, l, w, k));
        }
    }
}

/// [`add_spec_properties`] for the fields of node-level `sh:or`/`sh:xone`
/// variants (`spec.variants[*].variants[*].fields`), hosted by
/// [`variant_field_host`]: optional, one property per predicate (a path shared
/// by several variants is added once), never overriding a Dolfin field.
/// Agrafe derives these at READ time for the write gate and the public submit
/// (`IrCache::get_or_load_gate_ir`); they are never stored in `compiled_ir`,
/// so the dolfin-ir body, docs, SPARQL describe and `/form-specs` never see
/// them. Idempotent.
pub fn add_variant_properties<'a>(ir: &mut DolfinIR, specs: impl IntoIterator<Item = &'a FormSpec>) {
    for spec in specs {
        for f in spec.variants.iter().flat_map(|v| &v.variants).flat_map(|v| &v.fields) {
            host_spec_field(ir, spec, f, |f, l, w, k| variant_field_host(f, l, w, k));
        }
    }
}

/// One field of [`add_spec_properties`] / [`add_variant_properties`], hosted by
/// `host`. The family and its properties are re-read from `ir` on every call,
/// so a predicate hosted by an earlier field (or variant) is never added twice.
fn host_spec_field(ir: &mut DolfinIR, spec: &FormSpec, f: &Field, host: HostFn) {
    if matches!(&f.value_kind, ValueKind::Literal { units, .. } if !units.is_empty()) {
        return;
    }
    let Path::Predicate { iri, inverse: false } = &f.path else { return };
    let has = |c: &str| ir.concepts.iter().any(|x| x.iri == c);
    let owner = f.origin_class.as_deref().filter(|c| has(c)).unwrap_or(&spec.target_class).to_string();
    let Some(oc) = ir.concepts.iter().find(|c| c.iri == owner) else { return };
    if !oc.variants.is_empty() {
        return;
    }
    let widget = widget_from_iri(edit_editor_iri(f)).unwrap_or(IrFormWidget::Text);
    let Some((mut prop, mut form)) = host(f, "", widget, &has) else { return };
    let target = ir.concepts.iter().find(|c| c.iri == spec.target_class);
    let ends = || [Some(oc), target].into_iter().flatten();
    let hosts = |cs: &[&IrConcept]| {
        cs.iter().flat_map(|c| &c.properties).any(|p| property_path(p) == (iri.as_str(), false))
    };
    // Concepts and ancestors first: most fields are Dolfin ones found there, and
    // `descendants` is a scan of the whole IR (1437 concepts × every field on CCO).
    let mut family: Vec<_> = ends().flat_map(|c| [vec![c], ir.ancestors(c)].concat()).collect();
    if hosts(&family) {
        return;
    }
    let below: Vec<_> = ends().flat_map(|c| ir.descendants(c)).collect();
    if hosts(&below) {
        return;
    }
    family.extend(below);
    let props = || family.iter().flat_map(|c| &c.properties);
    let local = Some(local_name(iri)).filter(|l| !l.is_empty()).unwrap_or(FALLBACK_FIELD_NAME);
    let taken = |n: &str| props().any(|p| p.name == n);
    let name = std::iter::once(local.to_string())
        .chain((NAME_SUFFIX_START..).map(|i| format!("{local}_{i}")))
        .find(|n| !taken(n))
        .expect("unbounded suffixes");
    prop.name = name.clone();
    form.property = name;
    if form.label.is_empty() {
        form.label = local.to_string();
    }
    let oc = ir.concepts.iter_mut().find(|c| c.iri == owner).expect("owner found above");
    form.row = oc.form.fields.iter().map(|x| x.row).max().unwrap_or(0) + 1;
    form.col = 1;
    oc.properties.push(prop);
    oc.form.fields.push(form);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{EnumMember, xsd};


    const NS: &str = "http://ex.org/t#";
    const PARENT: &str = "http://ex.org/t#Parent";
    const CHILD: &str = "http://ex.org/t#Child";

    fn p(local: &str) -> String {
        format!("{NS}{local}")
    }
    fn lit(dt: &str) -> ValueKind {
        ValueKind::Literal { datatype: dt.into(), units: vec![] }
    }
    fn field(path: &str, kind: ValueKind) -> Field {
        Field {
            id: path.into(),
            path: Path::Predicate { iri: path.into(), inverse: false },
            value_kind: kind,
            max_count: Some(1),
            ..Default::default()
        }
    }
    fn prop(name: &str, pred: &str) -> IrProperty {
        IrProperty {
            name: name.into(),
            predicate_iri: pred.into(),
            value_type: IrValueType::String,
            required: true,
            min_count: 1,
            max_count: Some(1),
            list: false,
            quantity: None,
        }
    }
    /// Parent declares `code` (Dolfin) and a property named `clash`; Child extends Parent.
    fn ir() -> DolfinIR {
        let mut parent = IrConcept { name: "Parent".into(), iri: PARENT.into(), ..Default::default() };
        parent.properties = vec![prop("code", &p("code")), prop("clash", &p("other"))];
        parent.form.fields = ["code", "clash"]
            .iter()
            .enumerate()
            .map(|(i, n)| IrFormField { property: (*n).into(), row: i as u32 + 1, ..Default::default() })
            .collect();
        let child =
            IrConcept { name: "Child".into(), iri: CHILD.into(), parents: vec!["Parent".into()], ..Default::default() };
        DolfinIR { base_iri: NS.into(), concepts: vec![parent, child], inverses: vec![] }
    }
    fn concept<'a>(ir: &'a DolfinIR, iri: &str) -> &'a IrConcept {
        ir.concepts.iter().find(|c| c.iri == iri).unwrap()
    }
    fn added<'a>(c: &'a IrConcept, pred: &str) -> Vec<&'a IrProperty> {
        c.properties.iter().filter(|x| x.predicate_iri == pred).collect()
    }

    #[test]
    fn add_spec_properties_hosts_source_fields() {
        let union = |kinds| ValueKind::Union { kinds, exclusive: true, labels: vec![] };
        let mut inherited = field(&p("x"), lit(xsd::STRING));
        inherited.origin_class = Some(PARENT.into());
        let mut hinted = field(&p("w"), lit(xsd::STRING));
        hinted.widget = Some(dash::TEXT_AREA_EDITOR.into());
        let mut inverse = field(&p("inv"), ValueKind::Reference { class: PARENT.into() });
        inverse.path = Path::Predicate { iri: p("inv"), inverse: true };
        let units = ValueKind::Literal {
            datatype: "http://qudt.org/vocab/unit/M".into(),
            units: vec![dolfin_ir::IrUnit { iri: "http://qudt.org/vocab/unit/M".into(), symbol: "m".into() }],
        };
        let spec = FormSpec {
            target_class: CHILD.into(),
            fields: vec![
                field(&p("code"), lit(xsd::STRING)),
                inherited,
                field(&p("color"), union(vec![lit(xsd::STRING), lit(xsd::INTEGER)])),
                field(&p("f"), union(vec![lit(xsd::DOUBLE), lit(&format!("{}float", xsd::NS))])),
                hinted,
                field(&format!("http://other.org/v#clash"), lit(xsd::STRING)),
                inverse,
                field(&p("len"), units),
                field(&p("e"), ValueKind::Enum { members: vec![EnumMember { iri: p("A"), ..Default::default() }] }),
                field(&p("r"), ValueKind::Reference { class: p("Unknown") }),
                field(&p("mix"), union(vec![lit(xsd::STRING), ValueKind::Reference { class: PARENT.into() }])),
            ],
            ..Default::default()
        };
        let mut ir = ir();
        add_spec_properties(&mut ir, [&spec]);
        let (parent, child) = (concept(&ir, PARENT), concept(&ir, CHILD));
        assert_eq!(added(parent, &p("code")).len(), 1, "Dolfin code kept once");
        assert!(added(child, &p("code")).is_empty());
        assert_eq!(added(parent, &p("x")).len(), 1, "inherited field lands on its origin class");
        assert!(added(child, &p("x")).is_empty());
        let color = added(child, &p("color"))[0];
        assert!(matches!(color.value_type, IrValueType::String));
        assert_eq!((color.name.as_str(), color.min_count, color.max_count, color.list), ("color", 0, Some(1), false));
        assert!(matches!(added(child, &p("f"))[0].value_type, IrValueType::Float));
        let w = child.form.fields.iter().find(|f| f.property == "w").unwrap();
        assert_eq!(w.widget, IrFormWidget::Textarea);
        assert_eq!(added(child, "http://other.org/v#clash")[0].name, "clash_2");
        for skipped in ["inv", "len", "e", "r", "mix"] {
            assert!(added(child, &p(skipped)).is_empty(), "{skipped} must be skipped");
        }
        // Every added property has its form field, by name, 1:1.
        for c in [parent, child] {
            assert_eq!(c.properties.len(), c.form.fields.len(), "{}", c.iri);
            for pr in &c.properties {
                assert!(c.form.fields.iter().any(|f| f.property == pr.name), "{}", pr.name);
            }
        }
        assert_eq!(child.properties.len(), 4, "color, f, w, clash_2");
        let before = serde_json::to_string(&ir).unwrap();
        add_spec_properties(&mut ir, [&spec]);
        assert_eq!(serde_json::to_string(&ir).unwrap(), before, "idempotent");
    }

    #[test]
    fn edit_editor_iri_matches_default_for_each_kind() {
        let union = |kinds| ValueKind::union(kinds);
        let cases = [
            (lit(xsd::STRING), dash::TEXT_FIELD_EDITOR),
            (lit(xsd::INTEGER), widget_iri(IrFormWidget::Number)),
            (lit(xsd::DOUBLE), widget_iri(IrFormWidget::Number)),
            (lit(xsd::BOOLEAN), dash::BOOLEAN_SELECT_EDITOR),
            (lit(&format!("{}date", xsd::NS)), dash::DATE_PICKER_EDITOR),
            (lit(rdf::LANG_STRING), dash::TEXT_FIELD_WITH_LANG_EDITOR),
            (union(vec![lit(xsd::STRING), lit(xsd::INTEGER)]), dash::TEXT_FIELD_EDITOR),
            (union(vec![ValueKind::Reference { class: PARENT.into() }]), dash::INSTANCES_SELECT_EDITOR),
            (ValueKind::Unspecified, dash::TEXT_FIELD_EDITOR),
        ];
        for (kind, want) in cases {
            let mut f = field(&p("a"), kind);
            assert_eq!(edit_editor_iri(&f), want, "{:?}", f.value_kind);
            f.widget = Some(dash::TEXT_AREA_EDITOR.into());
            assert_eq!(edit_editor_iri(&f), dash::TEXT_AREA_EDITOR, "a hint wins verbatim");
        }
    }

    /// Payment(amount: Float) + Card + Bank, and the node-xone-variants spec
    /// (amount; Card{cardNumber, holder}, Bank{iban, holder, mystery: Unspecified}).
    fn payment() -> (DolfinIR, FormSpec) {
        use crate::{Variant, VariantMode, VariantSet};
        let c = |n: &str| IrConcept { name: n.into(), iri: p(n), ..Default::default() };
        let mut pay = c("Payment");
        pay.properties = vec![IrProperty { value_type: IrValueType::Float, ..prop("amount", &p("amount")) }];
        let ir = DolfinIR { base_iri: NS.into(), concepts: vec![pay, c("Card"), c("Bank")], inverses: vec![] };
        let s = |n: &str, min| Field { min_count: min, ..field(&p(n), lit(xsd::STRING)) };
        let variant = |fields| Variant { fields, ..Default::default() };
        let spec = FormSpec {
            target_class: p("Payment"),
            fields: vec![field(&p("amount"), lit(xsd::DECIMAL))],
            variants: Some(VariantSet {
                mode: VariantMode::Xone,
                variants: vec![
                    variant(vec![s("cardNumber", 1), s("holder", 0)]),
                    variant(vec![s("iban", 1), s("holder", 0), field(&p("mystery"), ValueKind::Unspecified)]),
                ],
            }),
            ..Default::default()
        };
        (ir, spec)
    }

    #[test]
    fn field_host_help_from_description() {
        let mut f = field(&p("hue"), lit(xsd::STRING));
        f.description.insert("fr".into(), "Aide".into());
        let (_, form) = field_host(&f, "fr", IrFormWidget::Text, |_| false).unwrap();
        assert_eq!(form.help.as_deref(), Some("Aide"));
    }

    #[test]
    fn add_variant_properties_hosts_variant_fields() {
        let (mut ir, spec) = payment();
        add_variant_properties(&mut ir, [&spec]);
        let pay = concept(&ir, &p("Payment"));
        for (n, count) in [("holder", 1), ("iban", 1), ("cardNumber", 1), ("amount", 1), ("mystery", 0)] {
            assert_eq!(added(pay, &p(n)).len(), count, "{n}: one property per predicate, Unspecified refused");
        }
        assert!(matches!(added(pay, &p("amount"))[0].value_type, IrValueType::Float), "the Dolfin field wins");
        let iban = added(pay, &p("iban"))[0];
        assert_eq!((iban.min_count, iban.required, iban.max_count), (0, false, Some(1)));
        assert!(matches!(iban.value_type, IrValueType::String));
        assert!(pay.form.fields.iter().any(|f| f.property == "iban"), "form field added with the property");
        let before = serde_json::to_string(&ir).unwrap();
        add_variant_properties(&mut ir, [&spec]);
        assert_eq!(before, serde_json::to_string(&ir).unwrap(), "idempotent");
    }

    #[test]
    fn add_spec_properties_alone_adds_no_variant_fields() {
        let (mut ir, spec) = payment();
        add_spec_properties(&mut ir, [&spec]);
        let pay = concept(&ir, &p("Payment"));
        for n in ["holder", "iban", "cardNumber"] {
            assert!(added(pay, &p(n)).is_empty(), "{n} is not stored at deploy");
        }
    }
}
