//! Serialization of Dhall data values to output formats, via serde.
//!
//! A parsed (and eventually: evaluated) expression that is plain data is
//! converted to [`OutValue`], which implements `serde::Serialize`. Because
//! serialization goes through serde, any backend (YAML, JSON, TOML, ...)
//! can be attached with a one-liner; `to_yaml` and `to_json` are provided
//! as conveniences.

use serde::ser::{Serialize, SerializeMap, SerializeSeq, Serializer};

use crate::ast::{Expr, InterpolationPart, Node};
use crate::Error;

/// A plain data value extracted from a Dhall expression.
///
/// Kept separate from the AST so that serialization never depends on parser
/// internals, and so record field order is preserved (serde maps serialize
/// entries in insertion order).
#[derive(Clone, Debug, PartialEq)]
pub enum OutValue {
    /// `None` of an Optional type
    Null,
    Bool(bool),
    Natural(u64),
    Integer(i64),
    Double(f64),
    Text(String),
    List(Vec<OutValue>),
    /// Record fields in source order
    Record(Vec<(String, OutValue)>),
}

impl Serialize for OutValue {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            OutValue::Null => serializer.serialize_none(),
            OutValue::Bool(b) => serializer.serialize_bool(*b),
            OutValue::Natural(n) => serializer.serialize_u64(*n),
            OutValue::Integer(i) => serializer.serialize_i64(*i),
            OutValue::Double(d) => serializer.serialize_f64(*d),
            OutValue::Text(s) => serializer.serialize_str(s),
            OutValue::List(items) => {
                let mut seq = serializer.serialize_seq(Some(items.len()))?;
                for item in items {
                    seq.serialize_element(item)?;
                }
                seq.end()
            }
            OutValue::Record(fields) => {
                let mut map = serializer.serialize_map(Some(fields.len()))?;
                for (name, value) in fields {
                    map.serialize_entry(name, value)?;
                }
                map.end()
            }
        }
    }
}

/// Extract a plain data value from a node.
///
/// Only data literals are convertible: numbers, booleans, text, records,
/// lists, and optionals. Anything else (lambdas, types, unevaluated
/// expressions, ...) is an error until evaluation is implemented.
pub fn node_to_value(node: &Node) -> Result<OutValue, Error> {
    match &node.expr {
        Expr::Natural(n) => Ok(OutValue::Natural(*n)),
        Expr::Integer(i) => Ok(OutValue::Integer(*i)),
        Expr::Double(d) => Ok(OutValue::Double(*d)),
        Expr::Bool(b) => Ok(OutValue::Bool(*b)),
        Expr::Text(s) => Ok(OutValue::Text(s.to_string())),
        Expr::EmptyRecord => Ok(OutValue::Record(Vec::new())),
        Expr::Record(fields) => {
            let mut out = Vec::with_capacity(fields.len());
            for (name, value) in fields {
                out.push((name.to_string(), node_to_value(value)?));
            }
            Ok(OutValue::Record(out))
        }
        Expr::ListLiteral(elements) => {
            let mut out = Vec::with_capacity(elements.len());
            for element in elements {
                out.push(node_to_value(element)?);
            }
            Ok(OutValue::List(out))
        }
        // `[] : List T` is the empty list value once checked
        Expr::EmptyList(_) => Ok(OutValue::List(Vec::new())),
        // union literal: `< A = v >` -> {"A": v}, bare `< A >` -> "A"
        Expr::UnionLiteral {
            constructor,
            value,
            ..
        } => match value {
            Some(v) => Ok(OutValue::Record(vec![(
                constructor.to_string(),
                node_to_value(v)?,
            )])),
            None => Ok(OutValue::Text(constructor.to_string())),
        },
        // Some x / None T: the optional wrapper is transparent in output
        Expr::OptionalSome(value) => node_to_value(value),
        Expr::OptionalNone(_) => Ok(OutValue::Null),
        // Bare `None` (e.g. in `None : Optional Natural`) is also a null value
        Expr::Builtin(name) if name.as_ref() == "None" => Ok(OutValue::Null),
        // Interpolated text without embedded expressions is just text;
        // with expressions it needs evaluation first
        Expr::InterpolatedText(parts) => {
            let mut s = String::new();
            for part in parts {
                match part {
                    InterpolationPart::Text(t) => s.push_str(t),
                    InterpolationPart::Expr(e) => {
                        return Err(Error::Output(
                            e.sloc.clone(),
                            "cannot serialize interpolated text before evaluation".to_string(),
                        ))
                    }
                }
            }
            Ok(OutValue::Text(s))
        }
        other => Err(Error::Output(
            node.sloc.clone(),
            format!("cannot serialize non-data expression: {}", expr_kind(other)),
        )),
    }
}

/// Short human-readable name of an expression kind, for error messages
fn expr_kind(expr: &Expr) -> String {
    let name = match expr {
        Expr::Natural(_) => "natural literal",
        Expr::Integer(_) => "integer literal",
        Expr::Double(_) => "double literal",
        Expr::Bool(_) => "bool literal",
        Expr::Text(_) => "text literal",
        Expr::Bytes(_) => "bytes literal",
        Expr::Var(_) => "variable",
        Expr::Builtin(_) => "builtin",
        Expr::NaturalType
        | Expr::IntegerType
        | Expr::DoubleType
        | Expr::BoolType
        | Expr::TextType
        | Expr::BytesType => "primitive type",
        Expr::TypeType | Expr::KindType | Expr::SortType => "universe",
        Expr::Lambda { .. } => "lambda",
        Expr::App { .. } => "function application",
        Expr::Let { .. } => "let expression",
        Expr::If { .. } => "if expression",
        Expr::Annot { .. } => "type annotation",
        Expr::Assert { .. } | Expr::AssertEquiv { .. } => "assert",
        Expr::Forall { .. } => "forall type",
        Expr::Combine { .. } => "combine",
        Expr::Merge { .. } => "merge",
        Expr::ToMap { .. } => "toMap",
        Expr::Record(_) | Expr::EmptyRecord => "record literal",
        Expr::RecordType(_) => "record type",
        Expr::FieldAccess { .. } => "field access",
        Expr::ProjectByLabels { .. } | Expr::ProjectByType { .. } => "record projection",
        Expr::FieldModification { .. } => "with expression",
        Expr::ListLiteral(_) | Expr::EmptyList(_) => "list literal",
        Expr::ListType(_) => "List type",
        Expr::ListAppend { .. } => "list append",
        Expr::OptionalSome(_) => "Some",
        Expr::OptionalNone(_) => "None",
        Expr::OptionalType(_) => "Optional type",
        Expr::UnionLiteral { .. } => "union literal",
        Expr::UnionType(_) => "union type",
        Expr::CombineTypes { .. } => "combineTypes",
        Expr::TypeEquiv { .. } => "type equivalence",
        Expr::Prefer { .. } => "prefer",
        Expr::TypeApp { .. } => "type application",
        Expr::Import(_) | Expr::ImportAlt { .. } => "import",
        Expr::And(..) => "&&",
        Expr::Or(..) => "||",
        Expr::Not(_) => "!",
        Expr::Equal(..) | Expr::NotEqual(..) => "equality",
        Expr::Less(..) | Expr::LessOrEqual(..) | Expr::Greater(..) | Expr::GreaterOrEqual(..) => {
            "comparison"
        }
        Expr::Add(..) => "+",
        Expr::Subtract(..) => "-",
        Expr::Multiply(..) => "*",
        Expr::Divide(..) => "/",
        Expr::Modulo(..) => "%",
        Expr::TextConcat(..) => "++",
        Expr::InterpolatedText(_) => "interpolated text",
    };
    name.to_string()
}

/// Serialize a node to a YAML document.
pub fn to_yaml(node: &Node) -> Result<String, Error> {
    let value = node_to_value(node)?;
    serde_yaml::to_string(&value).map_err(|e| Error::Output(node.sloc.clone(), e.to_string()))
}

/// Serialize a node to JSON.
pub fn to_json(node: &Node) -> Result<String, Error> {
    let value = node_to_value(node)?;
    serde_json::to_string(&value).map_err(|e| Error::Output(node.sloc.clone(), e.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ast::Parser;

    fn parse(source: &str) -> Node {
        Parser::parse_source(source).expect("parse failed")
    }

    fn yaml_roundtrip(yaml: &str) -> serde_json::Value {
        serde_yaml::from_str(yaml).expect("invalid yaml emitted")
    }

    #[test]
    fn scalars() {
        assert_eq!(to_yaml(&parse("42")).unwrap(), "42\n");
        assert_eq!(to_yaml(&parse("-3")).unwrap(), "-3\n");
        assert_eq!(to_yaml(&parse("True")).unwrap(), "true\n");
        assert_eq!(to_yaml(&parse("\"hello\"")).unwrap(), "hello\n");

        let y = yaml_roundtrip(&to_yaml(&parse("3.5")).unwrap());
        assert_eq!(y, serde_json::json!(3.5));
    }

    #[test]
    fn records_preserve_order() {
        let y = to_yaml(&parse("{ z = 1, a = 2 }")).unwrap();
        // Field order must be z before a
        let z = y.find("z:").unwrap();
        let a = y.find("a:").unwrap();
        assert!(z < a);
        assert_eq!(y, "z: 1\na: 2\n");

        // Nested records
        let y = to_yaml(&parse("{ outer = { inner = 1 }, x = \"s\" }")).unwrap();
        let v = yaml_roundtrip(&y);
        assert_eq!(v["outer"]["inner"], 1);
        assert_eq!(v["x"], "s");
    }

    #[test]
    fn lists() {
        let y = to_yaml(&parse("[1, 2, 3]")).unwrap();
        let v = yaml_roundtrip(&y);
        assert_eq!(v, serde_json::json!([1, 2, 3]));

        let y = to_yaml(&parse("[{ a = 1 }, { a = 2 }]")).unwrap();
        let v = yaml_roundtrip(&y);
        assert_eq!(v[1]["a"], 2);
    }

    #[test]
    fn optionals() {
        // Some x is transparent
        let y = yaml_roundtrip(&to_yaml(&parse("Some 42")).unwrap());
        assert_eq!(y, serde_json::json!(42));
        // None becomes null
        let y = to_yaml(&parse("None Natural")).unwrap();
        assert_eq!(y.trim(), "null");
    }

    #[test]
    fn json_output() {
        let j = to_json(&parse("{ a = 1, b = [True, False] }")).unwrap();
        let v: serde_json::Value = serde_json::from_str(&j).unwrap();
        assert_eq!(v["b"][0], true);
        assert_eq!(v["a"], 1);
    }

    #[test]
    fn non_data_expressions_error() {
        // Lambda
        let e = to_yaml(&parse("\\(x : Natural) -> x")).unwrap_err();
        assert!(matches!(e, Error::Output(_, _)));

        // Type expressions are not data
        let e = to_yaml(&parse("Natural")).unwrap_err();
        assert!(matches!(e, Error::Output(_, _)));

        // Record types parse as records with type-valued fields: still errors
        let e = to_yaml(&parse("{ x : Natural }")).unwrap_err();
        assert!(matches!(e, Error::Output(_, _)));

        // Variables are not data
        let e = to_json(&parse("x")).unwrap_err();
        assert!(matches!(e, Error::Output(_, _)));
    }

    #[test]
    fn empty_records_and_lists() {
        let y = to_yaml(&parse("{=}")).unwrap();
        assert_eq!(y, "{}\n");

        // `[] : List Natural` (EmptyList node) serializes as an empty list
        let y = to_yaml(&parse("[] : List Natural")).unwrap();
        let v = yaml_roundtrip(&y);
        assert_eq!(v, serde_json::json!([]));
    }

    #[test]
    fn out_value_is_directly_serializable() {
        // Any serde backend can be attached to OutValue directly
        let v = OutValue::Record(vec![
            ("a".to_string(), OutValue::Natural(1)),
            ("b".to_string(), OutValue::Null),
        ]);
        let yaml = serde_yaml::to_string(&v).unwrap();
        assert_eq!(yaml, "a: 1\nb: null\n");
    }
}
