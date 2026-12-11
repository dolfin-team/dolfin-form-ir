use dolfin_form_ir::FormSpecs;

/// Empty `access` must not appear on the wire (GET /api/data/:id/form-specs).
/// The handler serializes this type, so the rule can't drift again.
#[test]
fn empty_access_is_omitted() {
    let body = FormSpecs { specs: vec![], access: Default::default() };
    let v = serde_json::to_value(&body).unwrap();
    assert_eq!(v, serde_json::json!({ "specs": [] }));
}

#[test]
fn missing_access_deserializes_empty() {
    let b: FormSpecs = serde_json::from_str(r#"{"specs":[]}"#).unwrap();
    assert!(b.access.is_empty());
}
