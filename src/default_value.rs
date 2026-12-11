//! A field default as written (`#@ form: default 5`) → its typed term: the one
//! converter, shared by Raft's resolver (`irukame::form`), mekarui's
//! `sh:defaultValue` import and the Formol designer's preview, so the three
//! accept and type the same text.

use crate::{Term, xsd};
pub use dolfin_datetime::TemporalContext;
use dolfin_ir::{IrQuantity, IrValueType};

/// `#@ form:` key of a field default (`#@   default 5`); repeat it for
/// several values.
pub const DEFAULT_KEY: &str = "default";

/// Prefix of a form-design Save (422) message about a field's defaults.
pub const DEFAULT_ERROR_PREFIX: &str = "default: ";

/// The 422 message for a rejected default; read back by [`DEFAULT_ERROR_PREFIX`].
pub fn default_error(msg: &str) -> String {
    format!("{DEFAULT_ERROR_PREFIX}{msg}")
}

/// A default `text` on a primitive (non-quantity) field of `vt`: string, int
/// (`i64`), finite float, `true` / `false`, or a temporal literal of `ctx`.
/// Quantities, langstrings and references are the caller's.
pub fn primitive_term(vt: &IrValueType, text: &str, ctx: &TemporalContext) -> Result<Term, String> {
    let bad = |what: &str| format!("`{text}` is not {what}");
    let lit = |lex: String| Ok(Term::literal(lex, xsd::datatype_of(vt)));
    match vt {
        IrValueType::String => lit(text.to_owned()),
        IrValueType::Int => text.parse::<i64>().map_err(|_| bad("an int")).and_then(|n| lit(n.to_string())),
        IrValueType::Float => match text.parse::<f64>() {
            Ok(f) if f.is_finite() => lit(text.to_owned()),
            _ => Err(bad("a float")),
        },
        IrValueType::Boolean if matches!(text, "true" | "false") => lit(text.to_owned()),
        IrValueType::Boolean => Err(bad("a boolean (`true` / `false`)")),
        IrValueType::LangString => Err("a `langstring` field takes no default".into()),
        IrValueType::Date | IrValueType::Time | IrValueType::DateTime | IrValueType::Duration => {
            let want = dolfin_datetime::TemporalKind::ALL
                .into_iter()
                .find(|k| vt.temporal_xsd() == Some(k.xsd_local()))
                .expect("a temporal kind");
            let expr = dolfin_datetime::parse_temporal(text, ctx).map_err(|e| format!("`{text}`: {e}"))?;
            let got = expr.kind();
            if got != want {
                return Err(format!("`{text}`: {}", want.mismatch(got)));
            }
            lit(expr.to_xsd())
        }
        IrValueType::Quantity => Err("a quantity default needs the field's units".into()),
        IrValueType::Reference { .. } | IrValueType::ClassExpr { .. } | IrValueType::Other => {
            Err("not a primitive field".into())
        }
    }
}

/// A default `text` on a quantity field: parsed with `units` (the project's
/// registry server side, the builtin one in the browser), its unit must be one
/// of `q.units`; the number is kept as written, never converted.
pub fn quantity_term(q: &IrQuantity, text: &str, units: &dolfin_units::UnitRegistry) -> Result<Term, String> {
    let v = dolfin_units::parse_quantity_with(text, units).map_err(|e| format!("`{text}`: {e}"))?;
    let iri = dolfin_units::canonical_datatype_iri(&v.display_unit, &q.unit_ns);
    if !q.units.iter().any(|u| u.iri == iri) {
        return Err(format!("unit `{}` is not one of the field's units", v.display_unit));
    }
    Ok(Term::literal(v.qty.to_string(), iri))
}

#[cfg(test)]
mod tests {
    use super::*;
    use dolfin_ir::IrUnit;

    fn ctx() -> TemporalContext {
        TemporalContext::default()
    }
    fn x(local: &str) -> String {
        format!("{}{local}", xsd::NS)
    }

    #[test]
    fn default_value_numbers() {
        assert_eq!(primitive_term(&IrValueType::Int, "5", &ctx()).unwrap(), Term::literal("5", xsd::INTEGER));
        assert!(primitive_term(&IrValueType::Int, "1.5", &ctx()).is_err());
        assert_eq!(primitive_term(&IrValueType::Float, "2.5", &ctx()).unwrap(), Term::literal("2.5", xsd::DOUBLE));
        assert!(primitive_term(&IrValueType::Float, "inf", &ctx()).is_err());
    }

    #[test]
    fn default_value_text_bool() {
        assert_eq!(primitive_term(&IrValueType::String, "hi", &ctx()).unwrap(), Term::literal("hi", xsd::STRING));
        assert_eq!(primitive_term(&IrValueType::Boolean, "true", &ctx()).unwrap(), Term::literal("true", xsd::BOOLEAN));
        assert!(primitive_term(&IrValueType::Boolean, "yes", &ctx()).is_err());
        assert!(primitive_term(&IrValueType::LangString, "hi", &ctx()).is_err());
    }

    #[test]
    fn default_value_temporal() {
        let d = primitive_term(&IrValueType::Date, "2026-01-05", &ctx()).unwrap();
        assert_eq!(d, Term::literal("2026-01-05", x("date")));
        let t = primitive_term(&IrValueType::Time, "10:30", &ctx()).unwrap();
        assert_eq!(t, Term::literal(dolfin_datetime::parse_temporal("10:30", &ctx()).unwrap().to_xsd(), x("time")));
        let dt = primitive_term(&IrValueType::DateTime, "2026-01-05 10:30", &ctx()).unwrap();
        assert!(matches!(dt, Term::Literal { ref datatype, .. } if *datatype == x("dateTime")));
        assert!(primitive_term(&IrValueType::DateTime, "2026-01-05T10:30", &ctx()).is_err());
        let e = primitive_term(&IrValueType::Date, "10:30", &ctx()).unwrap_err();
        assert!(e.contains("date(...) declared but value parses as a time"), "{e}");
    }

    #[test]
    fn default_value_duration() {
        let t = primitive_term(&IrValueType::Duration, "2w 1d", &ctx()).unwrap();
        assert_eq!(t, Term::literal("P2W1D", x("duration")));
        let t = primitive_term(&IrValueType::Duration, "1h 30min", &ctx()).unwrap();
        assert_eq!(t, Term::literal("PT1H30M", x("duration")));
        assert!(primitive_term(&IrValueType::Duration, "PT1H", &ctx()).is_err());
    }

    #[test]
    fn default_value_kind_matches_ir_xsd() {
        for (vt, t) in [
            (IrValueType::Date, "2026-01-05"),
            (IrValueType::Time, "10:30"),
            (IrValueType::DateTime, "2026-01-05 10:30"),
            (IrValueType::Duration, "1h"),
        ] {
            let e = dolfin_datetime::parse_temporal(t, &ctx()).unwrap();
            assert_eq!(vt.temporal_xsd(), Some(e.kind().xsd_local()));
        }
    }

    #[test]
    fn default_value_quantity() {
        let ns = "http://ex.org/";
        let q = IrQuantity {
            units: vec![IrUnit { iri: dolfin_units::canonical_datatype_iri("kg", ns), symbol: "kg".into() }],
            unit_ns: ns.into(),
            ..IrQuantity::default()
        };
        let reg = dolfin_units::UnitRegistry::with_defaults();
        assert_eq!(quantity_term(&q, "2 kg", &reg).unwrap(), Term::literal("2", q.units[0].iri.clone()));
        assert_eq!(quantity_term(&q, "2.50 kg", &reg).unwrap(), Term::literal("2.5", q.units[0].iri.clone()));
        assert!(quantity_term(&q, "2 m", &reg).is_err());
        assert!(quantity_term(&q, "kg", &reg).is_err());
    }

    #[test]
    fn default_value_constants_single_source() {
        assert_eq!(default_error("x"), "default: x");
        assert_eq!(DEFAULT_KEY, "default");
    }
}
