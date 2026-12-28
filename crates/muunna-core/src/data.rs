//! Structured data: JSON, YAML and TOML, and their link with spreadsheets.

use crate::sheet::{Sheet, Value as Cell, header};
use crate::{Error, Format, Result, invalid};
use serde_json::{Map, Value};

pub fn parse(text: &str, from: Format) -> Result<Value> {
    match from {
        Format::Json => serde_json::from_str(text).map_err(invalid),
        Format::Yaml => yaml_serde::from_str(text).map_err(invalid),
        Format::Toml => {
            let t: toml::Table = toml::from_str(text).map_err(invalid)?;
            Ok(from_toml(toml::Value::Table(t)))
        }
        _ => Err(Error::UnknownFormat),
    }
}

fn from_toml(v: toml::Value) -> Value {
    match v {
        toml::Value::String(s) => s.into(),
        toml::Value::Integer(i) => i.into(),
        toml::Value::Float(f) => serde_json::Number::from_f64(f).map_or(Value::Null, Value::Number),
        toml::Value::Boolean(b) => b.into(),
        // Dates have no JSON type.
        toml::Value::Datetime(d) => d.to_string().into(),
        toml::Value::Array(a) => a.into_iter().map(from_toml).collect(),
        toml::Value::Table(t) => Value::Object(t.into_iter().map(|(k, v)| (k, from_toml(v))).collect()),
    }
}

fn to_toml(v: &Value) -> Option<toml::Value> {
    Some(match v {
        // TOML has no null: the key is left out.
        Value::Null => return None,
        Value::Bool(b) => (*b).into(),
        Value::Number(n) => match n.as_i64() {
            Some(i) => i.into(),
            None => n.as_f64()?.into(),
        },
        Value::String(s) => s.clone().into(),
        Value::Array(a) => toml::Value::Array(a.iter().filter_map(to_toml).collect()),
        Value::Object(o) => toml::Value::Table(o.iter().filter_map(|(k, v)| Some((k.clone(), to_toml(v)?))).collect()),
    })
}

pub fn write(v: &Value, to: Format) -> Result<String> {
    match to {
        Format::Json => Ok(serde_json::to_string_pretty(v).map_err(invalid)? + "\n"),
        Format::Yaml => yaml_serde::to_string(v).map_err(invalid),
        Format::Toml => {
            // A TOML file is always a table.
            let root = if v.is_object() { v.clone() } else { Value::Object(Map::from_iter([("items".to_string(), v.clone())])) };
            toml::to_string_pretty(&to_toml(&root)).map_err(invalid)
        }
        _ => Err(Error::UnknownFormat),
    }
}

/// A list of objects becomes a table; an object of lists becomes several sheets.
pub fn to_sheets(v: &Value) -> Result<Vec<Sheet>> {
    if let Value::Object(o) = v {
        let lists: Vec<_> = o.iter().filter(|(_, v)| v.as_array().is_some_and(|a| a.iter().any(Value::is_object))).collect();
        if !lists.is_empty() {
            return lists.into_iter().map(|(k, v)| table(k, v.as_array().unwrap())).collect();
        }
        let rows = o.iter().map(|(k, v)| vec![Cell::Text(k.clone()), cell(v)]).collect();
        return Ok(vec![Sheet { name: "Sheet1".into(), rows }]);
    }
    match v {
        Value::Array(a) => Ok(vec![table("Sheet1", a)?]),
        _ => Err(Error::NoTable),
    }
}

fn table(name: &str, items: &[Value]) -> Result<Sheet> {
    let mut flat: Vec<Vec<(String, Cell)>> = Vec::with_capacity(items.len());
    let mut index = std::collections::HashMap::new();
    let mut keys: Vec<String> = Vec::new();
    let mut rows = Vec::new();
    let objects = items.iter().all(Value::is_object);
    for i in items {
        match i {
            Value::Object(o) if objects => {
                let mut r = Vec::new();
                flatten("", o, &mut r);
                for (k, _) in &r {
                    if !index.contains_key(k) {
                        index.insert(k.clone(), keys.len());
                        keys.push(k.clone());
                    }
                }
                flat.push(r);
            }
            Value::Array(a) => rows.push(a.iter().map(cell).collect()),
            v => rows.push(vec![cell(v)]),
        }
    }
    if !flat.is_empty() {
        rows = vec![keys.iter().map(|k| Cell::Text(k.clone())).collect()];
        for r in flat {
            let mut row = vec![Cell::Empty; keys.len()];
            for (k, v) in r {
                row[index[&k]] = v;
            }
            rows.push(row);
        }
    }
    Ok(Sheet { name: name.into(), rows })
}

/// Nested objects give `address.city` columns.
fn flatten(prefix: &str, o: &Map<String, Value>, out: &mut Vec<(String, Cell)>) {
    for (k, v) in o {
        let key = if prefix.is_empty() { k.clone() } else { format!("{prefix}.{k}") };
        match v {
            Value::Object(o) if !o.is_empty() => flatten(&key, o, out),
            v => out.push((key, cell(v))),
        }
    }
}

fn cell(v: &Value) -> Cell {
    match v {
        Value::Null => Cell::Empty,
        Value::Bool(b) => Cell::Bool(*b),
        // Beyond 15 digits a spreadsheet would silently round the number.
        Value::Number(n) if !n.is_f64() && n.as_f64().is_some_and(|v| v.abs() >= 1e15) => Cell::Text(n.to_string()),
        Value::Number(n) => n.as_f64().map_or(Cell::Empty, Cell::Number),
        Value::String(s) => Cell::Text(s.clone()),
        v => Cell::Text(v.to_string()),
    }
}

pub fn from_sheets(sheets: &[Sheet]) -> Value {
    let one = |s: &Sheet| -> Value {
        let val = |c: &Cell| match c {
            Cell::Empty => Value::Null,
            Cell::Text(s) => s.clone().into(),
            Cell::Bool(b) => (*b).into(),
            Cell::Number(n) if n.fract() == 0.0 && n.abs() < 9e15 => (*n as i64).into(),
            Cell::Number(n) => serde_json::Number::from_f64(*n).map_or(Value::Null, Value::Number),
            d @ Cell::Date(_) => d.show().into(),
        };
        if !header(&s.rows) {
            return s.rows.iter().map(|r| r.iter().map(val).collect::<Value>()).collect();
        }
        let mut keys = Map::new();
        for i in 0..s.rows.iter().map(Vec::len).max().unwrap_or(0) {
            let name = s.rows[0].get(i).map(Cell::show).unwrap_or_default();
            let mut key = name.clone();
            let mut n = i + 1;
            while key.is_empty() || keys.contains_key(&key) {
                key = format!("{name}_{n}");
                n += 1;
            }
            keys.insert(key, Value::Null);
        }
        s.rows[1..]
            .iter()
            .map(|r| {
                let names = keys.keys().take(r.len().max(s.rows[0].len()));
                Value::Object(names.enumerate().map(|(i, k)| (k.clone(), r.get(i).map_or(Value::Null, val))).collect())
            })
            .collect()
    };
    match sheets {
        [s] => one(s),
        all => Value::Object(all.iter().map(|s| (s.name.clone(), one(s))).collect()),
    }
}
