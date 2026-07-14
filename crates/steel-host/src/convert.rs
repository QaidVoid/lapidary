//! Conversions between Steel values and JSON values. The plugin contract is
//! JSON-serializable by construction, so this pair of functions is the entire
//! language boundary.

use serde_json::{Map, Number, Value};
use steel::rvals::SteelVal;

/// Converts a Steel value to JSON. Symbols and strings both become JSON
/// strings; hashes must be keyed by strings or symbols.
pub fn steel_to_json(val: &SteelVal) -> Result<Value, String> {
    Ok(match val {
        SteelVal::Void => Value::Null,
        SteelVal::BoolV(b) => Value::Bool(*b),
        SteelVal::IntV(i) => Value::Number((*i as i64).into()),
        SteelVal::NumV(n) => Number::from_f64(*n)
            .map(Value::Number)
            .ok_or_else(|| format!("non-finite number {n}"))?,
        SteelVal::StringV(s) => Value::String(s.as_str().to_owned()),
        SteelVal::SymbolV(s) => Value::String(s.as_str().to_owned()),
        SteelVal::ListV(items) => {
            Value::Array(items.iter().map(steel_to_json).collect::<Result<_, _>>()?)
        }
        SteelVal::VectorV(items) => {
            Value::Array(items.iter().map(steel_to_json).collect::<Result<_, _>>()?)
        }
        SteelVal::HashMapV(map) => {
            let mut object = Map::new();
            for (key, value) in map.iter() {
                let key = match key {
                    SteelVal::StringV(s) => s.as_str().to_owned(),
                    SteelVal::SymbolV(s) => s.as_str().to_owned(),
                    other => return Err(format!("non-string hash key: {other}")),
                };
                object.insert(key, steel_to_json(value)?);
            }
            Value::Object(object)
        }
        other => return Err(format!("value not representable as JSON: {other}")),
    })
}

/// Converts JSON to a Steel value. Objects become hashes keyed by symbols so
/// scheme code reads naturally: `(hash-ref response 'status)`.
pub fn json_to_steel(value: &Value) -> SteelVal {
    match value {
        Value::Null => SteelVal::Void,
        Value::Bool(b) => SteelVal::BoolV(*b),
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                SteelVal::IntV(i as isize)
            } else {
                SteelVal::NumV(n.as_f64().unwrap_or(f64::NAN))
            }
        }
        Value::String(s) => SteelVal::StringV(s.as_str().into()),
        Value::Array(items) => {
            SteelVal::ListV(items.iter().map(json_to_steel).collect())
        }
        Value::Object(object) => {
            let map: steel::HashMap<SteelVal, SteelVal> = object
                .iter()
                .map(|(k, v)| (SteelVal::SymbolV(k.as_str().into()), json_to_steel(v)))
                .collect();
            SteelVal::HashMapV(steel::gc::Gc::new(map).into())
        }
    }
}
