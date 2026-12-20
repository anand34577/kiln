//! GDB's machine interface: one record per line.

/// A value in a record: text, named fields, or a list.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Value {
    Text(String),
    Fields(Vec<(String, Value)>),
    List(Vec<Value>),
}

impl Value {
    pub fn get(&self, name: &str) -> Option<&Value> {
        match self {
            Self::Fields(fields) => fields
                .iter()
                .find(|(field, _)| field == name)
                .map(|(_, value)| value),
            _ => None,
        }
    }

    pub fn text(&self, name: &str) -> Option<&str> {
        match self.get(name)? {
            Self::Text(text) => Some(text),
            _ => None,
        }
    }

    pub fn list(&self, name: &str) -> &[Value] {
        match self.get(name) {
            Some(Self::List(list)) => list,
            _ => &[],
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Record {
    /// The answer to a command: its number, `done`, `running`, `error` and so
    /// on, and what came with it.
    Result(Option<u64>, String, Value),
    /// Something happened by itself, such as `stopped`.
    Event(String, Value),
    /// Text for people.
    Console(String),
    /// A prompt, or a line this interface does not need.
    Other,
}

pub fn parse(line: &str) -> Record {
    let line = line.trim_end_matches(['\r', '\n']);
    let digits = line.bytes().take_while(u8::is_ascii_digit).count();
    let token = line[..digits].parse().ok();
    let rest = &line[digits..];
    let mut reader = Reader {
        text: rest.get(1..).unwrap_or_default(),
    };
    match rest.as_bytes().first() {
        Some(b'^') => {
            let (name, fields) = reader.named();
            Record::Result(token, name, fields)
        }
        Some(b'*' | b'=') => {
            let (name, fields) = reader.named();
            Record::Event(name, fields)
        }
        Some(b'~' | b'&' | b'@') => reader.string().map_or(Record::Other, Record::Console),
        _ => Record::Other,
    }
}

struct Reader<'a> {
    text: &'a str,
}

impl Reader<'_> {
    fn named(&mut self) -> (String, Value) {
        let end = self.text.find(',').unwrap_or(self.text.len());
        let name = self.text[..end].to_owned();
        self.text = &self.text[end..];
        let mut fields = Vec::new();
        while self.take(',') {
            match self.field() {
                Some(field) => fields.push(field),
                None => break,
            }
        }
        (name, Value::Fields(fields))
    }

    fn take(&mut self, expected: char) -> bool {
        match self.text.strip_prefix(expected) {
            Some(rest) => {
                self.text = rest;
                true
            }
            None => false,
        }
    }

    fn field(&mut self) -> Option<(String, Value)> {
        let end = self
            .text
            .find(|c: char| !c.is_ascii_alphanumeric() && c != '-' && c != '_')?;
        let name = self.text[..end].to_owned();
        self.text = self.text[end..].strip_prefix('=')?;
        Some((name, self.value()?))
    }

    fn value(&mut self) -> Option<Value> {
        match self.text.chars().next()? {
            '"' => self.string().map(Value::Text),
            '{' => {
                self.take('{');
                let mut fields = Vec::new();
                while !self.take('}') {
                    fields.push(self.field()?);
                    self.take(',');
                }
                Some(Value::Fields(fields))
            }
            '[' => {
                self.take('[');
                let mut items = Vec::new();
                while !self.take(']') {
                    // Items may carry a name that says what they are.
                    items.push(if self.text.starts_with(['"', '{', '[']) {
                        self.value()?
                    } else {
                        self.field()?.1
                    });
                    self.take(',');
                }
                Some(Value::List(items))
            }
            _ => None,
        }
    }

    fn string(&mut self) -> Option<String> {
        let body = self.text.strip_prefix('"')?;
        let mut bytes = Vec::new();
        let mut characters = body.char_indices();
        while let Some((at, character)) = characters.next() {
            match character {
                '"' => {
                    self.text = &body[at + 1..];
                    return Some(String::from_utf8_lossy(&bytes).into_owned());
                }
                '\\' => match characters.next()?.1 {
                    'n' => bytes.push(b'\n'),
                    't' => bytes.push(b'\t'),
                    'r' => bytes.push(b'\r'),
                    // Bytes outside ASCII arrive as three octal digits.
                    first @ '0'..='3' => {
                        let mut value = first as u32 - 48;
                        for _ in 0..2 {
                            value = value * 8 + characters.next()?.1.to_digit(8)?;
                        }
                        bytes.push(value as u8);
                    }
                    other => bytes.extend(other.encode_utf8(&mut [0; 4]).bytes()),
                },
                other => bytes.extend(other.encode_utf8(&mut [0; 4]).bytes()),
            }
        }
        None
    }
}

/// Text as a quoted argument.
pub fn quote(text: &str) -> String {
    let mut quoted = String::from('"');
    for character in text.chars() {
        match character {
            '"' | '\\' => {
                quoted.push('\\');
                quoted.push(character);
            }
            // A command is one line.
            '\n' | '\r' => quoted.push(' '),
            _ => quoted.push(character),
        }
    }
    quoted.push('"');
    quoted
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn records_are_read_with_nesting_and_escapes() {
        let line = r#"12^done,stack=[frame={level="0",file="C:\\a b\\x.ino"},frame={level="1"}],n="q\"\303\251\n""#;
        let Record::Result(Some(12), state, fields) = parse(line) else {
            panic!("{:?}", parse(line));
        };
        assert_eq!(state, "done");
        assert_eq!(fields.list("stack")[0].text("file"), Some("C:\\a b\\x.ino"));
        assert_eq!(fields.list("stack")[1].text("level"), Some("1"));
        assert_eq!(fields.text("n"), Some("q\"é\n"));
        assert_eq!(parse("~\"hi\\n\""), Record::Console("hi\n".into()));
        assert_eq!(parse("(gdb) "), Record::Other);
        assert!(
            matches!(parse("*running,thread-id=\"all\""), Record::Event(name, _) if name == "running")
        );
    }

    #[test]
    fn broken_lines_do_not_panic() {
        for line in [
            "^",
            "^done,",
            "^done,a={",
            "*stopped,x=[",
            "~\"\\",
            "é",
            "7",
            "^done,é=\"x\"",
        ] {
            parse(line);
        }
    }

    #[test]
    fn arguments_stay_on_one_line() {
        assert_eq!(
            quote("a \"b\"\\\n-gdb-exit"),
            "\"a \\\"b\\\"\\\\ -gdb-exit\""
        );
    }
}
