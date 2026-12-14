//! Ruby Marshal 4.8 decoder and encoder over a plain value tree.
//!
//! Object links (`@`) are resolved by cloning the referenced value, which
//! suits the tree-shaped data files RGSS games use. A link back into an
//! object that is still being read (a true cycle) resolves to `Nil`.
//!
//! [`dump`] writes the tree back. Shared values are written expanded (no
//! `@` links), strings that are valid UTF-8 are tagged as UTF-8 and other
//! strings are written as binary, and integers use the same fixnum/bignum
//! split Ruby itself uses.

use crate::{err, Result};

#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Nil,
    Bool(bool),
    Int(i64),
    Float(f64),
    /// Arbitrary-size integer: sign and little-endian magnitude bytes.
    BigInt { negative: bool, magnitude: Vec<u8> },
    /// Ruby strings are byte strings; encoding is not tracked.
    Str(Vec<u8>),
    Symbol(String),
    Array(Vec<Value>),
    Hash(Vec<(Value, Value)>),
    Object { class: String, ivars: Vec<(String, Value)> },
    /// Classes with a custom binary dump (`Table`, `Color`, `Tone`, `Rect`).
    UserData { class: String, data: Vec<u8> },
    Class(String),
}

impl Value {
    pub fn as_array(&self) -> Option<&[Value]> {
        match self {
            Value::Array(a) => Some(a),
            _ => None,
        }
    }
    pub fn as_bytes(&self) -> Option<&[u8]> {
        match self {
            Value::Str(s) => Some(s),
            _ => None,
        }
    }
    pub fn as_int(&self) -> Option<i64> {
        match self {
            Value::Int(i) => Some(*i),
            _ => None,
        }
    }
    /// Instance variable lookup by name, including the leading `@`.
    pub fn ivar(&self, name: &str) -> Option<&Value> {
        match self {
            Value::Object { ivars, .. } => ivars.iter().find(|(k, _)| k == name).map(|(_, v)| v),
            _ => None,
        }
    }
    /// Mutable instance variable lookup by name, including the leading `@`.
    pub fn ivar_mut(&mut self, name: &str) -> Option<&mut Value> {
        match self {
            Value::Object { ivars, .. } => ivars.iter_mut().find(|(k, _)| k == name).map(|(_, v)| v),
            _ => None,
        }
    }
    /// Replaces an instance variable, appending it if the object lacks it.
    /// Returns false (and changes nothing) when `self` is not an object.
    pub fn set_ivar(&mut self, name: &str, value: Value) -> bool {
        match self {
            Value::Object { ivars, .. } => {
                match ivars.iter_mut().find(|(k, _)| k == name) {
                    Some((_, v)) => *v = value,
                    None => ivars.push((name.to_string(), value)),
                }
                true
            }
            _ => false,
        }
    }
}

pub fn load(data: &[u8]) -> Result<Value> {
    if data.len() < 2 || data[0] != 4 || data[1] != 8 {
        return err("not Marshal 4.8 data");
    }
    let mut d = Decoder { data, pos: 2, symbols: Vec::new(), objects: Vec::new(), depth: 0 };
    d.value()
}

struct Decoder<'a> {
    data: &'a [u8],
    pos: usize,
    symbols: Vec<String>,
    objects: Vec<Value>,
    depth: u32,
}

impl Decoder<'_> {
    fn byte(&mut self) -> Result<u8> {
        let b = *self.data.get(self.pos).ok_or(crate::Error("unexpected end of data".into()))?;
        self.pos += 1;
        Ok(b)
    }

    fn take(&mut self, n: usize) -> Result<&[u8]> {
        let end = self.pos.checked_add(n).filter(|&e| e <= self.data.len());
        let Some(end) = end else { return err("unexpected end of data") };
        let s = &self.data[self.pos..end];
        self.pos = end;
        Ok(s)
    }

    fn int(&mut self) -> Result<i64> {
        let c = self.byte()? as i8;
        Ok(match c {
            0 => 0,
            1..=4 => {
                let mut v = 0i64;
                for i in 0..c {
                    v |= (self.byte()? as i64) << (8 * i);
                }
                v
            }
            -4..=-1 => {
                let mut v = -1i64;
                for i in 0..-c {
                    v &= !(0xff << (8 * i));
                    v |= (self.byte()? as i64) << (8 * i);
                }
                v
            }
            _ if c > 0 => c as i64 - 5,
            _ => c as i64 + 5,
        })
    }

    fn len(&mut self) -> Result<usize> {
        usize::try_from(self.int()?).or_else(|_| err("negative length"))
    }

    fn bytes(&mut self) -> Result<Vec<u8>> {
        let n = self.len()?;
        Ok(self.take(n)?.to_vec())
    }

    fn symbol(&mut self) -> Result<String> {
        match self.byte()? {
            b'I' => {
                // A non-ASCII symbol carries its encoding as an ivar.
                let s = self.symbol()?;
                self.pairs()?;
                Ok(s)
            }
            b':' => {
                let s = String::from_utf8_lossy(&self.bytes()?).into_owned();
                self.symbols.push(s.clone());
                Ok(s)
            }
            b';' => {
                let i = self.len()?;
                self.symbols.get(i).cloned().ok_or(crate::Error("bad symbol link".into()))
            }
            t => err(format!("expected symbol, found type {:?}", t as char)),
        }
    }

    fn register(&mut self, v: Value) -> Value {
        self.objects.push(v.clone());
        v
    }

    fn reserve(&mut self) -> usize {
        self.objects.push(Value::Nil);
        self.objects.len() - 1
    }

    fn fill(&mut self, slot: usize, v: Value) -> Value {
        self.objects[slot] = v.clone();
        v
    }

    fn pairs(&mut self) -> Result<Vec<(String, Value)>> {
        let n = self.len()?;
        let mut out = Vec::with_capacity(n.min(1024));
        for _ in 0..n {
            let k = self.symbol()?;
            out.push((k, self.value()?));
        }
        Ok(out)
    }

    fn value(&mut self) -> Result<Value> {
        self.depth += 1;
        if self.depth > 512 {
            return err("data nested too deeply");
        }
        let v = self.value_inner();
        self.depth -= 1;
        v
    }

    fn value_inner(&mut self) -> Result<Value> {
        let tag = self.byte()?;
        Ok(match tag {
            b'0' => Value::Nil,
            b'T' => Value::Bool(true),
            b'F' => Value::Bool(false),
            b'i' => Value::Int(self.int()?),
            b':' | b';' => {
                self.pos -= 1;
                Value::Symbol(self.symbol()?)
            }
            b'@' => {
                let i = self.len()?;
                self.objects.get(i).cloned().ok_or(crate::Error("bad object link".into()))?
            }
            b'"' => {
                let s = self.bytes()?;
                self.register(Value::Str(s))
            }
            b'/' => {
                let s = self.bytes()?;
                self.byte()?; // options
                self.register(Value::Str(s))
            }
            b'f' => {
                let raw = self.bytes()?;
                let text = raw.split(|&b| b == 0).next().unwrap_or(&[]);
                let f = match text {
                    b"inf" => f64::INFINITY,
                    b"-inf" => f64::NEG_INFINITY,
                    b"nan" => f64::NAN,
                    t => std::str::from_utf8(t)
                        .ok()
                        .and_then(|s| s.parse().ok())
                        .ok_or(crate::Error("bad float".into()))?,
                };
                self.register(Value::Float(f))
            }
            b'l' => {
                let negative = self.byte()? == b'-';
                let words = self.len()?;
                let mut magnitude = self.take(words.checked_mul(2).ok_or(crate::Error("bad bignum".into()))?)?.to_vec();
                while magnitude.last() == Some(&0) {
                    magnitude.pop();
                }
                // Ruby normalises bignums that fit a machine integer; so do we.
                let v = match small_bignum(negative, &magnitude) {
                    Some(i) => Value::Int(i),
                    None => Value::BigInt { negative, magnitude },
                };
                self.register(v)
            }
            b'[' => {
                let slot = self.reserve();
                let n = self.len()?;
                let mut items = Vec::with_capacity(n.min(4096));
                for _ in 0..n {
                    items.push(self.value()?);
                }
                self.fill(slot, Value::Array(items))
            }
            b'{' | b'}' => {
                let slot = self.reserve();
                let n = self.len()?;
                let mut items = Vec::with_capacity(n.min(4096));
                for _ in 0..n {
                    let k = self.value()?;
                    items.push((k, self.value()?));
                }
                if tag == b'}' {
                    self.value()?; // default value, not kept
                }
                self.fill(slot, Value::Hash(items))
            }
            b'o' | b'S' => {
                let slot = self.reserve();
                let class = self.symbol()?;
                let ivars = self.pairs()?;
                self.fill(slot, Value::Object { class, ivars })
            }
            b'u' => {
                let class = self.symbol()?;
                let data = self.bytes()?;
                self.register(Value::UserData { class, data })
            }
            b'U' => {
                let slot = self.reserve();
                let class = self.symbol()?;
                let inner = self.value()?;
                self.fill(slot, Value::Object { class, ivars: vec![("@marshal".into(), inner)] })
            }
            b'c' | b'm' | b'M' => {
                let name = String::from_utf8_lossy(&self.bytes()?).into_owned();
                self.register(Value::Class(name))
            }
            b'I' => {
                let inner = self.value()?;
                let extra = self.pairs()?;
                match inner {
                    Value::Object { class, mut ivars } => {
                        ivars.extend(extra);
                        Value::Object { class, ivars }
                    }
                    other => other, // string encoding and similar: not tracked
                }
            }
            b'e' | b'C' => {
                self.symbol()?; // module or subclass name, not kept
                self.value()?
            }
            t => return err(format!("unsupported Marshal type {:?} at {}", t as char, self.pos - 1)),
        })
    }
}

/// The value of a bignum if it fits an i64.
fn small_bignum(negative: bool, magnitude: &[u8]) -> Option<i64> {
    if magnitude.len() > 8 {
        return None;
    }
    let mut m = 0u64;
    for (i, b) in magnitude.iter().enumerate() {
        m |= (*b as u64) << (8 * i);
    }
    if negative {
        if m <= 1u64 << 63 {
            Some((m as i128).wrapping_neg() as i64)
        } else {
            None
        }
    } else {
        i64::try_from(m).ok()
    }
}

/// Encodes a value tree as Ruby Marshal 4.8.
pub fn dump(value: &Value) -> Vec<u8> {
    let mut e = Encoder { out: vec![4, 8], symbols: std::collections::HashMap::new() };
    e.value(value);
    e.out
}

struct Encoder {
    out: Vec<u8>,
    symbols: std::collections::HashMap<String, usize>,
}

/// Ruby writes an Integer as a fixnum (`i`) only when it fits 31 bits.
const FIX_MIN: i64 = -(1 << 30);
const FIX_MAX: i64 = (1 << 30) - 1;

/// Shortest text for `f` that parses back to the same f64, in the forms
/// Ruby's loader accepts (`inf`, `-inf`, `nan`, `0`, `-0`, or strtod syntax).
fn float_text(f: f64) -> String {
    if f.is_nan() {
        "nan".into()
    } else if f.is_infinite() {
        if f > 0.0 { "inf" } else { "-inf" }.into()
    } else if f == 0.0 {
        if f.is_sign_negative() { "-0" } else { "0" }.into()
    } else {
        // Rust's `{}` / `{:e}` print the shortest round-tripping digits.
        let plain = format!("{f}");
        let exp = format!("{f:e}");
        if plain.len() <= exp.len() {
            plain
        } else {
            exp
        }
    }
}

impl Encoder {
    fn long(&mut self, n: i64) {
        match n {
            0 => self.out.push(0),
            1..=122 => self.out.push((n + 5) as u8),
            -123..=-1 => self.out.push((n - 5) as i8 as u8),
            _ => {
                let mut buf = [0u8; 9];
                let mut x = n;
                for i in 1..9 {
                    buf[i] = (x & 0xff) as u8;
                    x >>= 8;
                    if x == 0 {
                        buf[0] = i as u8;
                        break;
                    }
                    if x == -1 {
                        buf[0] = (-(i as i8)) as u8;
                        break;
                    }
                }
                let len = (buf[0] as i8).unsigned_abs() as usize;
                self.out.extend_from_slice(&buf[..=len]);
            }
        }
    }

    fn bytes(&mut self, b: &[u8]) {
        self.long(b.len() as i64);
        self.out.extend_from_slice(b);
    }

    fn symbol(&mut self, name: &str) {
        if let Some(&i) = self.symbols.get(name) {
            self.out.push(b';');
            self.long(i as i64);
            return;
        }
        let tagged = !name.is_ascii();
        if tagged {
            self.out.push(b'I');
        }
        self.out.push(b':');
        self.bytes(name.as_bytes());
        let n = self.symbols.len();
        self.symbols.insert(name.to_string(), n);
        if tagged {
            self.long(1);
            self.symbol("E");
            self.out.push(b'T');
        }
    }

    fn bignum(&mut self, negative: bool, magnitude: &[u8]) {
        let mut m = magnitude.to_vec();
        while m.last() == Some(&0) {
            m.pop();
        }
        if m.len() % 2 == 1 {
            m.push(0);
        }
        self.out.push(b'l');
        self.out.push(if negative { b'-' } else { b'+' });
        self.long((m.len() / 2) as i64);
        self.out.extend_from_slice(&m);
    }

    fn value(&mut self, v: &Value) {
        match v {
            Value::Nil => self.out.push(b'0'),
            Value::Bool(true) => self.out.push(b'T'),
            Value::Bool(false) => self.out.push(b'F'),
            Value::Int(i) if (FIX_MIN..=FIX_MAX).contains(i) => {
                self.out.push(b'i');
                self.long(*i);
            }
            Value::Int(i) => {
                let m = i.unsigned_abs().to_le_bytes();
                self.bignum(*i < 0, &m);
            }
            Value::BigInt { negative, magnitude } => self.bignum(*negative, magnitude),
            Value::Float(f) => {
                self.out.push(b'f');
                self.bytes(float_text(*f).as_bytes());
            }
            Value::Str(s) => {
                if std::str::from_utf8(s).is_ok() {
                    self.out.push(b'I');
                    self.out.push(b'"');
                    self.bytes(s);
                    self.long(1);
                    self.symbol("E");
                    self.out.push(b'T');
                } else {
                    self.out.push(b'"');
                    self.bytes(s);
                }
            }
            Value::Symbol(s) => self.symbol(s),
            Value::Array(items) => {
                self.out.push(b'[');
                self.long(items.len() as i64);
                for i in items {
                    self.value(i);
                }
            }
            Value::Hash(pairs) => {
                self.out.push(b'{');
                self.long(pairs.len() as i64);
                for (k, v) in pairs {
                    self.value(k);
                    self.value(v);
                }
            }
            Value::Object { class, ivars } => {
                self.out.push(b'o');
                self.symbol(class);
                self.long(ivars.len() as i64);
                for (k, v) in ivars {
                    self.symbol(k);
                    self.value(v);
                }
            }
            Value::UserData { class, data } => {
                self.out.push(b'u');
                self.symbol(class);
                self.bytes(data);
            }
            Value::Class(name) => {
                self.out.push(b'c');
                self.bytes(name.as_bytes());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: &str) -> Value {
        Value::Str(v.as_bytes().to_vec())
    }

    #[test]
    fn integers() {
        for (bytes, want) in [
            (&b"\x04\x08i\x00"[..], 0),
            (b"\x04\x08i\x06", 1),
            (b"\x04\x08i\x7f", 122),
            (b"\x04\x08i\x01\x7b", 123),
            (b"\x04\x08i\x02\x2c\x01", 300),
            (b"\x04\x08i\xfa", -1),
            (b"\x04\x08i\x80", -123),
            (b"\x04\x08i\xff\x84", -124),
            (b"\x04\x08i\xfe\xd4\xfe", -300),
            (b"\x04\x08i\x04\xff\xff\xff\x3f", 0x3fff_ffff),
        ] {
            assert_eq!(load(bytes).unwrap(), Value::Int(want), "{bytes:?}");
        }
    }

    #[test]
    fn array_with_encoded_strings_and_link() {
        // Marshal.dump(["ab", "ab".itself]) with a shared string: [s, s]
        let data = b"\x04\x08[\x07I\"\x07ab\x06:\x06ET@\x06";
        assert_eq!(load(data).unwrap(), Value::Array(vec![s("ab"), s("ab")]));
    }

    #[test]
    fn object_with_symbol_link() {
        // Two objects of class P with ivar @x, second reuses both symbols.
        let data = b"\x04\x08[\x07o:\x06P\x06:\x07@xi\x06o;\x00\x06;\x06i\x07";
        let v = load(data).unwrap();
        let a = v.as_array().unwrap();
        assert_eq!(a[0].ivar("@x"), Some(&Value::Int(1)));
        assert_eq!(a[1].ivar("@x"), Some(&Value::Int(2)));
    }

    #[test]
    fn hash_float_userdata() {
        let data = b"\x04\x08{\x06:\x06af\x081.5";
        assert_eq!(
            load(data).unwrap(),
            Value::Hash(vec![(Value::Symbol("a".into()), Value::Float(1.5))])
        );
        let data = b"\x04\x08u:\x0aColor\x07\x01\x02";
        assert_eq!(
            load(data).unwrap(),
            Value::UserData { class: "Color".into(), data: vec![1, 2] }
        );
    }

    #[test]
    fn truncated_input_is_an_error() {
        assert!(load(b"\x04\x08[\x07i\x06").is_err());
        assert!(load(b"\x03\x00").is_err());
    }

    fn obj(class: &str, ivars: Vec<(&str, Value)>) -> Value {
        Value::Object { class: class.into(), ivars: ivars.into_iter().map(|(k, v)| (k.to_string(), v)).collect() }
    }

    fn sample() -> Value {
        let table = Value::UserData { class: "Table".into(), data: vec![3, 0, 0, 0, 1, 0, 0, 0, 0xff, 0x80] };
        let event = obj(
            "RPG::Event",
            vec![
                ("@id", Value::Int(7)),
                ("@name", s("イベント")),
                ("@pages", Value::Array(vec![obj("RPG::Event::Page", vec![("@trigger", Value::Int(3))])])),
            ],
        );
        Value::Array(vec![
            Value::Nil,
            Value::Bool(true),
            Value::Bool(false),
            Value::Int(-300),
            Value::Float(0.1),
            s(""),
            s("héllo"),
            Value::Str(vec![0xff, 0xfe, 0x00]),
            Value::Symbol("sym".into()),
            Value::Symbol("sym".into()),
            Value::Symbol("シンボル".into()),
            Value::Hash(vec![(Value::Int(1), event.clone()), (Value::Symbol("sym".into()), Value::Nil)]),
            event,
            table.clone(),
            table,
            Value::Class("RPG::Map".into()),
            Value::BigInt { negative: false, magnitude: vec![1, 2, 3, 4, 5, 6, 7, 8, 9, 10] },
            Value::BigInt { negative: true, magnitude: vec![0, 0, 0, 0, 0, 0, 0, 0, 1, 0] },
            Value::Array(vec![Value::Array(vec![Value::Hash(vec![])])]),
        ])
    }

    fn canonical(v: Value) -> Value {
        // BigInt magnitudes are kept without trailing zero bytes.
        match v {
            Value::BigInt { negative, mut magnitude } => {
                while magnitude.last() == Some(&0) {
                    magnitude.pop();
                }
                Value::BigInt { negative, magnitude }
            }
            Value::Array(a) => Value::Array(a.into_iter().map(canonical).collect()),
            other => other,
        }
    }

    #[test]
    fn round_trip_every_variant() {
        let v = sample();
        assert_eq!(load(&dump(&v)).unwrap(), canonical(v));
    }

    #[test]
    fn integer_edges_round_trip() {
        let mut list = vec![0i64, 1 << 30, (1 << 30) - 1, -(1 << 30), -(1 << 30) - 1, i64::MAX, i64::MIN, 1 << 40];
        for n in [1i64, 122, 123, 255, 256, 65535, 65536] {
            list.push(n);
            list.push(-n);
        }
        for n in list {
            let bytes = dump(&Value::Int(n));
            assert_eq!(load(&bytes).unwrap(), Value::Int(n), "{n} -> {bytes:?}");
        }
        // Exact encodings match what Ruby writes.
        for (n, want) in [
            (0, &b"i\x00"[..]),
            (1, b"i\x06"),
            (-1, b"i\xfa"),
            (122, b"i\x7f"),
            (-122, b"i\x81"),
            (123, b"i\x01\x7b"),
            (-123, b"i\x80"),
            (-124, b"i\xff\x84"),
            (255, b"i\x01\xff"),
            (-255, b"i\xff\x01"),
            (256, b"i\x02\x00\x01"),
            (-256, b"i\xff\x00"),
            (65535, b"i\x02\xff\xff"),
            (-65535, b"i\xfe\x01\x00"),
            (65536, b"i\x03\x00\x00\x01"),
            (-65536, b"i\xfe\x00\x00"),
            ((1 << 30) - 1, b"i\x04\xff\xff\xff\x3f"),
            (-(1 << 30), b"i\xfc\x00\x00\x00\xc0"),
            (1 << 30, b"l+\x07\x00\x00\x00\x40"),
        ] {
            assert_eq!(&dump(&Value::Int(n))[2..], want, "{n}");
        }
    }

    #[test]
    fn floats_round_trip_exactly() {
        for f in [0.0, -0.0, 1.5, 0.1, -2.5e-300, 1e300, f64::MAX, f64::MIN_POSITIVE, 5e-324, 1.0 / 3.0, f64::INFINITY, f64::NEG_INFINITY] {
            match load(&dump(&Value::Float(f))).unwrap() {
                Value::Float(g) => assert_eq!(g.to_bits(), f.to_bits(), "{f}"),
                other => panic!("{other:?}"),
            }
        }
        assert!(matches!(load(&dump(&Value::Float(f64::NAN))).unwrap(), Value::Float(g) if g.is_nan()));
        assert_eq!(&dump(&Value::Float(-0.0))[2..], b"f\x07-0");
    }

    #[test]
    fn strings_and_symbols_use_ruby_layout() {
        assert_eq!(dump(&s("ab")), b"\x04\x08I\"\x07ab\x06:\x06ET");
        assert_eq!(dump(&Value::Str(vec![0xff])), b"\x04\x08\"\x06\xff");
        let two = Value::Array(vec![s("a"), s("b"), Value::Symbol("E".into())]);
        // The encoding symbol is defined once and linked afterwards.
        assert_eq!(dump(&two), b"\x04\x08[\x08I\"\x06a\x06:\x06ETI\"\x06b\x06;\x00T;\x00");
        let sym = Value::Array(vec![Value::Symbol("é".into()), s("é")]);
        assert_eq!(dump(&sym), b"\x04\x08[\x07I:\x07\xc3\xa9\x06:\x06ETI\"\x07\xc3\xa9\x06;\x06T");
        assert_eq!(load(&dump(&sym)).unwrap(), sym);
    }

    #[test]
    fn ivar_setters() {
        let mut o = obj("P", vec![("@x", Value::Int(1))]);
        assert!(o.set_ivar("@x", Value::Int(2)));
        assert!(o.set_ivar("@y", Value::Nil));
        *o.ivar_mut("@y").unwrap() = Value::Bool(true);
        assert_eq!(o, obj("P", vec![("@x", Value::Int(2)), ("@y", Value::Bool(true))]));
        assert!(!Value::Nil.set_ivar("@x", Value::Nil));
    }

    /// Checks that real Ruby reads our bytes as the expected objects. Skipped
    /// when `ruby` is not on PATH.
    #[test]
    fn ruby_loads_our_output() {
        let probe = std::process::Command::new("ruby").arg("-e").arg("print 1").output();
        if !probe.is_ok_and(|o| o.status.success()) {
            eprintln!("ruby not found; skipping");
            return;
        }
        let dir = std::env::temp_dir().join(format!("rgx-marshal-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("sample.bin");
        let v = Value::Array(vec![
            Value::Nil,
            Value::Bool(true),
            Value::Int(-123),
            Value::Int(1 << 30),
            Value::Int(-(1 << 40)),
            Value::BigInt { negative: false, magnitude: vec![0, 0, 0, 0, 0, 0, 0, 0, 1] },
            Value::Float(0.1),
            Value::Float(-0.0),
            Value::Float(f64::NEG_INFINITY),
            s("héllo"),
            Value::Str(vec![0xff, 0x41]),
            Value::Symbol("sym".into()),
            Value::Symbol("é".into()),
            Value::Hash(vec![(Value::Int(1), s("one")), (Value::Symbol("sym".into()), Value::Array(vec![]))]),
            obj("Pt", vec![("@x", Value::Int(1)), ("@name", s("名前"))]),
            Value::UserData { class: "Color".into(), data: b"\x01\x02\x03".to_vec() },
            Value::Class("Pt".into()),
        ]);
        std::fs::write(&file, dump(&v)).unwrap();
        let script = r##"
class Pt; end
class Color; attr_reader :raw; def self._load(s); c = allocate; c.instance_variable_set(:@raw, s); c; end; end
v = Marshal.load(File.binread(ARGV[0]))
out = v.map do |x|
  case x
  when Pt then "Pt(" + x.instance_variables.map { |k| "#{k}=#{x.instance_variable_get(k).inspect}" }.join(",") + ")"
  when Color then "Color(#{x.raw.bytes.inspect})"
  when String then "#{x.inspect}:#{x.encoding}"
  when Hash then x.map { |k, w| "#{k.inspect}=>#{w.inspect}:#{w.respond_to?(:encoding) ? w.encoding : '-'}" }.join(";")
  when Symbol then "#{x.inspect}:#{x.encoding}"
  else x.inspect
  end
end
print out.join("\n")
"##;
        let out = std::process::Command::new("ruby").arg("-e").arg(script).arg(&file).output().unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        let got = String::from_utf8(out.stdout).unwrap();
        let want = [
            "nil",
            "true",
            "-123",
            "1073741824",
            "-1099511627776",
            "18446744073709551616",
            "0.1",
            "-0.0",
            "-Infinity",
            "\"héllo\":UTF-8",
            "\"\\xFFA\":ASCII-8BIT",
            ":sym:US-ASCII",
            ":é:UTF-8",
            "1=>\"one\":UTF-8;:sym=>[]:-",
            "Pt(@x=1,@name=\"名前\")",
            "Color([1, 2, 3])",
            "Pt",
        ];
        assert_eq!(got.lines().collect::<Vec<_>>(), want);
    }
}
