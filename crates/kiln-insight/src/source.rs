//! Symbols, definitions and references, read straight from the text.
//!
//! This is a careful scan rather than a compiler: it works on a sketch that
//! does not build, and it does not resolve overloads or macros.

use std::sync::LazyLock;

use regex::Regex;
use serde::Serialize;

use crate::SourceFile;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SymbolKind {
    Function,
    Type,
    Variable,
    Macro,
    /// A declaration whose body is somewhere else.
    Declaration,
}

impl SymbolKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Function => "function",
            Self::Type => "type",
            Self::Variable => "variable",
            Self::Macro => "macro",
            Self::Declaration => "declaration",
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct Symbol {
    pub name: String,
    pub kind: SymbolKind,
    pub path: String,
    /// Counted from 1.
    pub line: usize,
    /// The line of code that introduces it.
    pub text: String,
    /// Line of the enclosing class, namespace or type in the same file.
    #[serde(skip)]
    pub parent_line: Option<usize>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct Match {
    pub path: String,
    /// Line and column, counted from 1; the column counts characters.
    pub line: usize,
    pub column: usize,
    pub text: String,
}

/// The text with comments and string contents blanked out. Byte positions and
/// line breaks stay the same, so results map straight back to the source.
pub fn mask(text: &str) -> String {
    #[derive(PartialEq)]
    enum In {
        Code,
        Line,
        Block,
        Quote(u8),
    }
    let bytes = text.as_bytes();
    let mut out = bytes.to_vec();
    let mut state = In::Code;
    let mut i = 0;
    while i < bytes.len() {
        let pair = (bytes[i], bytes.get(i + 1).copied().unwrap_or(0));
        let mut width = 1;
        match state {
            In::Code => match pair {
                (b'/', b'/') => {
                    state = In::Line;
                    out[i] = b' ';
                }
                (b'/', b'*') => {
                    state = In::Block;
                    out[i] = b' ';
                    out[i + 1] = b' ';
                    width = 2;
                }
                // Not the separator in `1'000'000`.
                (b'\'', _) if i > 0 && bytes[i - 1].is_ascii_digit() => {}
                (quote @ (b'"' | b'\''), _) => state = In::Quote(quote),
                _ => {}
            },
            In::Line if pair.0 == b'\n' => state = In::Code,
            In::Block if pair == (b'*', b'/') => {
                state = In::Code;
                out[i] = b' ';
                out[i + 1] = b' ';
                width = 2;
            }
            In::Quote(_) if pair.0 == b'\\' && pair.1 != b'\n' => {
                out[i] = b' ';
                if let Some(next) = out.get_mut(i + 1) {
                    *next = b' ';
                }
                width = 2;
            }
            // A quote that never closes ends with its line.
            In::Quote(quote) if pair.0 == quote || pair.0 == b'\n' => state = In::Code,
            _ if pair.0 != b'\n' => out[i] = b' ',
            _ => {}
        }
        i += width;
    }
    // Only whole characters are blanked or kept, so this cannot lose text.
    String::from_utf8(out).unwrap_or_else(|_| text.to_owned())
}

fn regex(pattern: &str) -> Regex {
    Regex::new(pattern).expect("a fixed pattern")
}

static FUNCTION: LazyLock<Regex> = LazyLock::new(|| {
    regex(
        r"(?m)^[ \t]*((?:[A-Za-z_][\w:<>,]*[\s*&]+)+)([A-Za-z_~][\w:~]*)\s*\(([^;{}()]*(?:\([^()]*\)[^;{}()]*)*)\)\s*(?:const\b\s*)?(?:override\b\s*)?(\{|;)",
    )
});
static TYPE: LazyLock<Regex> = LazyLock::new(|| {
    regex(
        r"(?m)^[ \t]*(?:typedef\s+)?(?:class|struct|enum(?:\s+class)?|union|namespace)\s+([A-Za-z_]\w*)[^;(){}]*\{",
    )
});
static MACRO: LazyLock<Regex> =
    LazyLock::new(|| regex(r"(?m)^[ \t]*#[ \t]*define[ \t]+([A-Za-z_]\w*)"));
static CONSTRUCTOR: LazyLock<Regex> = LazyLock::new(|| {
    regex(
        r"(?m)^[ \t]*(?:explicit[ \t]+|constexpr[ \t]+|virtual[ \t]+)*(~?[A-Za-z_]\w*)\s*\([^;{}()]*\)\s*(?:noexcept\s*)?(?:=[ \t]*(?:default|delete)[ \t]*)?(\{|;|:)",
    )
});
static VARIABLE: LazyLock<Regex> = LazyLock::new(|| {
    regex(
        r"^[ \t]*((?:[A-Za-z_][\w:<>,]*[\s*&]+)+)([A-Za-z_]\w*)\s*(?:\[[^\]]*\]\s*)*(?:=|;|\{|\([^)]*\)\s*;)",
    )
});

const NOT_A_TYPE: &[&str] = &[
    "return",
    "else",
    "new",
    "delete",
    "case",
    "goto",
    "using",
    "typedef",
    "throw",
    "if",
    "for",
    "while",
    "switch",
    "do",
    "class",
    "struct",
    "enum",
    "union",
    "namespace",
    "template",
    "extern",
];

fn starts_statement(types: &str) -> bool {
    types
        .split_whitespace()
        .any(|word| NOT_A_TYPE.contains(&word))
}

/// Everything a file defines at file, class or namespace level, in order.
pub fn symbols(file: &SourceFile) -> Vec<Symbol> {
    let masked = mask(&file.text);
    let starts: Vec<usize> = std::iter::once(0)
        .chain(masked.match_indices('\n').map(|(at, _)| at + 1))
        .collect();
    let lines: Vec<&str> = file.text.lines().collect();
    let line_at = |byte: usize| starts.partition_point(|start| *start <= byte);
    let mut found: Vec<Symbol> = Vec::new();
    // Keep a sparse index of scope changes, so a member can be linked back
    // to its enclosing declaration without scanning the file again.
    let containers: Vec<_> = TYPE
        .captures_iter(&masked)
        .map(|capture| {
            let name = capture.get(1).unwrap();
            (
                capture.get(0).unwrap().end() - 1,
                name.start(),
                name.as_str(),
            )
        })
        .collect();
    let mut scopes = vec![(0, None)];
    let mut hidden = Vec::with_capacity(masked.len());
    let mut stack = Vec::new();
    let mut private = 0;
    let mut active = None;
    for (at, byte) in masked.bytes().enumerate() {
        hidden.push(private > 0);
        match byte {
            b'{' => {
                let scope = containers.binary_search_by_key(&at, |entry| entry.0).ok();
                stack.push((scope, active));
                if scope.is_some() {
                    active = scope;
                    scopes.push((at + 1, active));
                } else {
                    private += 1;
                }
            }
            b'}' => {
                if let Some((scope, previous)) = stack.pop() {
                    if scope.is_some() {
                        active = previous;
                        scopes.push((at + 1, active));
                    } else {
                        private -= 1;
                    }
                }
            }
            _ => {}
        }
    }
    let visible = |at: usize| !hidden.get(at).copied().unwrap_or(false);
    let owner = |at| scopes[scopes.partition_point(|&(start, _)| start <= at) - 1].1;
    let mut add = |name: &str, kind, at: usize| {
        let line = line_at(at);
        found.push(Symbol {
            name: name.to_owned(),
            kind,
            path: file.path.clone(),
            line,
            parent_line: owner(at).map(|i| line_at(containers[i].1)),
            text: lines
                .get(line - 1)
                .map(|line| line.trim().trim_end_matches('{').trim_end().to_owned())
                .unwrap_or_default(),
        });
    };

    for capture in MACRO.captures_iter(&masked) {
        let name = capture.get(1).expect("the name");
        add(name.as_str(), SymbolKind::Macro, name.start());
    }
    for capture in TYPE.captures_iter(&masked) {
        let name = capture.get(1).expect("the name");
        if visible(name.start()) {
            add(name.as_str(), SymbolKind::Type, name.start());
        }
    }
    let mut declared = Vec::new();
    for capture in FUNCTION.captures_iter(&masked) {
        let (types, name) = (&capture[1], capture.get(2).expect("the name"));
        if starts_statement(types) || !visible(name.start()) {
            continue;
        }
        let arguments = capture[3].trim();
        let line = line_at(name.start());
        if &capture[4] == "{" {
            add(name.as_str(), SymbolKind::Function, name.start());
        } else if arguments.is_empty()
            || arguments == "void"
            || arguments.contains(' ')
            || arguments.contains('*')
        {
            add(name.as_str(), SymbolKind::Declaration, name.start());
        } else {
            // `Servo arm(9);` makes a variable.
            continue;
        }
        declared.push(line);
    }
    for capture in CONSTRUCTOR.captures_iter(&masked) {
        let name = capture.get(1).unwrap();
        if visible(name.start())
            && owner(name.start())
                .is_some_and(|i| containers[i].2 == name.as_str().trim_start_matches('~'))
            && !declared.contains(&line_at(name.start()))
        {
            let kind = if &capture[2] == ";" {
                SymbolKind::Declaration
            } else {
                SymbolKind::Function
            };
            add(name.as_str(), kind, name.start());
            declared.push(line_at(name.start()));
        }
    }
    for (index, line) in masked.lines().enumerate() {
        if declared.contains(&(index + 1)) || !visible(starts[index]) {
            continue;
        }
        if let Some(capture) = VARIABLE.captures(line) {
            if !starts_statement(&capture[1]) {
                add(
                    &capture[2],
                    SymbolKind::Variable,
                    starts[index] + capture.get(2).unwrap().start(),
                );
            }
        }
    }
    found.sort_by_key(|symbol| symbol.line);
    found
}

/// Where `name` is introduced, best answer first: a body before a declaration.
pub fn definitions(files: &[SourceFile], name: &str) -> Vec<Symbol> {
    let mut found: Vec<Symbol> = files
        .iter()
        .filter(|file| SourceFile::is_code(&file.path) && file.text.contains(name))
        .flat_map(symbols)
        .filter(|symbol| symbol.name == name || symbol.name.rsplit("::").next() == Some(name))
        .collect();
    found.sort_by_key(|symbol| symbol.kind);
    found
}

/// Every use of an identifier, skipping comments and strings.
pub fn references(files: &[SourceFile], name: &str) -> Vec<Match> {
    let word = |character: Option<char>| {
        character.is_some_and(|character| character.is_alphanumeric() || character == '_')
    };
    let mut found = Vec::new();
    if name.is_empty() {
        return found;
    }
    for file in files.iter().filter(|file| SourceFile::is_code(&file.path)) {
        if !file.text.contains(name) {
            continue;
        }
        let masked = mask(&file.text);
        for (index, (line, original)) in masked.lines().zip(file.text.lines()).enumerate() {
            for (at, _) in line.match_indices(name) {
                if !word(line[..at].chars().next_back())
                    && !word(line[at + name.len()..].chars().next())
                {
                    found.push(Match {
                        path: file.path.clone(),
                        line: index + 1,
                        column: original[..at].chars().count() + 1,
                        text: original.trim_end().to_owned(),
                    });
                }
            }
        }
    }
    found
}

/// Plain text search. Without `match_case`, ASCII letters match either case.
pub fn search(files: &[SourceFile], query: &str, match_case: bool, limit: usize) -> Vec<Match> {
    let mut found = Vec::new();
    if query.is_empty() {
        return found;
    }
    let fold = |text: &str| {
        if match_case {
            text.to_owned()
        } else {
            text.to_ascii_lowercase()
        }
    };
    let needle = fold(query);
    for file in files {
        for (index, line) in file.text.lines().enumerate() {
            for (at, _) in fold(line).match_indices(&needle) {
                if found.len() == limit {
                    return found;
                }
                found.push(Match {
                    path: file.path.clone(),
                    line: index + 1,
                    column: line[..at].chars().count() + 1,
                    text: line.trim_end().to_owned(),
                });
            }
        }
    }
    found
}

/// Put `with` in place of `query` at these places, given as line and column
/// from 1. `None` when the text at one of them no longer matches.
pub fn replace(
    text: &str,
    query: &str,
    with: &str,
    match_case: bool,
    places: &[(usize, usize)],
) -> Option<String> {
    let mut starts = vec![0];
    starts.extend(text.match_indices('\n').map(|(at, _)| at + 1));
    let mut places = places.to_vec();
    places.sort_unstable();
    let (mut result, mut done) = (String::with_capacity(text.len()), 0);
    for (line, column) in places {
        let start = *starts.get(line.checked_sub(1)?)?;
        let offset = text[start..].char_indices().nth(column.checked_sub(1)?)?.0;
        let at = start + offset;
        let found = text.get(at..at + query.len())?;
        let same = if match_case {
            found == query
        } else {
            found.eq_ignore_ascii_case(query)
        };
        if !same || at < done {
            return None;
        }
        result.push_str(&text[done..at]);
        result.push_str(with);
        done = at + query.len();
    }
    result.push_str(&text[done..]);
    Some(result)
}

/// The identifier that touches a character position.
pub fn word_at(text: &str, position: usize) -> Option<String> {
    let part = |character: &char| character.is_alphanumeric() || *character == '_';
    let characters: Vec<char> = text.chars().collect();
    let position = position.min(characters.len());
    let start = characters[..position]
        .iter()
        .rposition(|character| !part(character))
        .map_or(0, |at| at + 1);
    let word: String = characters[start..]
        .iter()
        .copied()
        .take_while(part)
        .collect();
    word.chars()
        .next()
        .is_some_and(|first| !first.is_ascii_digit())
        .then_some(word)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replacing_touches_only_the_chosen_places() {
        let text = "é led Led\r\nLED led\r\n";
        let file = [SourceFile::new("a.ino", text)];
        let places: Vec<_> = search(&file, "led", false, 100)
            .iter()
            .map(|found| (found.line, found.column))
            .collect();
        assert_eq!(places.len(), 4);
        assert_eq!(
            replace(text, "led", "lamp", false, &places).unwrap(),
            "é lamp lamp\r\nlamp lamp\r\n"
        );
        assert_eq!(
            replace(text, "led", "", false, &places[2..3]).unwrap(),
            "é led Led\r\n led\r\n"
        );
        assert_eq!(replace(text, "led", "x", true, &places), None);
        assert_eq!(replace("short", "led", "x", false, &places), None);
    }

    const CODE: &str = r#"#include <Servo.h>
#define LED 13 // int fake = 1;
Servo arm;
const int pins[] = {2, 3};
Servo gripper(9);
void helper(int value);

class Motor {
 public:
  void run(int speed) { speed_ = speed; }
  int speed_;
};

void setup() {
  int local = 1;
  helper(LED);
  String text = "void ghost() {";
}

unsigned long Motor::ticks(void (*callback)(int),
                           int count) {
  return helper(count);
}
"#;

    fn file() -> SourceFile {
        SourceFile::new("a.ino", CODE)
    }

    #[test]
    fn masking_keeps_positions_and_removes_comments_and_strings() {
        let source = "a(\"//x\\\"é\"); // é note\n/* b */ c('\"'); 1'000; d";
        let masked = mask(source);
        assert_eq!(masked.len(), source.len());
        assert!(masked.starts_with("a(\""));
        assert!(!masked.contains("note") && !masked.contains(" b "));
        assert!(masked.contains("c('") && masked.ends_with("1'000; d"));
    }

    #[test]
    fn symbols_cover_functions_types_variables_and_macros() {
        let found: Vec<_> = symbols(&file())
            .into_iter()
            .map(|symbol| (symbol.name, symbol.kind, symbol.line))
            .collect();
        use SymbolKind::*;
        let expected = [
            ("LED", Macro, 2),
            ("arm", Variable, 3),
            ("pins", Variable, 4),
            ("gripper", Variable, 5),
            ("helper", Declaration, 6),
            ("Motor", Type, 8),
            ("run", Function, 10),
            ("speed_", Variable, 11),
            ("setup", Function, 14),
            ("Motor::ticks", Function, 20),
        ];
        let expected: Vec<_> = expected
            .iter()
            .map(|(name, kind, line)| (name.to_string(), *kind, *line))
            .collect();
        assert_eq!(found, expected);
    }

    #[test]
    fn structure_tracks_namespaces_classes_and_constructors() {
        let file = SourceFile::new("motor.h", "namespace motion {\nclass Motor {\npublic:\n    explicit Motor(int pin);\n    void run() { int temporary; }\n    int pin_;\n};\n}\n");
        let outline: Vec<_> = symbols(&file)
            .into_iter()
            .map(|symbol| (symbol.name, symbol.line, symbol.parent_line))
            .collect();
        assert_eq!(
            outline,
            [
                ("motion".into(), 1, None),
                ("Motor".into(), 2, Some(1)),
                ("Motor".into(), 4, Some(2)),
                ("run".into(), 5, Some(2)),
                ("pin_".into(), 6, Some(2)),
            ]
        );
    }

    #[test]
    fn a_definition_wins_over_its_declaration() {
        let files = [
            file(),
            SourceFile::new("b.cpp", "void helper(int value) {\n}\n"),
        ];
        let found = definitions(&files, "helper");
        assert_eq!((found[0].path.as_str(), found[0].line), ("b.cpp", 1));
        assert_eq!(found[1].kind, SymbolKind::Declaration);
        assert_eq!(definitions(&files, "ticks")[0].line, 20);
    }

    #[test]
    fn references_are_whole_words_outside_comments() {
        let files = [SourceFile::new(
            "a.cpp",
            "int led; // led\nint leds = led + 1;\n",
        )];
        let found = references(&files, "led");
        assert_eq!(found.len(), 2);
        assert_eq!((found[1].line, found[1].column), (2, 12));
    }

    #[test]
    fn search_counts_characters_and_stops_at_the_limit() {
        let files = [SourceFile::new("n.txt", "é Led led")];
        assert_eq!(search(&files, "LED", false, 9).len(), 2);
        assert_eq!(search(&files, "led", true, 9)[0].column, 7);
        assert_eq!(search(&files, "e", false, 1).len(), 1);
        assert_eq!(word_at("a led_1 = 2", 4).as_deref(), Some("led_1"));
        assert_eq!(word_at("a = 25", 5), None);
    }
}
