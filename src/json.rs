//! A small JSON reader (std only) for the places wisp reads JSON it did not write: the release
//! list (`update`), what a page hands back (`userscripts`, `sharing`), a shared profile and
//! cookie files (`share`), and the account's records (`record`). `userscripts::js_string` is valid JSON.

use crate::userscripts::js_string;

#[derive(Clone, Debug, PartialEq)]
pub enum Json {
    Str(String),
    Obj(Vec<(String, Json)>),
    Arr(Vec<Json>),
    Num(f64),
    Bool(bool),
    Null,
}

impl Json {
    pub fn get(&self, key: &str) -> Option<&Json> {
        match self {
            Json::Obj(pairs) => pairs.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }

    pub fn str(&self) -> Option<&str> {
        match self {
            Json::Str(s) => Some(s),
            _ => None,
        }
    }

    pub fn arr(&self) -> Option<&[Json]> {
        match self {
            Json::Arr(a) => Some(a),
            _ => None,
        }
    }

    pub fn num(&self) -> Option<f64> {
        match self {
            Json::Num(n) => Some(*n),
            _ => None,
        }
    }

    pub fn bool(&self) -> Option<bool> {
        match self {
            Json::Bool(b) => Some(*b),
            _ => None,
        }
    }
}

/// Parse one JSON value; anything after it but white space is an error.
pub fn parse(text: &str) -> Option<Json> {
    let mut p = Parser { s: text.as_bytes(), i: 0, text };
    let v = p.value(0)?;
    p.ws();
    (p.i == p.s.len()).then_some(v)
}

/// The members of the JSON object in `text`, each value as the piece of text it is, so that one that
/// is not understood can be written back unchanged.
pub fn members(text: &str) -> Option<Vec<(String, &str)>> {
    let mut p = Parser { s: text.as_bytes(), i: 0, text };
    let mut all = Vec::new();
    if !p.eat(b'{') {
        return None;
    }
    if !p.eat(b'}') {
        loop {
            p.ws();
            let key = p.string()?;
            if !p.eat(b':') {
                return None;
            }
            p.ws();
            let start = p.i;
            p.value(1)?;
            all.push((key, &text[start..p.i]));
            if p.eat(b'}') {
                break;
            }
            if !p.eat(b',') {
                return None;
            }
        }
    }
    p.ws();
    (p.i == p.s.len()).then_some(all)
}

/// `value` as JSON text. Equal values give equal text.
pub fn write(value: &Json) -> String {
    let list = |items: Vec<String>| items.join(",");
    match value {
        Json::Str(s) => js_string(s),
        Json::Obj(pairs) => format!("{{{}}}", list(pairs.iter().map(|(k, v)| format!("{}:{}", js_string(k), write(v))).collect())),
        Json::Arr(items) => format!("[{}]", list(items.iter().map(write).collect())),
        // "inf" is no JSON; a number too big to hold reads as the same one again.
        Json::Num(n) if n.is_infinite() => if *n > 0.0 { "1e999" } else { "-1e999" }.to_string(),
        Json::Num(n) => n.to_string(),
        Json::Bool(b) => b.to_string(),
        Json::Null => "null".to_string(),
    }
}

struct Parser<'a> {
    s: &'a [u8],
    i: usize,
    text: &'a str,
}

impl Parser<'_> {
    fn ws(&mut self) {
        while self.s.get(self.i).is_some_and(|c| matches!(c, b' ' | b'\t' | b'\n' | b'\r')) {
            self.i += 1;
        }
    }

    fn eat(&mut self, c: u8) -> bool {
        self.ws();
        let hit = self.s.get(self.i) == Some(&c);
        self.i += usize::from(hit);
        hit
    }

    fn value(&mut self, depth: u32) -> Option<Json> {
        if depth > 32 {
            return None;
        }
        self.ws();
        match *self.s.get(self.i)? {
            b'"' => self.string().map(Json::Str),
            b'{' => {
                self.i += 1;
                let mut pairs = Vec::new();
                if self.eat(b'}') {
                    return Some(Json::Obj(pairs));
                }
                loop {
                    self.ws();
                    let key = self.string()?;
                    if !self.eat(b':') {
                        return None;
                    }
                    pairs.push((key, self.value(depth + 1)?));
                    if self.eat(b'}') {
                        return Some(Json::Obj(pairs));
                    }
                    if !self.eat(b',') {
                        return None;
                    }
                }
            }
            b'[' => {
                self.i += 1;
                let mut items = Vec::new();
                if self.eat(b']') {
                    return Some(Json::Arr(items));
                }
                loop {
                    items.push(self.value(depth + 1)?);
                    if self.eat(b']') {
                        return Some(Json::Arr(items));
                    }
                    if !self.eat(b',') {
                        return None;
                    }
                }
            }
            _ => {
                let start = self.i;
                while self.s.get(self.i).is_some_and(|c| !matches!(c, b',' | b'}' | b']' | b' ' | b'\t' | b'\n' | b'\r')) {
                    self.i += 1;
                }
                match &self.text[start..self.i] {
                    "true" => Some(Json::Bool(true)),
                    "false" => Some(Json::Bool(false)),
                    "null" => Some(Json::Null),
                    // Not "inf" or "NaN", which Rust would read as numbers too.
                    word if word.starts_with(|c: char| c == '-' || c.is_ascii_digit()) => word.parse().ok().map(Json::Num),
                    _ => None,
                }
            }
        }
    }

    fn hex4(&mut self) -> Option<u32> {
        let h = self.text.get(self.i..self.i + 4)?;
        self.i += 4;
        u32::from_str_radix(h, 16).ok()
    }

    fn string(&mut self) -> Option<String> {
        if self.s.get(self.i) != Some(&b'"') {
            return None;
        }
        self.i += 1;
        let mut out = String::new();
        loop {
            let c = self.text[self.i..].chars().next()?;
            self.i += c.len_utf8();
            match c {
                '"' => return Some(out),
                '\\' => {
                    let e = *self.s.get(self.i)?;
                    self.i += 1;
                    match e {
                        b'"' => out.push('"'),
                        b'\\' => out.push('\\'),
                        b'/' => out.push('/'),
                        b'b' => out.push('\u{8}'),
                        b'f' => out.push('\u{c}'),
                        b'n' => out.push('\n'),
                        b'r' => out.push('\r'),
                        b't' => out.push('\t'),
                        b'u' => {
                            let hi = self.hex4()?;
                            let code = if (0xD800..0xDC00).contains(&hi) && self.text[self.i..].starts_with("\\u") {
                                self.i += 2;
                                let lo = self.hex4()?;
                                if (0xDC00..0xE000).contains(&lo) {
                                    0x10000 + ((hi - 0xD800) << 10) + (lo - 0xDC00)
                                } else {
                                    // Half a pair on its own: sites keep packed data like this in
                                    // their storage. It becomes a mark; what follows is read as usual.
                                    self.i -= 6;
                                    hi
                                }
                            } else {
                                hi
                            };
                            out.push(char::from_u32(code).unwrap_or('\u{fffd}'));
                        }
                        _ => return None,
                    }
                }
                c if (c as u32) < 0x20 => return None,
                c => out.push(c),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_objects_arrays_and_escapes() {
        let v = parse(r#" {"a":"x\ny\u00e9\ud83d\ude00\"","b":[1,true,null,"s"],"c":{"d":2.5e3}} "#).unwrap();
        assert_eq!(v.get("a").unwrap().str(), Some("x\nyé😀\""));
        assert_eq!(v.get("b").unwrap().arr().unwrap().len(), 4);
        assert_eq!(v.get("c").unwrap().get("d"), Some(&Json::Num(2500.0)));
        assert_eq!(v.get("b").unwrap().arr().unwrap()[1].bool(), Some(true));
        assert_eq!(v.get("b").unwrap().arr().unwrap()[2], Json::Null);
        assert!(v.get("zzz").is_none());
        assert_eq!(parse(r#""\ud83dx\ud83d\u0041""#).unwrap().str(), Some("\u{fffd}x\u{fffd}A"), "half a pair");
    }

    #[test]
    fn members_keep_their_text_to_the_letter() {
        let text = r#" { "a" : 12345678901234567890.10 , "b\u0041":{"x": [1, "é,}\"" ]} ,"c":null } "#;
        assert_eq!(members(text).unwrap(), [("a".to_string(), "12345678901234567890.10"), ("bA".to_string(), r#"{"x": [1, "é,}\"" ]}"#), ("c".to_string(), "null")]);
        assert_eq!(members("{}").unwrap(), []);
        for bad in ["", "[]", "1", "{\"a\":1", "{\"a\":1}x", "{\"a\":1,}"] {
            assert!(members(bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn what_is_written_reads_back() {
        let v = parse(r#"{"a":[1,-2.5,true,null,"x\"<\n\u0001é"],"b":{},"c":[]}"#).unwrap();
        assert_eq!(parse(&write(&v)), Some(v));
        assert_eq!(write(&parse(r#"[ 1.0, "\/" ]"#).unwrap()), r#"[1,"/"]"#);
    }

    #[test]
    fn a_number_too_big_to_hold_still_writes_as_json() {
        let v = parse("[1e999,-1e999]").unwrap();
        assert_eq!(parse(&write(&v)), Some(v));
    }

    #[test]
    fn refuses_bad_json() {
        for bad in ["", "{", "{\"a\"}", "[1,]", "\"x", "{\"a\":1} x", "nope", "\"\\q\"", "\"a\nb\"", "inf", "NaN"] {
            assert!(parse(bad).is_none(), "{bad:?}");
        }
        assert!(parse(&"[".repeat(100)).is_none(), "depth is capped");
    }
}
