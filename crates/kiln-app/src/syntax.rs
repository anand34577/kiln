use egui::{
    text::{LayoutJob, TextFormat},
    Color32, FontId,
};

use std::path::Path;

use kiln_core::Theme;

use crate::theme::SyntaxColors;

const MAX_HIGHLIGHT_BYTES: usize = 180_000;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) enum Language {
    #[default]
    Cpp,
    Ini,
    Plain,
}

impl Language {
    pub(crate) fn of(path: &Path) -> Self {
        let extension = path
            .extension()
            .map(|value| value.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        match extension.as_str() {
            "ini" | "conf" | "toml" | "properties" => Self::Ini,
            "txt" | "md" | "json" | "csv" | "yml" | "yaml" => Self::Plain,
            _ => Self::Cpp,
        }
    }
}

/// The last highlighted document. Colouring a large file takes longer than a
/// frame should, and most frames draw the same text again.
#[derive(Default)]
pub(crate) struct Cache {
    key: Option<(FontId, Theme, Language)>,
    job: LayoutJob,
}

impl Cache {
    pub(crate) fn job(
        &mut self,
        text: &str,
        font: &FontId,
        theme: Theme,
        language: Language,
        colors: SyntaxColors,
    ) -> LayoutJob {
        let key = Some((font.clone(), theme, language));
        if self.key != key || self.job.text != text {
            self.job = if text.len() > MAX_HIGHLIGHT_BYTES {
                LayoutJob::simple(text.to_owned(), font.clone(), colors.text, f32::INFINITY)
            } else {
                match language {
                    Language::Cpp => highlight_cpp(text, font.clone(), colors),
                    Language::Ini => highlight_ini(text, font.clone(), colors),
                    Language::Plain => {
                        LayoutJob::simple(text.to_owned(), font.clone(), colors.text, f32::INFINITY)
                    }
                }
            };
            self.job.wrap.max_width = f32::INFINITY;
            self.key = key;
        }
        self.job.clone()
    }
}

const KEYWORDS: &[&str] = &[
    "alignas",
    "alignof",
    "auto",
    "bool",
    "break",
    "case",
    "catch",
    "char",
    "class",
    "const",
    "constexpr",
    "continue",
    "default",
    "delete",
    "do",
    "double",
    "else",
    "enum",
    "explicit",
    "extern",
    "false",
    "final",
    "float",
    "for",
    "friend",
    "goto",
    "if",
    "inline",
    "int",
    "long",
    "mutable",
    "namespace",
    "new",
    "noexcept",
    "nullptr",
    "override",
    "private",
    "protected",
    "public",
    "register",
    "return",
    "short",
    "signed",
    "sizeof",
    "static",
    "static_cast",
    "struct",
    "switch",
    "template",
    "this",
    "throw",
    "true",
    "try",
    "typedef",
    "typename",
    "union",
    "unsigned",
    "using",
    "virtual",
    "void",
    "volatile",
    "while",
];

const TYPES: &[&str] = &[
    "boolean", "byte", "int8_t", "int16_t", "int32_t", "int64_t", "size_t", "String", "uint8_t",
    "uint16_t", "uint32_t", "uint64_t", "word",
];

const BUILTINS: &[&str] = &[
    "analogRead",
    "analogWrite",
    "attachInterrupt",
    "constrain",
    "delay",
    "delayMicroseconds",
    "detachInterrupt",
    "digitalRead",
    "digitalWrite",
    "interrupts",
    "map",
    "micros",
    "millis",
    "noInterrupts",
    "pinMode",
    "pulseIn",
    "setup",
    "loop",
    "tone",
    "noTone",
];

/// Sections, keys and comments of a file such as `platformio.ini`.
fn highlight_ini(text: &str, font: FontId, colors: SyntaxColors) -> LayoutJob {
    let mut job = LayoutJob::default();
    for line in text.split_inclusive('\n') {
        let content = line.trim_start();
        if content.starts_with([';', '#']) {
            append(&mut job, line, colors.comment, &font);
        } else if content.starts_with('[') {
            append(&mut job, line, colors.keyword, &font);
        } else {
            // A trailing comment needs a space before it, as in the CLI.
            let (value, comment) = line.split_at(line.find(" ;").unwrap_or(line.len()));
            match value.split_once('=') {
                Some((key, rest)) => {
                    append(&mut job, key, colors.type_name, &font);
                    append(&mut job, "=", colors.punctuation, &font);
                    append(&mut job, rest, colors.string, &font);
                }
                None => append(&mut job, value, colors.string, &font),
            }
            append(&mut job, comment, colors.comment, &font);
        }
    }
    job
}

fn highlight_cpp(text: &str, font: FontId, colors: SyntaxColors) -> LayoutJob {
    let mut job = LayoutJob::default();
    let mut block_comment = false;
    let mut line_start = true;

    for segment in text.split_inclusive('\n') {
        let line = segment.strip_suffix('\n').unwrap_or(segment);
        let mut index = 0;
        let mut first_non_space = None;
        while index < line.len() {
            if block_comment {
                if let Some(end) = line[index..].find("*/") {
                    let end = index + end + 2;
                    append(&mut job, &line[index..end], colors.comment, &font);
                    index = end;
                    block_comment = false;
                } else {
                    append(&mut job, &line[index..], colors.comment, &font);
                    index = line.len();
                }
                continue;
            }

            let Some(character) = line[index..].chars().next() else {
                break;
            };
            if first_non_space.is_none() && !character.is_whitespace() {
                first_non_space = Some(index);
            }

            if line[index..].starts_with("//") {
                append(&mut job, &line[index..], colors.comment, &font);
                break;
            }
            if line[index..].starts_with("/*") {
                block_comment = true;
                append(&mut job, "/*", colors.comment, &font);
                index += 2;
                continue;
            }
            if character == '"' || character == '\'' {
                let end = quoted_end(line, index, character);
                append(&mut job, &line[index..end], colors.string, &font);
                index = end;
                continue;
            }
            if character.is_whitespace() {
                let end = scan_while(line, index, char::is_whitespace);
                append(&mut job, &line[index..end], colors.text, &font);
                index = end;
                continue;
            }
            if character == '#' && line_start && first_non_space == Some(index) {
                let end = scan_while(line, index + 1, |value| {
                    value.is_alphanumeric() || value == '_'
                });
                append(&mut job, &line[index..end], colors.preprocessor, &font);
                let included = &line[index..end] == "#include";
                index = end;
                line_start = false;
                // `<Arduino.h>` is a file name, not a comparison.
                if let Some(close) = line[index..].find('>').filter(|_| included) {
                    append(&mut job, &line[index..=index + close], colors.string, &font);
                    index += close + 1;
                }
                continue;
            }
            if character.is_ascii_digit() {
                let end = scan_while(line, index, |value| {
                    value.is_ascii_alphanumeric() || matches!(value, '.' | 'x' | 'X' | '_')
                });
                append(&mut job, &line[index..end], colors.number, &font);
                index = end;
                line_start = false;
                continue;
            }
            if character.is_alphanumeric() || character == '_' {
                let end = scan_while(line, index, |value| value.is_alphanumeric() || value == '_');
                let token = &line[index..end];
                let after = line[end..].trim_start();
                let color = if KEYWORDS.contains(&token) {
                    colors.keyword
                } else if TYPES.contains(&token) {
                    colors.type_name
                } else if BUILTINS.contains(&token) || after.starts_with('(') {
                    colors.function
                } else if token
                    .chars()
                    .all(|value| value.is_uppercase() || value == '_')
                    && token.len() > 1
                {
                    colors.preprocessor
                } else {
                    colors.text
                };
                append(&mut job, token, color, &font);
                index = end;
                line_start = false;
                continue;
            }

            // One character at a time, so `;//` ends in a comment.
            let end = index + character.len_utf8();
            append(&mut job, &line[index..end], colors.punctuation, &font);
            index = end;
            line_start = false;
        }

        if segment.ends_with('\n') {
            append(&mut job, "\n", colors.text, &font);
            line_start = true;
        }
    }
    job
}

fn append(job: &mut LayoutJob, text: &str, color: Color32, font: &FontId) {
    if text.is_empty() {
        return;
    }
    job.append(
        text,
        0.0,
        TextFormat {
            font_id: font.clone(),
            color,
            ..Default::default()
        },
    );
}

fn scan_while(text: &str, start: usize, predicate: impl Fn(char) -> bool) -> usize {
    let mut end = start;
    while end < text.len() {
        let Some(character) = text[end..].chars().next() else {
            break;
        };
        if !predicate(character) {
            break;
        }
        end += character.len_utf8();
    }
    end
}

fn quoted_end(text: &str, start: usize, quote: char) -> usize {
    let mut escaped = false;
    for (offset, character) in text[start + quote.len_utf8()..].char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        if character == '\\' {
            escaped = true;
        } else if character == quote {
            return start + quote.len_utf8() + offset + character.len_utf8();
        }
    }
    text.len()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::syntax_colors;
    use kiln_core::Theme;

    #[test]
    fn highlighting_preserves_every_byte() {
        let source = "#include <Arduino.h>\n// blink 🦀\nvoid setup() { pinMode(13, OUTPUT); }\nString label = \"héllo\";\n/* block\ncomment */\n";
        let job = highlight_cpp(source, FontId::monospace(13.0), syntax_colors(Theme::Dark));
        assert_eq!(job.text, source);
        assert!(job.sections.len() > 4);
    }

    fn colour_of(job: &LayoutJob, needle: &str) -> Color32 {
        let start = job.text.find(needle).unwrap();
        job.sections
            .iter()
            .find(|section| section.byte_range.contains(&egui::text::ByteIndex(start)))
            .unwrap()
            .format
            .color
    }

    #[test]
    fn a_comment_may_follow_punctuation_directly() {
        let colors = syntax_colors(Theme::Dark);
        let job = highlight_cpp(
            "foo();//note\n/*/ x */ int",
            FontId::monospace(13.0),
            colors,
        );
        assert_eq!(colour_of(&job, "note"), colors.comment);
        assert_eq!(colour_of(&job, "x"), colors.comment);
        assert_eq!(colour_of(&job, "int"), colors.keyword);
    }

    #[test]
    fn ini_files_keep_their_bytes_and_colour_sections() {
        let colors = syntax_colors(Theme::Dark);
        let source = "; note\n[env:uno]\nboard = uno ; mega\n  -D X\n";
        let job = highlight_ini(source, FontId::monospace(13.0), colors);
        assert_eq!(job.text, source);
        assert_eq!(colour_of(&job, "[env"), colors.keyword);
        assert_eq!(colour_of(&job, "; mega"), colors.comment);
        assert_eq!(Language::of(Path::new("platformio.ini")), Language::Ini);
    }
}
