#[derive(Clone, Debug, PartialEq)]
pub enum Token {
    Ident(String),
    Number(f64),
    Duration(i64),
    Str(String),
    Plus,
    Minus,
    Star,
    Slash,
    Percent,
    Caret,
    Eq,
    Neq,
    Lte,
    Gte,
    Lt,
    Gt,
    EqRegex,
    NeqRegex,
    LParen,
    RParen,
    LBrace,
    RBrace,
    LBracket,
    RBracket,
    Comma,
}

pub fn tokenize(input: &str) -> Result<Vec<Token>, String> {
    let bytes = input.as_bytes();
    let mut position = 0usize;
    let mut tokens = Vec::new();
    while position < bytes.len() {
        let byte = bytes[position];
        if byte.is_ascii_whitespace() {
            position += 1;
            continue;
        }
        if byte == b'#' {
            while position < bytes.len() && bytes[position] != b'\n' {
                position += 1;
            }
            continue;
        }
        if byte.is_ascii_digit() || (byte == b'.' && position + 1 < bytes.len() && bytes[position + 1].is_ascii_digit())
        {
            if let Some((duration_ms, consumed)) = try_duration(&input[position..]) {
                tokens.push(Token::Duration(duration_ms));
                position += consumed;
                continue;
            }
            let (number, consumed) = parse_number(&input[position..])?;
            tokens.push(Token::Number(number));
            position += consumed;
            continue;
        }
        if byte.is_ascii_alphabetic() || byte == b'_' || byte == b':' {
            let start = position;
            while position < bytes.len()
                && (bytes[position].is_ascii_alphanumeric() || bytes[position] == b'_' || bytes[position] == b':')
            {
                position += 1;
            }
            tokens.push(Token::Ident(input[start..position].to_string()));
            continue;
        }
        if byte == b'"' || byte == b'\'' || byte == b'`' {
            let (text, consumed) = parse_string(&input[position..])?;
            tokens.push(Token::Str(text));
            position += consumed;
            continue;
        }
        let rest = &input[position..];
        let (token, consumed) = if rest.starts_with("==") {
            (Token::Eq, 2)
        } else if rest.starts_with("=~") {
            (Token::EqRegex, 2)
        } else if rest.starts_with("!=") {
            (Token::Neq, 2)
        } else if rest.starts_with("!~") {
            (Token::NeqRegex, 2)
        } else if rest.starts_with("<=") {
            (Token::Lte, 2)
        } else if rest.starts_with(">=") {
            (Token::Gte, 2)
        } else {
            match byte {
                b'+' => (Token::Plus, 1),
                b'-' => (Token::Minus, 1),
                b'*' => (Token::Star, 1),
                b'/' => (Token::Slash, 1),
                b'%' => (Token::Percent, 1),
                b'^' => (Token::Caret, 1),
                b'=' => (Token::Eq, 1),
                b'<' => (Token::Lt, 1),
                b'>' => (Token::Gt, 1),
                b'(' => (Token::LParen, 1),
                b')' => (Token::RParen, 1),
                b'{' => (Token::LBrace, 1),
                b'}' => (Token::RBrace, 1),
                b'[' => (Token::LBracket, 1),
                b']' => (Token::RBracket, 1),
                b',' => (Token::Comma, 1),
                other => return Err(format!("unexpected character {:?}", other as char)),
            }
        };
        tokens.push(token);
        position += consumed;
    }
    Ok(tokens)
}

fn parse_number(input: &str) -> Result<(f64, usize), String> {
    let bytes = input.as_bytes();
    let mut position = 0usize;
    while position < bytes.len() && bytes[position].is_ascii_digit() {
        position += 1;
    }
    if position < bytes.len() && bytes[position] == b'.' {
        position += 1;
        while position < bytes.len() && bytes[position].is_ascii_digit() {
            position += 1;
        }
    }
    if position < bytes.len() && (bytes[position] == b'e' || bytes[position] == b'E') {
        let mut exponent = position + 1;
        if exponent < bytes.len() && (bytes[exponent] == b'+' || bytes[exponent] == b'-') {
            exponent += 1;
        }
        let digits_start = exponent;
        while exponent < bytes.len() && bytes[exponent].is_ascii_digit() {
            exponent += 1;
        }
        if exponent > digits_start {
            position = exponent;
        }
    }
    let number = input[..position]
        .parse::<f64>()
        .map_err(|_| format!("invalid number {:?}", &input[..position]))?;
    Ok((number, position))
}

fn try_duration(input: &str) -> Option<(i64, usize)> {
    let bytes = input.as_bytes();
    let mut position = 0usize;
    let mut total: i64 = 0;
    let mut matched_any = false;
    loop {
        let digits_start = position;
        while position < bytes.len() && bytes[position].is_ascii_digit() {
            position += 1;
        }
        if position == digits_start {
            break;
        }
        let value: i64 = input[digits_start..position].parse().ok()?;
        let unit_start = position;
        while position < bytes.len() && bytes[position].is_ascii_alphabetic() {
            position += 1;
        }
        let unit = &input[unit_start..position];
        let multiplier = match unit {
            "ms" => 1,
            "s" => 1000,
            "m" => 60_000,
            "h" => 3_600_000,
            "d" => 86_400_000,
            "w" => 604_800_000,
            "y" => 31_536_000_000,
            _ => return None,
        };
        total = total.checked_add(value.checked_mul(multiplier)?)?;
        matched_any = true;
        if position >= bytes.len() || !bytes[position].is_ascii_digit() {
            break;
        }
    }
    if matched_any { Some((total, position)) } else { None }
}

fn parse_string(input: &str) -> Result<(String, usize), String> {
    let quote = input.as_bytes()[0];
    if quote == b'`' {
        let end = input[1..].find('`').ok_or("unterminated raw string")?;
        return Ok((input[1..1 + end].to_string(), end + 2));
    }
    let mut out = String::new();
    let mut chars = input[1..].char_indices();
    while let Some((index, ch)) = chars.next() {
        if ch == quote as char {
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
                '\'' => out.push('\''),
                other => out.push(other),
            }
        } else {
            out.push(ch);
        }
    }
    Err("unterminated string".to_string())
}
