use std::collections::BTreeMap;

use regex::Regex;

use crate::tsdb::labels::{MatchOp, Matcher};

#[derive(Clone, Debug)]
pub enum LineOp {
    Contains,
    NotContains,
    Regex,
    NotRegex,
}

#[derive(Clone, Debug)]
pub struct LineFilter {
    pub op: LineOp,
    pub value: String,
    regex: Option<Regex>,
}

#[derive(Clone, Debug)]
pub enum Parser {
    Json,
    Logfmt,
    Regexp(Regex),
}

#[derive(Clone, Debug)]
pub struct LabelFilter {
    pub name: String,
    pub op: MatchOp,
    pub value: String,
    regex: Option<Regex>,
}

#[derive(Clone, Debug, Default)]
pub struct LogQuery {
    pub matchers: Vec<Matcher>,
    pub filters: Vec<LineFilter>,
    pub parsers: Vec<Parser>,
    pub label_filters: Vec<LabelFilter>,
    pub unwrap: Option<String>,
    pub limit: Option<usize>,
}

impl LogQuery {
    /// Run the parsers over a line and merge the extracted fields with the
    /// entry's structured attributes.
    pub fn extract(&self, line: &str, attributes: &BTreeMap<String, String>) -> BTreeMap<String, String> {
        let mut out = attributes.clone();
        for parser in &self.parsers {
            match parser {
                Parser::Json => {
                    if let Ok(serde_json::Value::Object(map)) = serde_json::from_str::<serde_json::Value>(line) {
                        for (key, value) in map {
                            let text = match value {
                                serde_json::Value::String(text) => text,
                                other => other.to_string(),
                            };
                            out.insert(key, text);
                        }
                    }
                }
                Parser::Logfmt => {
                    for pair in parse_logfmt(line) {
                        out.insert(pair.0, pair.1);
                    }
                }
                Parser::Regexp(regex) => {
                    if let Some(captures) = regex.captures(line) {
                        for (index, name) in regex.capture_names().enumerate() {
                            if let (Some(name), Some(matched)) = (name, captures.get(index)) {
                                out.insert(name.to_string(), matched.as_str().to_string());
                            }
                        }
                    }
                }
            }
        }
        out
    }

    pub fn matches_line(&self, line: &str, attributes: &BTreeMap<String, String>) -> bool {
        let line_ok = self.filters.iter().all(|filter| {
            let matches = match filter.op {
                LineOp::Contains => line.contains(&filter.value),
                LineOp::NotContains => !line.contains(&filter.value),
                LineOp::Regex => filter.regex.as_ref().is_some_and(|regex| regex.is_match(line)),
                LineOp::NotRegex => filter.regex.as_ref().is_some_and(|regex| !regex.is_match(line)),
            };
            if matches {
                return true;
            }
            if filter.value.starts_with('{') {
                let rendered = serde_json::to_string(attributes).unwrap_or_default();
                return match filter.op {
                    LineOp::Contains => rendered.contains(&filter.value),
                    LineOp::NotContains => !rendered.contains(&filter.value),
                    LineOp::Regex => filter.regex.as_ref().is_some_and(|regex| regex.is_match(&rendered)),
                    LineOp::NotRegex => filter.regex.as_ref().is_some_and(|regex| !regex.is_match(&rendered)),
                };
            }
            false
        });
        if !line_ok {
            return false;
        }
        if self.label_filters.is_empty() {
            return true;
        }
        let extracted = self.extract(line, attributes);
        self.label_filters.iter().all(|filter| {
            let value = extracted.get(&filter.name).map(String::as_str).unwrap_or("");
            match filter.op {
                MatchOp::Equal => value == filter.value,
                MatchOp::NotEqual => value != filter.value,
                MatchOp::Regex => filter.regex.as_ref().is_some_and(|regex| regex.is_match(value)),
                MatchOp::NotRegex => filter.regex.as_ref().is_some_and(|regex| !regex.is_match(value)),
            }
        })
    }

    /// Numeric value used by `| unwrap <field>`.
    pub fn unwrap_value(&self, line: &str, attributes: &BTreeMap<String, String>) -> Option<f64> {
        let field = self.unwrap.as_deref()?;
        let extracted = self.extract(line, attributes);
        extracted.get(field)?.trim().parse::<f64>().ok()
    }
}

fn parse_logfmt(line: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut rest = line.trim();
    while !rest.is_empty() {
        let Some(eq) = rest.find('=') else { break };
        let key = rest[..eq].trim();
        let after = &rest[eq + 1..];
        let (value, consumed) = if let Some(stripped) = after.strip_prefix('"') {
            let mut value = String::new();
            let mut chars = stripped.char_indices();
            let mut end = stripped.len();
            while let Some((index, ch)) = chars.next() {
                if ch == '\\' {
                    if let Some((_, escaped)) = chars.next() {
                        value.push(escaped);
                    }
                } else if ch == '"' {
                    end = index + 1;
                    break;
                } else {
                    value.push(ch);
                }
            }
            (value, end + 1)
        } else {
            let end = after.find(char::is_whitespace).unwrap_or(after.len());
            (after[..end].to_string(), end)
        };
        if !key.is_empty() {
            out.push((key.to_string(), value));
        }
        rest = after[consumed..].trim_start();
    }
    out
}

/// Parse a LogQL stream selector and pipeline:
/// `{job="api"} |= "timeout" | json | level="error" | unwrap latency_ms`.
pub fn parse(input: &str) -> Result<LogQuery, String> {
    let input = input.trim();
    let open = input.find('{').ok_or("LogQL query must start with a stream selector")?;
    if input[..open].trim() != "" {
        return Err("LogQL query must start with a stream selector".to_string());
    }
    let close = find_closing_brace(input, open).ok_or("unterminated stream selector")?;
    let selector = &input[open + 1..close];
    let matchers = parse_matchers(selector)?;
    if matchers.is_empty() {
        return Err("stream selector must contain at least one matcher".to_string());
    }

    let mut rest = input[close + 1..].trim();
    let mut query = LogQuery {
        matchers,
        ..Default::default()
    };
    while !rest.is_empty() {
        if let Some(stripped) = rest.strip_prefix("|=") {
            let (value, consumed) = parse_string(stripped.trim_start())?;
            query.filters.push(LineFilter {
                op: LineOp::Contains,
                value,
                regex: None,
            });
            rest = stripped.trim_start()[consumed..].trim_start();
        } else if let Some(stripped) = rest.strip_prefix("!=") {
            let (value, consumed) = parse_string(stripped.trim_start())?;
            query.filters.push(LineFilter {
                op: LineOp::NotContains,
                value,
                regex: None,
            });
            rest = stripped.trim_start()[consumed..].trim_start();
        } else if let Some(stripped) = rest.strip_prefix("|~") {
            let (value, consumed) = parse_string(stripped.trim_start())?;
            let regex = Regex::new(&value).map_err(|error| format!("invalid regex: {error}"))?;
            query.filters.push(LineFilter {
                op: LineOp::Regex,
                value,
                regex: Some(regex),
            });
            rest = stripped.trim_start()[consumed..].trim_start();
        } else if let Some(stripped) = rest.strip_prefix("!~") {
            let (value, consumed) = parse_string(stripped.trim_start())?;
            let regex = Regex::new(&value).map_err(|error| format!("invalid regex: {error}"))?;
            query.filters.push(LineFilter {
                op: LineOp::NotRegex,
                value,
                regex: Some(regex),
            });
            rest = stripped.trim_start()[consumed..].trim_start();
        } else if let Some(stripped) = strip_stage_keyword(rest, "| json") {
            query.parsers.push(Parser::Json);
            rest = stripped.trim_start();
        } else if let Some(stripped) = strip_stage_keyword(rest, "| logfmt") {
            query.parsers.push(Parser::Logfmt);
            rest = stripped.trim_start();
        } else if let Some(stripped) = strip_stage_keyword(rest, "| regexp") {
            let after = stripped.trim_start();
            let (pattern, consumed) = parse_string(after)?;
            let regex = Regex::new(&pattern).map_err(|error| format!("invalid regexp: {error}"))?;
            query.parsers.push(Parser::Regexp(regex));
            rest = after[consumed..].trim_start();
        } else if let Some(stripped) = strip_stage_keyword(rest, "| unwrap") {
            let after = stripped.trim_start();
            let end = after
                .find(|ch: char| ch.is_whitespace() || ch == '|')
                .unwrap_or(after.len());
            query.unwrap = Some(after[..end].to_string());
            rest = after[end..].trim_start();
        } else if let Some(stripped) = strip_stage_keyword(rest, "| limit") {
            let after = stripped.trim_start();
            let digits: String = after.chars().take_while(|ch| ch.is_ascii_digit()).collect();
            query.limit = digits.parse().ok();
            rest = after[digits.len()..].trim_start();
        } else if let Some(stripped) = rest.strip_prefix('|') {
            // Label filter: `| name = "value"`, `| name =~ "regex"`, etc.
            let after = stripped.trim_start();
            let end = after
                .find(|ch: char| !(ch.is_ascii_alphanumeric() || ch == '_'))
                .unwrap_or(after.len());
            let name = &after[..end];
            if name.is_empty() {
                return Err(format!("unsupported LogQL pipeline near {:?}", utf8_snippet(rest)));
            }
            let ops = after[end..].trim_start();
            let (op, consumed_op) = if ops.starts_with("=~") {
                (MatchOp::Regex, 2)
            } else if ops.starts_with("!~") {
                (MatchOp::NotRegex, 2)
            } else if ops.starts_with("!=") {
                (MatchOp::NotEqual, 2)
            } else if ops.starts_with('=') {
                (MatchOp::Equal, 1)
            } else {
                return Err(format!(
                    "unsupported LogQL label filter near {:?}",
                    utf8_snippet(rest)
                ));
            };
            let value_part = ops[consumed_op..].trim_start();
            let (value, consumed) = parse_string(value_part)?;
            let regex = match op {
                MatchOp::Regex | MatchOp::NotRegex => {
                    Some(Regex::new(&value).map_err(|error| format!("invalid regex: {error}"))?)
                }
                _ => None,
            };
            query.label_filters.push(LabelFilter {
                name: name.to_string(),
                op,
                value,
                regex,
            });
            rest = value_part[consumed..].trim_start();
        } else {
            return Err(format!(
                "unsupported LogQL pipeline near {:?}",
                &rest[..rest.len().min(24)]
            ));
        }
    }
    Ok(query)
}

fn utf8_snippet(input: &str) -> &str {
    let mut end = input.len().min(24);
    while end > 0 && !input.is_char_boundary(end) {
        end -= 1;
    }
    &input[..end]
}

fn strip_stage_keyword<'a>(input: &'a str, keyword: &str) -> Option<&'a str> {
    let rest = input.strip_prefix(keyword)?;
    match rest.chars().next() {
        None => Some(rest),
        Some(ch) if ch.is_whitespace() || ch == '|' => Some(rest),
        Some(_) => None,
    }
}

fn find_closing_brace(input: &str, open: usize) -> Option<usize> {
    let bytes = input.as_bytes();
    let mut in_string = false;
    let mut index = open + 1;
    while index < bytes.len() {
        match bytes[index] {
            b'\\' if in_string => index += 1,
            b'"' => in_string = !in_string,
            b'}' if !in_string => return Some(index),
            _ => {}
        }
        index += 1;
    }
    None
}

fn parse_matchers(selector: &str) -> Result<Vec<Matcher>, String> {
    let mut matchers = Vec::new();
    let bytes = selector.as_bytes();
    let mut position = 0usize;
    while position < bytes.len() {
        while position < bytes.len() && (bytes[position].is_ascii_whitespace() || bytes[position] == b',') {
            position += 1;
        }
        if position >= bytes.len() {
            break;
        }
        let start = position;
        while position < bytes.len()
            && (bytes[position].is_ascii_alphanumeric() || bytes[position] == b'_' || bytes[position] == b':')
        {
            position += 1;
        }
        let name = &selector[start..position];
        if name.is_empty() {
            return Err("missing label name in selector".to_string());
        }
        while position < bytes.len() && bytes[position].is_ascii_whitespace() {
            position += 1;
        }
        let op = if selector[position..].starts_with("=~") {
            position += 2;
            MatchOp::Regex
        } else if selector[position..].starts_with("!~") {
            position += 2;
            MatchOp::NotRegex
        } else if selector[position..].starts_with("!=") {
            position += 2;
            MatchOp::NotEqual
        } else if selector[position..].starts_with('=') {
            position += 1;
            MatchOp::Equal
        } else {
            return Err(format!("missing matcher operator after label {name}"));
        };
        while position < bytes.len() && bytes[position].is_ascii_whitespace() {
            position += 1;
        }
        let (value, consumed) = parse_string(&selector[position..])?;
        position += consumed;
        matchers.push(Matcher::new(name, op, value)?);
    }
    Ok(matchers)
}

pub(crate) fn parse_string(input: &str) -> Result<(String, usize), String> {
    let bytes = input.as_bytes();
    if bytes.is_empty() {
        return Err("missing string".to_string());
    }
    let quote = bytes[0];
    if quote == b'`' {
        let end = input[1..].find('`').ok_or("unterminated raw string")?;
        return Ok((input[1..1 + end].to_string(), end + 2));
    }
    if quote != b'"' {
        return Err("expected quoted string".to_string());
    }
    let mut out = String::new();
    let mut chars = input[1..].char_indices();
    while let Some((index, ch)) = chars.next() {
        if ch == '"' {
            return Ok((out, index + 2));
        }
        if ch == '\\' {
            let (_, escaped) = chars.next().ok_or("unterminated escape")?;
            match escaped {
                'n' => out.push('\n'),
                't' => out.push('\t'),
                'r' => out.push('\r'),
                '\\' => out.push('\\'),
                '"' => out.push('"'),
                other => out.push(other),
            }
        } else {
            out.push(ch);
        }
    }
    Err("unterminated string".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_selector_and_filters() {
        let query = parse("{job=\"api\", level=~\"error|warn\"} |= \"timeout\" != \"health\"").unwrap();
        assert_eq!(query.matchers.len(), 2);
        assert_eq!(query.filters.len(), 2);
        let attributes = BTreeMap::new();
        assert!(query.matches_line("request timeout", &attributes));
        assert!(!query.matches_line("request timeout health", &attributes));
        assert!(!query.matches_line("ok", &attributes));
    }

    #[test]
    fn parses_json_and_label_filters() {
        let query = parse("{job=\"api\"} | json | level=\"error\" | latency_ms > 1").err();
        // `>` is not a supported label filter; parse must reject it cleanly.
        assert!(query.is_some());
        let query = parse("{job=\"api\"} | json | level=\"error\"").unwrap();
        let attributes = BTreeMap::new();
        assert!(query.matches_line("{\"level\":\"error\",\"msg\":\"boom\"}", &attributes));
        assert!(!query.matches_line("{\"level\":\"info\"}", &attributes));
    }

    #[test]
    fn parses_logfmt_regexp_and_unwrap() {
        let query = parse("{job=\"api\"} | logfmt | status=~\"5..\" | unwrap latency_ms").unwrap();
        let attributes = BTreeMap::new();
        assert!(query.matches_line("level=error status=503 latency_ms=12.5 msg=\"db down\"", &attributes));
        assert!(!query.matches_line("level=info status=200 latency_ms=1", &attributes));
        assert_eq!(
            query.unwrap_value("status=503 latency_ms=12.5", &attributes),
            Some(12.5)
        );

        let query = parse("{job=\"api\"} | regexp \"(?P<method>\\\\w+) (?P<path>\\\\S+)\"").unwrap();
        assert!(query.matches_line("GET /users", &attributes));
        let extracted = query.extract("GET /users", &attributes);
        assert_eq!(extracted.get("method").map(String::as_str), Some("GET"));
        assert_eq!(extracted.get("path").map(String::as_str), Some("/users"));
    }

    #[test]
    fn rejects_bad_queries() {
        assert!(parse("job=\"api\"").is_err());
        assert!(parse("{job=}").is_err());
    }
}
