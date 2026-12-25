// SPDX-License-Identifier: BSD-2-Clause
//! A JSON reader (RFC 8259) for `pkg`'s catalogues.

use crate::util::Result;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Value {
    Null,
    Bool(bool),
    /// As written: the catalogues have integers only.
    Number(String),
    String(String),
    Array(Vec<Value>),
    /// In the order written.
    Object(Vec<(String, Value)>),
}

impl Value {
    pub(crate) fn get(&self, key: &str) -> Option<&Value> {
        self.members()
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v)
    }

    pub(crate) fn text(&self) -> Option<&str> {
        match self {
            Self::String(s) => Some(s),
            _ => None,
        }
    }

    pub(crate) fn number(&self) -> Option<u64> {
        match self {
            Self::Number(n) => n.parse().ok(),
            _ => None,
        }
    }

    /// An object's members; none of anything else.
    pub(crate) fn members(&self) -> &[(String, Value)] {
        match self {
            Self::Object(m) => m,
            _ => &[],
        }
    }
}

/// The one value `text` holds.
pub(crate) fn parse(text: &str) -> Result<Value> {
    let mut p = Parser { text, at: 0 };
    let v = p.value(0)?;
    p.space();
    if p.at != text.len() {
        return p.fail("more after the value");
    }
    Ok(v)
}

/// Arrays and objects within each other.
const DEPTH: usize = 64;

struct Parser<'a> {
    text: &'a str,
    at: usize,
}

impl Parser<'_> {
    fn fail<T>(&self, what: &str) -> Result<T> {
        Err(format!("JSON: {what} at byte {}", self.at).into())
    }

    fn peek(&self) -> Option<u8> {
        self.text.as_bytes().get(self.at).copied()
    }

    fn space(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\t' | b'\n' | b'\r')) {
            self.at += 1;
        }
    }

    fn eat(&mut self, token: &str) -> bool {
        let found = self.text.as_bytes()[self.at..].starts_with(token.as_bytes());
        if found {
            self.at += token.len();
        }
        found
    }

    fn value(&mut self, depth: usize) -> Result<Value> {
        if depth > DEPTH {
            return self.fail("too deep");
        }
        self.space();
        match self.peek() {
            Some(b'{') => {
                let mut members = Vec::new();
                self.list(b'}', |p| {
                    p.space();
                    let key = p.string()?;
                    p.space();
                    if !p.eat(":") {
                        return p.fail("no `:`");
                    }
                    members.push((key, p.value(depth + 1)?));
                    Ok(())
                })?;
                Ok(Value::Object(members))
            }
            Some(b'[') => {
                let mut items = Vec::new();
                self.list(b']', |p| {
                    items.push(p.value(depth + 1)?);
                    Ok(())
                })?;
                Ok(Value::Array(items))
            }
            Some(b'"') => Ok(Value::String(self.string()?)),
            Some(b'-' | b'0'..=b'9') => {
                let start = self.at;
                while matches!(
                    self.peek(),
                    Some(b'-' | b'+' | b'.' | b'e' | b'E' | b'0'..=b'9')
                ) {
                    self.at += 1;
                }
                Ok(Value::Number(self.text[start..self.at].to_owned()))
            }
            _ if self.eat("true") => Ok(Value::Bool(true)),
            _ if self.eat("false") => Ok(Value::Bool(false)),
            _ if self.eat("null") => Ok(Value::Null),
            _ => self.fail("no value"),
        }
    }

    /// What is between the bracket here and `end`, with commas between items.
    fn list(&mut self, end: u8, mut item: impl FnMut(&mut Self) -> Result<()>) -> Result<()> {
        self.at += 1;
        self.space();
        if self.peek() == Some(end) {
            self.at += 1;
            return Ok(());
        }
        loop {
            item(self)?;
            self.space();
            match self.peek() {
                Some(b',') => self.at += 1,
                Some(c) if c == end => {
                    self.at += 1;
                    return Ok(());
                }
                _ => return self.fail("no `,` or end"),
            }
        }
    }

    fn string(&mut self) -> Result<String> {
        if !self.eat("\"") {
            return self.fail("no string");
        }
        let mut out = String::new();
        loop {
            // The next of these is a byte of its own in UTF-8.
            let rest = &self.text[self.at..];
            let Some(n) = rest.find(['"', '\\']) else {
                return self.fail("a string without an end");
            };
            out.push_str(&rest[..n]);
            self.at += n + 1;
            if rest.as_bytes()[n] == b'"' {
                return Ok(out);
            }
            let Some(c) = self.peek() else {
                return self.fail("a string without an end");
            };
            self.at += 1;
            out.push(match c {
                b'"' | b'\\' | b'/' => char::from(c),
                b'b' => '\u{8}',
                b'f' => '\u{c}',
                b'n' => '\n',
                b'r' => '\r',
                b't' => '\t',
                b'u' => self.unicode()?,
                _ => return self.fail("no such escape"),
            });
        }
    }

    fn unicode(&mut self) -> Result<char> {
        let high = self.hex()?;
        let code = if (0xD800..0xDC00).contains(&high) {
            if !self.eat("\\u") {
                return self.fail("half a surrogate pair");
            }
            let low = self.hex()?;
            if !(0xDC00..0xE000).contains(&low) {
                return self.fail("half a surrogate pair");
            }
            0x1_0000 + ((high - 0xD800) << 10) + (low - 0xDC00)
        } else {
            high
        };
        char::from_u32(code).map_or_else(|| self.fail("no character"), Ok)
    }

    fn hex(&mut self) -> Result<u32> {
        let digits = self
            .text
            .get(self.at..self.at + 4)
            .filter(|d| d.bytes().all(|b| b.is_ascii_hexdigit()));
        let Some(code) = digits.and_then(|d| u32::from_str_radix(d, 16).ok()) else {
            return self.fail("no four hexadecimal digits");
        };
        self.at += 4;
        Ok(code)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_what_pkg_writes() {
        let v = parse(
            r#"{"name":"a","vital":true,"n":[1, -2],"d":{"x":{"origin":"o\/x"}},"e":{},"z":null}"#,
        )
        .unwrap();
        assert_eq!(v.get("name").and_then(Value::text), Some("a"));
        assert_eq!(v.get("vital"), Some(&Value::Bool(true)));
        let origin = v.get("d").and_then(|d| d.get("x")?.get("origin")?.text());
        assert_eq!(origin, Some("o/x"));
        assert!(v.get("e").unwrap().members().is_empty());
        assert_eq!(
            v.get("n"),
            Some(&Value::Array(vec![
                Value::Number("1".into()),
                Value::Number("-2".into())
            ]))
        );
    }

    #[test]
    fn strings() {
        let s = |t: &str| parse(t).map(|v| v.text().unwrap().to_owned());
        assert_eq!(
            s(r#""a\n\"\\ é \u00e9 \ud83d\ude00""#).unwrap(),
            "a\n\"\\ é é 😀"
        );
        for bad in [
            r#""a"#,
            r#""\"#,
            r#""\x""#,
            r#""\u12"#,
            r#""\ud83d""#,
            r#""\ud83dA""#,
            r#""\u+123""#,
        ] {
            assert!(parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn refuses_what_is_not_json() {
        for bad in [
            "", "{", "[1", "[1,]", "{\"a\"}", "{\"a\":}", "1 2", "tru", "{a:1}",
        ] {
            assert!(parse(bad).is_err(), "{bad}");
        }
        assert!(parse(&"[".repeat(100_000)).is_err());
    }
}
