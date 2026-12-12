//! The bounded CirclePost JSON value domain (CP-0001 Appendix G) and RFC 8785
//! canonicalization (JCS) over it.
//!
//! Strict UTF-8 without a byte order mark, no duplicate member names after
//! unescaping, numbers are canonical nonnegative integers up to 2^53-1, at
//! most 16 nesting levels and at most 128 members or items per container.

use std::collections::BTreeMap;

use crate::encoding::EncodingError;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum JsonValue {
    Null,
    Bool(bool),
    Integer(u64),
    String(String),
    Array(Vec<JsonValue>),
    /// Members by name. Order is irrelevant: JCS sorts by UTF-16 code units.
    Object(BTreeMap<String, JsonValue>),
}

impl JsonValue {
    pub const MAX_SAFE_INTEGER: u64 = 9_007_199_254_740_991;
    pub const MAX_DEPTH: usize = 16;
    pub const MAX_CONTAINER_ENTRIES: usize = 128;

    pub fn get(&self, key: &str) -> Option<&JsonValue> {
        match self {
            JsonValue::Object(m) => m.get(key),
            _ => None,
        }
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            JsonValue::String(s) => Some(s),
            _ => None,
        }
    }

    /// Parses `bytes` strictly (see the module documentation).
    pub fn parse(bytes: &[u8]) -> Result<JsonValue, EncodingError> {
        if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
            return Err(EncodingError::InvalidJson("byte order mark".into()));
        }
        // Rust's UTF-8 validation is RFC 3629 (shortest form, no surrogates, <= U+10FFFF).
        let text = std::str::from_utf8(bytes).map_err(|_| EncodingError::InvalidJson("invalid UTF-8".into()))?;
        let mut p = Parser { s: text.as_bytes(), i: 0 };
        p.ws();
        let v = p.value(1)?;
        p.ws();
        if p.i != p.s.len() {
            return Err(p.fail("trailing data"));
        }
        Ok(v)
    }

    /// RFC 8785 canonical UTF-8 bytes (integers only in this domain).
    pub fn canonical(&self) -> Vec<u8> {
        let mut out = String::new();
        write_jcs(self, &mut out);
        out.into_bytes()
    }
}

/// Parses strictly, then canonicalizes.
pub fn canonicalize(bytes: &[u8]) -> Result<Vec<u8>, EncodingError> {
    Ok(JsonValue::parse(bytes)?.canonical())
}

struct Parser<'a> {
    s: &'a [u8],
    i: usize,
}

impl Parser<'_> {
    fn fail(&self, reason: &str) -> EncodingError {
        EncodingError::InvalidJson(format!("{reason} at {}", self.i))
    }

    fn ws(&mut self) {
        while self.i < self.s.len() && matches!(self.s[self.i], b' ' | b'\t' | b'\n' | b'\r') {
            self.i += 1;
        }
    }

    fn literal(&mut self, lit: &str) -> Result<(), EncodingError> {
        if self.s[self.i..].starts_with(lit.as_bytes()) {
            self.i += lit.len();
            Ok(())
        } else {
            Err(self.fail(&format!("expected {lit}")))
        }
    }

    fn value(&mut self, depth: usize) -> Result<JsonValue, EncodingError> {
        match self.s.get(self.i) {
            None => Err(self.fail("unexpected end")),
            Some(b'{') => self.object(depth),
            Some(b'[') => self.array(depth),
            Some(b'"') => Ok(JsonValue::String(self.string()?)),
            Some(b't') => self.literal("true").map(|_| JsonValue::Bool(true)),
            Some(b'f') => self.literal("false").map(|_| JsonValue::Bool(false)),
            Some(b'n') => self.literal("null").map(|_| JsonValue::Null),
            Some(b'0'..=b'9') => Ok(JsonValue::Integer(self.integer()?)),
            Some(_) => Err(self.fail("unsupported token")),
        }
    }

    fn object(&mut self, depth: usize) -> Result<JsonValue, EncodingError> {
        if depth > JsonValue::MAX_DEPTH {
            return Err(self.fail("nesting too deep"));
        }
        self.i += 1;
        let mut members = BTreeMap::new();
        self.ws();
        if self.s.get(self.i) == Some(&b'}') {
            self.i += 1;
            return Ok(JsonValue::Object(members));
        }
        loop {
            self.ws();
            if self.s.get(self.i) != Some(&b'"') {
                return Err(self.fail("expected name"));
            }
            let name = self.string()?;
            if members.contains_key(&name) {
                return Err(self.fail("duplicate member name"));
            }
            self.ws();
            self.literal(":")?;
            self.ws();
            let v = self.value(depth + 1)?;
            members.insert(name, v);
            if members.len() > JsonValue::MAX_CONTAINER_ENTRIES {
                return Err(self.fail("too many members"));
            }
            self.ws();
            match self.s.get(self.i) {
                Some(b',') => self.i += 1,
                Some(b'}') => {
                    self.i += 1;
                    return Ok(JsonValue::Object(members));
                }
                None => return Err(self.fail("unterminated object")),
                Some(_) => return Err(self.fail("expected , or }")),
            }
        }
    }

    fn array(&mut self, depth: usize) -> Result<JsonValue, EncodingError> {
        if depth > JsonValue::MAX_DEPTH {
            return Err(self.fail("nesting too deep"));
        }
        self.i += 1;
        let mut items = Vec::new();
        self.ws();
        if self.s.get(self.i) == Some(&b']') {
            self.i += 1;
            return Ok(JsonValue::Array(items));
        }
        loop {
            self.ws();
            items.push(self.value(depth + 1)?);
            if items.len() > JsonValue::MAX_CONTAINER_ENTRIES {
                return Err(self.fail("too many items"));
            }
            self.ws();
            match self.s.get(self.i) {
                Some(b',') => self.i += 1,
                Some(b']') => {
                    self.i += 1;
                    return Ok(JsonValue::Array(items));
                }
                None => return Err(self.fail("unterminated array")),
                Some(_) => return Err(self.fail("expected , or ]")),
            }
        }
    }

    fn integer(&mut self) -> Result<u64, EncodingError> {
        let start = self.i;
        while self.i < self.s.len() && self.s[self.i].is_ascii_digit() {
            self.i += 1;
        }
        if matches!(self.s.get(self.i), Some(b'.' | b'e' | b'E')) {
            return Err(self.fail("non-integer number"));
        }
        let digits = &self.s[start..self.i];
        if digits.len() > 1 && digits[0] == b'0' {
            return Err(self.fail("leading zero"));
        }
        if digits.len() > 16 {
            return Err(self.fail("integer out of range"));
        }
        let v = digits.iter().fold(0u64, |a, &c| a * 10 + u64::from(c - b'0'));
        if v > JsonValue::MAX_SAFE_INTEGER {
            return Err(self.fail("integer out of range"));
        }
        Ok(v)
    }

    fn hex4(&mut self) -> Result<u32, EncodingError> {
        let h = self.s.get(self.i..self.i + 4).ok_or_else(|| self.fail("bad escape"))?;
        if !h.iter().all(u8::is_ascii_hexdigit) {
            return Err(self.fail("bad escape"));
        }
        self.i += 4;
        Ok(u32::from_str_radix(std::str::from_utf8(h).unwrap(), 16).unwrap())
    }

    fn string(&mut self) -> Result<String, EncodingError> {
        self.i += 1; // opening quote
        let mut out = String::new();
        loop {
            let start = self.i;
            while self.i < self.s.len() && !matches!(self.s[self.i], b'"' | b'\\') && self.s[self.i] >= 0x20 {
                self.i += 1;
            }
            // The input is valid UTF-8 and we stopped on an ASCII byte.
            out.push_str(std::str::from_utf8(&self.s[start..self.i]).unwrap());
            match self.s.get(self.i) {
                None => return Err(self.fail("unterminated string")),
                Some(b'"') => {
                    self.i += 1;
                    return Ok(out);
                }
                Some(b'\\') => {}
                Some(_) => return Err(self.fail("control character in string")),
            }
            self.i += 1;
            let e = *self.s.get(self.i).ok_or_else(|| self.fail("bad escape"))?;
            self.i += 1;
            match e {
                b'"' => out.push('"'),
                b'\\' => out.push('\\'),
                b'/' => out.push('/'),
                b'b' => out.push('\u{08}'),
                b'f' => out.push('\u{0C}'),
                b'n' => out.push('\n'),
                b'r' => out.push('\r'),
                b't' => out.push('\t'),
                b'u' => {
                    let unit = self.hex4()?;
                    let scalar = if (0xD800..=0xDBFF).contains(&unit) {
                        if !self.s[self.i..].starts_with(b"\\u") {
                            return Err(self.fail("unpaired surrogate"));
                        }
                        self.i += 2;
                        let low = self.hex4()?;
                        if !(0xDC00..=0xDFFF).contains(&low) {
                            return Err(self.fail("unpaired surrogate"));
                        }
                        0x10000 + ((unit - 0xD800) << 10) + (low - 0xDC00)
                    } else {
                        unit
                    };
                    out.push(char::from_u32(scalar).ok_or_else(|| self.fail("unpaired surrogate"))?);
                }
                _ => return Err(self.fail("bad escape")),
            }
        }
    }
}

fn write_jcs(v: &JsonValue, out: &mut String) {
    match v {
        JsonValue::Null => out.push_str("null"),
        JsonValue::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        JsonValue::Integer(i) => out.push_str(&i.to_string()),
        JsonValue::String(s) => write_string(s, out),
        JsonValue::Array(items) => {
            out.push('[');
            for (k, item) in items.iter().enumerate() {
                if k > 0 {
                    out.push(',');
                }
                write_jcs(item, out);
            }
            out.push(']');
        }
        JsonValue::Object(members) => {
            // RFC 8785 §3.2.3: sort by UTF-16 code units.
            let mut keys: Vec<&String> = members.keys().collect();
            keys.sort_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
            out.push('{');
            for (k, key) in keys.iter().enumerate() {
                if k > 0 {
                    out.push(',');
                }
                write_string(key, out);
                out.push(':');
                write_jcs(&members[*key], out);
            }
            out.push('}');
        }
    }
}

fn write_string(s: &str, out: &mut String) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{08}' => out.push_str("\\b"),
            '\u{0C}' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
}
