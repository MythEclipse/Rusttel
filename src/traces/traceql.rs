use serde::{Deserialize, Serialize};

use crate::telemetry::model::{AnyValue, Span};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TraceSummary {
    pub trace_id: String,
    pub root_service: String,
    pub root_span: String,
    pub start_ns: i64,
    pub duration_ns: i64,
    pub span_count: usize,
    pub error_count: usize,
}

#[derive(Clone, Debug)]
pub enum Field {
    Service,
    SpanName,
    Duration,
    Status,
    Attribute(String),
}

#[derive(Clone, Debug)]
pub enum Op {
    Eq,
    Neq,
    Gt,
    Gte,
    Lt,
    Lte,
    Regex,
    NotRegex,
}

#[derive(Clone, Debug)]
pub enum Literal {
    String(String),
    Number(f64),
    Duration(i64),
}

#[derive(Clone, Debug)]
pub struct Condition {
    pub field: Field,
    pub op: Op,
    pub literal: Literal,
}

#[derive(Clone, Debug)]
pub enum TraceFilter {
    True,
    Condition(Condition),
    And(Box<TraceFilter>, Box<TraceFilter>),
    Or(Box<TraceFilter>, Box<TraceFilter>),
}

impl TraceFilter {
    pub fn matches(&self, span: &Span) -> bool {
        match self {
            TraceFilter::True => true,
            TraceFilter::Condition(condition) => match_condition(condition, span),
            TraceFilter::And(left, right) => left.matches(span) && right.matches(span),
            TraceFilter::Or(left, right) => left.matches(span) || right.matches(span),
        }
    }
}

fn compare_number(actual: f64, expected: f64, op: &Op) -> bool {
    match op {
        Op::Eq => actual == expected,
        Op::Neq => actual != expected,
        Op::Gt => actual > expected,
        Op::Gte => actual >= expected,
        Op::Lt => actual < expected,
        Op::Lte => actual <= expected,
        Op::Regex | Op::NotRegex => false,
    }
}

fn match_condition(condition: &Condition, span: &Span) -> bool {
    let compare_string = |actual: &str| -> bool {
        let expected = match &condition.literal {
            Literal::String(value) => value.as_str(),
            Literal::Number(value) => {
                return compare_number(actual.parse::<f64>().unwrap_or(f64::NAN), *value, &condition.op);
            }
            Literal::Duration(value) => {
                return compare_number(actual.parse::<f64>().unwrap_or(f64::NAN), *value as f64, &condition.op);
            }
        };
        match condition.op {
            Op::Eq => actual == expected,
            Op::Neq => actual != expected,
            Op::Regex => regex::Regex::new(expected).is_ok_and(|regex| regex.is_match(actual)),
            Op::NotRegex => regex::Regex::new(expected).is_ok_and(|regex| !regex.is_match(actual)),
            Op::Gt => actual > expected,
            Op::Gte => actual >= expected,
            Op::Lt => actual < expected,
            Op::Lte => actual <= expected,
        }
    };
    match &condition.field {
        Field::Service => compare_string(&span.service_name()),
        Field::SpanName => compare_string(&span.name),
        Field::Duration => {
            let expected = match &condition.literal {
                Literal::Duration(value) => *value as f64,
                Literal::Number(value) => *value,
                Literal::String(value) => value.parse::<f64>().unwrap_or(f64::NAN),
            };
            compare_number(span.duration_ns() as f64, expected, &condition.op)
        }
        Field::Status => {
            let status = match span.status_code {
                0 => "unset",
                1 => "ok",
                2 => "error",
                _ => "unset",
            };
            compare_string(status)
        }
        Field::Attribute(name) => {
            let actual = span
                .attributes
                .get(name)
                .or_else(|| span.resource.get(name))
                .map(AnyValue::as_string)
                .unwrap_or_default();
            compare_string(&actual)
        }
    }
}

/// Parse a minimal TraceQL filter: `{resource.service.name="api" && duration > 100ms}`.
/// An empty query matches every span.
pub fn parse(input: &str) -> Result<TraceFilter, String> {
    let input = input.trim();
    if input.is_empty() {
        return Ok(TraceFilter::True);
    }
    let has_open = input.starts_with('{');
    let has_close = input.ends_with('}');
    if has_open != has_close {
        return Err("mismatched braces in TraceQL query".to_string());
    }
    let input = if has_open {
        &input[1..input.len() - 1]
    } else {
        input
    };
    if input.trim().is_empty() {
        return Ok(TraceFilter::True);
    }
    let tokens = tokenize(input)?;
    let mut parser = Parser { tokens, position: 0 };
    let filter = parser.parse_or()?;
    if parser.position < parser.tokens.len() {
        return Err(format!("unexpected token {:?}", parser.tokens[parser.position]));
    }
    Ok(filter)
}

#[derive(Clone, Debug, PartialEq)]
enum Token {
    Ident(String),
    Str(String),
    Op(String),
    LParen,
    RParen,
    And,
    Or,
}

fn tokenize(input: &str) -> Result<Vec<Token>, String> {
    let bytes = input.as_bytes();
    let mut position = 0usize;
    let mut tokens = Vec::new();
    while position < bytes.len() {
        let byte = bytes[position];
        if byte.is_ascii_whitespace() {
            position += 1;
            continue;
        }
        if byte == b'"' || byte == b'\'' {
            let quote = byte;
            position += 1;
            let mut value_bytes = Vec::new();
            while position < bytes.len() && bytes[position] != quote {
                if bytes[position] == b'\\' && position + 1 < bytes.len() {
                    position += 1;
                    value_bytes.push(bytes[position]);
                } else {
                    value_bytes.push(bytes[position]);
                }
                position += 1;
            }
            if position >= bytes.len() {
                return Err("unterminated string".to_string());
            }
            position += 1;
            let value = String::from_utf8(value_bytes).map_err(|_| "invalid UTF-8 in string".to_string())?;
            tokens.push(Token::Str(value));
            continue;
        }
        if byte == b'(' {
            tokens.push(Token::LParen);
            position += 1;
            continue;
        }
        if byte == b')' {
            tokens.push(Token::RParen);
            position += 1;
            continue;
        }
        if input[position..].starts_with("&&") {
            tokens.push(Token::And);
            position += 2;
            continue;
        }
        if input[position..].starts_with("||") {
            tokens.push(Token::Or);
            position += 2;
            continue;
        }
        if input[position..].starts_with(">=")
            || input[position..].starts_with("<=")
            || input[position..].starts_with("!=")
            || input[position..].starts_with("=~")
            || input[position..].starts_with("!~")
        {
            tokens.push(Token::Op(input[position..position + 2].to_string()));
            position += 2;
            continue;
        }
        if byte == b'=' || byte == b'>' || byte == b'<' {
            tokens.push(Token::Op((byte as char).to_string()));
            position += 1;
            continue;
        }
        if byte.is_ascii_digit() {
            let start = position;
            while position < bytes.len() && (bytes[position].is_ascii_digit() || bytes[position] == b'.') {
                position += 1;
            }
            let mut end = position;
            for ch in input[position..].chars() {
                if ch.is_alphabetic() {
                    end += ch.len_utf8();
                } else {
                    break;
                }
            }
            position = end;
            tokens.push(Token::Ident(input[start..position].to_string()));
            continue;
        }
        if byte.is_ascii_alphabetic() || byte == b'_' {
            let start = position;
            while position < bytes.len()
                && (bytes[position].is_ascii_alphanumeric()
                    || bytes[position] == b'_'
                    || bytes[position] == b'.'
                    || bytes[position] == b'-')
            {
                position += 1;
            }
            tokens.push(Token::Ident(input[start..position].to_string()));
            continue;
        }
        return Err(format!("unexpected character {:?}", byte as char));
    }
    Ok(tokens)
}

struct Parser {
    tokens: Vec<Token>,
    position: usize,
}

impl Parser {
    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.position)
    }

    fn next(&mut self) -> Option<Token> {
        let token = self.tokens.get(self.position).cloned();
        if token.is_some() {
            self.position += 1;
        }
        token
    }

    fn parse_or(&mut self) -> Result<TraceFilter, String> {
        let mut left = self.parse_and()?;
        while matches!(self.peek(), Some(Token::Or)) {
            self.next();
            let right = self.parse_and()?;
            left = TraceFilter::Or(Box::new(left), Box::new(right));
        }
        Ok(left)
    }

    fn parse_and(&mut self) -> Result<TraceFilter, String> {
        let mut left = self.parse_primary()?;
        while matches!(self.peek(), Some(Token::And)) {
            self.next();
            let right = self.parse_primary()?;
            left = TraceFilter::And(Box::new(left), Box::new(right));
        }
        Ok(left)
    }

    fn parse_primary(&mut self) -> Result<TraceFilter, String> {
        if matches!(self.peek(), Some(Token::LParen)) {
            self.next();
            let filter = self.parse_or()?;
            if !matches!(self.next(), Some(Token::RParen)) {
                return Err("expected ')'".to_string());
            }
            return Ok(filter);
        }
        let Some(Token::Ident(name)) = self.next() else {
            return Err("expected field name".to_string());
        };
        let Some(Token::Op(op)) = self.next() else {
            return Err("expected comparison operator".to_string());
        };
        let literal = match self.next() {
            Some(Token::Str(value)) => Literal::String(value),
            Some(Token::Ident(value)) => {
                if let Some(duration) = parse_duration(&value) {
                    Literal::Duration(duration)
                } else if let Ok(number) = value.parse::<f64>() {
                    Literal::Number(number)
                } else {
                    Literal::String(value)
                }
            }
            other => return Err(format!("expected literal, got {other:?}")),
        };
        let field = match name.as_str() {
            "resource.service.name" | "service" | "service.name" => Field::Service,
            "name" | "span.name" => Field::SpanName,
            "duration" => Field::Duration,
            "status" | "status.code" => Field::Status,
            other => {
                if let Some(attribute) = other.strip_prefix("span.") {
                    Field::Attribute(attribute.to_string())
                } else if let Some(attribute) = other.strip_prefix("resource.") {
                    Field::Attribute(attribute.to_string())
                } else {
                    Field::Attribute(other.to_string())
                }
            }
        };
        let op = match op.as_str() {
            "=" | "==" => Op::Eq,
            "!=" => Op::Neq,
            ">" => Op::Gt,
            ">=" => Op::Gte,
            "<" => Op::Lt,
            "<=" => Op::Lte,
            "=~" => Op::Regex,
            "!~" => Op::NotRegex,
            other => return Err(format!("unsupported operator {other}")),
        };
        Ok(TraceFilter::Condition(Condition { field, op, literal }))
    }
}

fn parse_duration(text: &str) -> Option<i64> {
    let split = text.find(|ch: char| !ch.is_ascii_digit() && ch != '.')?;
    let value: f64 = text[..split].parse().ok()?;
    let unit = &text[split..];
    let multiplier = match unit {
        "ns" => 1.0,
        "us" | "µs" => 1_000.0,
        "ms" => 1_000_000.0,
        "s" => 1_000_000_000.0,
        "m" => 60_000_000_000.0,
        "h" => 3_600_000_000_000.0,
        _ => return None,
    };
    Some((value * multiplier) as i64)
}
