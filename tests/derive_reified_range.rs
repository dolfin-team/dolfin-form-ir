//! The form derived from the range shape Raft (irukame)
//! emits for `property member_of: some Person -> any Team` has a fillable,
//! labelled `^member_of` field and no required field the form cannot fill,
//! so a Team can be created. Shape text copied from irukame's output.
#![cfg(feature = "derive")]

use dolfin_form_ir::derive::derive_for_class_turtle;
use dolfin_form_ir::{dash, pick_label, Editability, FormSpec, Path, ValueKind};

const HEAD: &str = "@prefix sh: <http://www.w3.org/ns/shacl#> .\n@prefix xsd: <http://www.w3.org/2001/XMLSchema#> .\n\
                    @prefix ex: <http://ex/> .\n\
                    ex:TeamShape a sh:NodeShape ; sh:targetClass ex:Team ; \
                    sh:property [ sh:path ex:name ; sh:minCount 1 ; sh:datatype xsd:string ] .\n";

fn team(range_block: &str) -> FormSpec {
    let ttl = format!("{HEAD}ex:member_of-rangeShape a sh:NodeShape ; sh:targetClass ex:Team ; sh:property [ {range_block} ] .\n");
    derive_for_class_turtle(&ttl, "http://ex/Team").expect("derive").expect("a Team form")
}

fn member_of(spec: &FormSpec) -> &dolfin_form_ir::Field {
    spec.fields.iter().find(|f| f.id == "^http://ex/member_of").unwrap_or_else(|| panic!("{:?}", spec.fields))
}

/// Team is creatable: every required field is one the form can fill.
fn all_required_fields_editable(spec: &FormSpec) -> bool {
    spec.fields.iter().all(|f| f.editable == Editability::Editable || f.min_count == 0)
}

#[test]
fn derive_reified_range_inverse_field_editable_labelled() {
    let spec = team("sh:path [ sh:inversePath ex:member_of ] ; sh:minCount 1 ; sh:class ex:Person ; sh:name \"Member of (Person)\"");
    let f = member_of(&spec);
    assert_eq!(f.editable, Editability::Editable);
    assert_eq!(f.value_kind, ValueKind::Reference { class: "http://ex/Person".into() });
    assert_eq!(f.min_count, 1);
    assert_eq!(pick_label(&f.label, "en"), "Member of (Person)");
    assert!(!spec.fields.iter().any(|f| matches!(f.path, Path::Sequence { .. })), "{:?}", spec.fields);
    assert!(all_required_fields_editable(&spec), "{:?}", spec.fields);
}

#[test]
fn derive_reified_range_sh_or_is_editable_union() {
    let spec = team(
        "sh:path [ sh:inversePath ex:member_of ] ; sh:minCount 1 ; \
         sh:or ( [ sh:class ex:Person ] [ sh:class ex:Employee ] ) ; sh:name \"Member of (Person)\"",
    );
    let f = member_of(&spec);
    assert_eq!(f.editable, Editability::Editable);
    assert!(matches!(f.value_kind, ValueKind::Union { .. }), "{:?}", f.value_kind);
    assert!(all_required_fields_editable(&spec), "{:?}", spec.fields);
}

#[test]
fn derive_reified_hint_only_block_editable_labelled() {
    // `any Person -> any Team`: no counts, the block only carries hints.
    let spec = team("sh:path [ sh:inversePath ex:member_of ] ; sh:class ex:Person ; sh:name \"Member of (Person)\"");
    let f = member_of(&spec);
    assert_eq!((f.editable, f.min_count), (Editability::Editable, 0));
    assert_eq!(pick_label(&f.label, "en"), "Member of (Person)");
}

/// Follow-up: the `^p` range shape of a plain bounded property
/// (`works_for: at most 50 Person -> any Organization`) gives one editable
/// Person picker, max 50, labelled "Works for (Person)".
#[test]
fn derive_plain_range_inverse_field_bounded() {
    let ttl = format!(
        "{HEAD}ex:OrganizationShape a sh:NodeShape ; sh:targetClass ex:Organization .\n\
         ex:works_for-rangeShape a sh:NodeShape ; sh:targetClass ex:Organization ; \
         sh:property [ sh:path [ sh:inversePath ex:works_for ] ; sh:maxCount 50 ; sh:class ex:Person ; sh:name \"Works for (Person)\" ] .\n"
    );
    let spec = derive_for_class_turtle(&ttl, "http://ex/Organization").expect("derive").expect("an Organization form");
    let fs: Vec<_> = spec.fields.iter().filter(|f| f.id == "^http://ex/works_for").collect();
    assert_eq!(fs.len(), 1, "{:?}", spec.fields);
    let f = fs[0];
    assert_eq!(f.editable, Editability::Editable);
    assert_eq!(f.value_kind, ValueKind::Reference { class: "http://ex/Person".into() });
    assert_eq!(f.min_count, 0);
    assert_eq!(f.max_count, Some(50));
    assert_eq!(pick_label(&f.label, "en"), "Works for (Person)");
}

/// Person shows one "Member of": PersonShape's hint-only field and
/// irukame's member_of-domainShape (sh:class Team) on the same path merge
/// into one field in the per-class spec.
#[test]
fn derive_reified_domain_field_merged_across_shapes() {
    let ttl = format!(
        "{HEAD}@prefix dash: <http://datashapes.org/dash#> .\n\
         ex:PersonShape a sh:NodeShape ; sh:targetClass ex:Person ; \
           sh:property [ sh:path ex:name ; sh:datatype xsd:string ; sh:name \"Name\" ; sh:order 0 ] , \
           [ sh:path ex:member_of ; sh:name \"Member of\" ; sh:order 1 ; \
             dash:editor dash:InstancesSelectEditor ; dash:viewer dash:LabelViewer ] .\n\
         ex:member_of-domainShape a sh:NodeShape ; sh:targetClass ex:Person ; \
           sh:property [ sh:path ex:member_of ; sh:class ex:Team ] .\n"
    );
    let spec = derive_for_class_turtle(&ttl, "http://ex/Person").expect("derive").expect("a Person form");
    let ms: Vec<_> = spec.fields.iter().filter(|f| f.id == "http://ex/member_of").collect();
    assert_eq!(ms.len(), 1, "{:?}", spec.fields);
    let f = ms[0];
    assert_eq!(pick_label(&f.label, "en"), "Member of");
    assert_eq!(f.value_kind, ValueKind::Reference { class: "http://ex/Team".into() });
    assert_eq!(f.widget.as_deref(), Some(dash::INSTANCES_SELECT_EDITOR));
    assert_eq!(f.shapes.len(), 2, "every contributor listed");
    assert_eq!(f.origin_shape.as_deref(), Some("http://ex/PersonShape"));
    assert!(f.origin_classes.is_empty(), "per-class path sets no origin_classes");
}

/// A partnered plain `works_for` (`employs` inverse of it) gets
/// constraint-only shapes from irukame: `^works_for` max on
/// `sh:targetObjectsOf`, min as a node-level `sh:sparql`, and the partner's
/// forward counts on a hint-free `employs-domainShape`. Organization keeps
/// one "Employs" field (with the forward counts), no `^works_for` field.
#[test]
fn derive_plain_partnered_inverse_constraints_no_field() {
    let ttl = format!(
        "{HEAD}@prefix dash: <http://datashapes.org/dash#> .\n\
         ex:OrganizationShape a sh:NodeShape ; sh:targetClass ex:Organization ; \
           sh:property [ sh:path ex:employs ; sh:name \"Employs\" ; dash:editor dash:InstancesSelectEditor ] .\n\
         ex:works_for-rangeShape a sh:NodeShape ; sh:targetObjectsOf ex:works_for ; \
           sh:property [ sh:path [ sh:inversePath ex:works_for ] ; sh:maxCount 50 ] .\n\
         ex:works_for-rangeMinShape a sh:NodeShape ; sh:targetClass ex:Organization ; \
           sh:sparql [ sh:message \"Fewer than 1 works_for values\" ; \
             sh:select \"SELECT $this WHERE {{ OPTIONAL {{ ?s <http://ex/works_for> $this }} }} GROUP BY $this HAVING (COUNT(DISTINCT ?s) < 1)\" ] .\n\
         ex:employs-domainShape a sh:NodeShape ; sh:targetClass ex:Organization ; \
           sh:property [ sh:path ex:employs ; sh:maxCount 50 ] .\n"
    );
    let spec = derive_for_class_turtle(&ttl, "http://ex/Organization").expect("derive").expect("an Organization form");
    assert!(!spec.fields.iter().any(|f| f.id == "^http://ex/works_for"), "{:?}", spec.fields);
    let es: Vec<_> = spec.fields.iter().filter(|f| f.id == "http://ex/employs").collect();
    assert_eq!(es.len(), 1, "{:?}", spec.fields);
    assert_eq!(es[0].max_count, Some(50));
    assert_eq!(pick_label(&es[0].label, "en"), "Employs");
    // The min is at most a capability note, never a field.
    assert!(!spec.fields.iter().any(|f| f.id.contains("works_for")), "{:?}", spec.fields);
}
