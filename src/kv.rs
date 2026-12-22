//! Reader for Valve's binary KeyValues format (as used in appcache/*.vdf and stats schemas).

use std::{fmt, fs, io, path::Path};

use indexmap::IndexMap;

/// Keys are lowercased and keep their order in the file.
pub type Map = IndexMap<String, Value>;

#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Map(Map),
    Str(String),
    Int(i64),
    UInt(u64),
    Float(f64),
}

impl Value {
    pub fn as_map(&self) -> Option<&Map> {
        match self {
            Value::Map(m) => Some(m),
            _ => None,
        }
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            Value::Str(s) => Some(s),
            _ => None,
        }
    }

    /// Steam writes numbers either natively or as text; this accepts both.
    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Value::Map(_) => None,
            Value::Str(s) => s.trim().parse().ok(),
            Value::Int(n) => Some(*n as f64),
            Value::UInt(n) => Some(*n as f64),
            Value::Float(n) => Some(*n),
        }
        .filter(|n: &f64| n.is_finite())
    }
}

/// The text form of a scalar; empty for a subsection.
impl fmt::Display for Value {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Value::Map(_) => Ok(()),
            Value::Str(s) => f.write_str(s),
            Value::Int(n) => n.fmt(f),
            Value::UInt(n) => n.fmt(f),
            Value::Float(n) => n.fmt(f),
        }
    }
}

#[derive(Debug, PartialEq)]
pub enum ParseError {
    UnexpectedEnd,
    TooDeep,
    UnknownType { kind: u8, offset: usize },
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ParseError::UnexpectedEnd => f.write_str("unexpected end of KeyValues data"),
            ParseError::TooDeep => f.write_str("KeyValues data is nested too deeply"),
            ParseError::UnknownType { kind, offset } => {
                write!(f, "unknown KeyValues type {kind} at offset {offset}")
            }
        }
    }
}

impl std::error::Error for ParseError {}

const MAX_DEPTH: usize = 128;

struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn take<const N: usize>(&mut self) -> Result<[u8; N], ParseError> {
        let chunk =
            self.data.get(self.pos..).and_then(|rest| rest.first_chunk::<N>()).ok_or(ParseError::UnexpectedEnd)?;
        self.pos += N;
        Ok(*chunk)
    }

    fn string(&mut self) -> Result<String, ParseError> {
        let rest = self.data.get(self.pos..).ok_or(ParseError::UnexpectedEnd)?;
        let len = rest.iter().position(|&b| b == 0).ok_or(ParseError::UnexpectedEnd)?;
        self.pos += len + 1;
        Ok(String::from_utf8_lossy(&rest[..len]).into_owned())
    }

    fn wide_string(&mut self) -> Result<String, ParseError> {
        let mut units = Vec::new();
        loop {
            match u16::from_le_bytes(self.take()?) {
                0 => return Ok(String::from_utf16_lossy(&units)),
                unit => units.push(unit),
            }
        }
    }

    fn section(&mut self, depth: usize) -> Result<Map, ParseError> {
        if depth > MAX_DEPTH {
            return Err(ParseError::TooDeep);
        }
        let mut result = Map::new();
        loop {
            let offset = self.pos;
            let [kind] = self.take()?;
            if matches!(kind, 8 | 11) {
                return Ok(result);
            }
            let key = self.string()?.to_lowercase();
            let value = match kind {
                0 => {
                    let section = self.section(depth + 1)?;
                    // Duplicate subsections are merged.
                    if let Some(Value::Map(existing)) = result.get_mut(&key) {
                        existing.extend(section);
                        continue;
                    }
                    Value::Map(section)
                }
                1 => Value::Str(self.string()?),
                2 | 4 => Value::Int(i32::from_le_bytes(self.take()?).into()),
                3 => Value::Float(f32::from_le_bytes(self.take()?).into()),
                5 => Value::Str(self.wide_string()?),
                6 => Value::Int(u32::from_le_bytes(self.take()?).into()),
                7 => Value::UInt(u64::from_le_bytes(self.take()?)),
                10 => Value::Int(i64::from_le_bytes(self.take()?)),
                _ => return Err(ParseError::UnknownType { kind, offset }),
            };
            result.insert(key, value);
        }
    }
}

/// Parses one KeyValues section starting at `offset`. Returns it with the offset after its end marker.
pub fn parse_binary(data: &[u8], offset: usize) -> Result<(Map, usize), ParseError> {
    let mut reader = Reader { data, pos: offset };
    let map = reader.section(0)?;
    Ok((map, reader.pos))
}

pub fn load_binary(path: &Path) -> io::Result<Map> {
    let (root, _) = parse_binary(&fs::read(path)?, 0).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    Ok(root)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::{dumps, kv};

    #[test]
    fn roundtrip_nested() {
        let root = kv!({"620": {"stats": {"1": {"name": "x"}}, "gamename": "Portal"}});
        let data = dumps(&root);
        assert_eq!(parse_binary(&data, 0), Ok((root, data.len())));
    }

    #[test]
    fn keys_are_lowercased() {
        let (root, _) = parse_binary(&dumps(&kv!({"Display": {"Name": "A"}})), 0).unwrap();
        assert_eq!(root, kv!({"display": {"name": "A"}}));
    }

    #[test]
    fn numbers() {
        let root = kv!({"i": -5, "f": 1.5, "q": 76561198000000000u64});
        assert_eq!(parse_binary(&dumps(&root), 0).unwrap().0, root);
    }

    #[test]
    fn wide_strings() {
        let (root, _) = parse_binary(b"\x05k\0h\0i\0\0\0\x08", 0).unwrap();
        assert_eq!(root, kv!({"k": "hi"}));
    }

    #[test]
    fn duplicate_subsections_merge() {
        let data = b"\x00bits\x00\x01a\x00x\x00\x08\x00bits\x00\x01b\x00y\x00\x08\x08";
        assert_eq!(parse_binary(data, 0).unwrap().0, kv!({"bits": {"a": "x", "b": "y"}}));
    }

    #[test]
    fn unknown_type_is_an_error() {
        assert_eq!(parse_binary(b"\x63key\x00\x08", 0), Err(ParseError::UnknownType { kind: 0x63, offset: 0 }));
    }

    #[test]
    fn truncated_data_is_an_error() {
        let data = dumps(&kv!({"a": {"b": 1, "c": "text"}}));
        for len in 0..data.len() {
            assert_eq!(parse_binary(&data[..len], 0), Err(ParseError::UnexpectedEnd), "cut at {len}");
        }
    }

    #[test]
    fn runaway_nesting_is_an_error() {
        assert_eq!(parse_binary(&b"\x00a\x00".repeat(100_000), 0), Err(ParseError::TooDeep));
    }
}
