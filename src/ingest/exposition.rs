use crate::tsdb::labels::LabelSet;

#[derive(Clone, Debug, PartialEq)]
pub struct ExposedSample {
    pub labels: LabelSet,
    pub value: f64,
    pub timestamp_ms: Option<i64>,
}

/// Parse the Prometheus text exposition format.
pub fn parse(input: &str) -> Result<Vec<ExposedSample>, String> {
    let mut out = Vec::new();
    for (line_number, raw_line) in input.lines().enumerate() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let line = strip_inline_comment(line);
        let parsed = parse_line(line).map_err(|error| format!("line {}: {error}", line_number + 1))?;
        out.push(parsed);
    }
    Ok(out)
}

fn strip_inline_comment(line: &str) -> &str {
    let bytes = line.as_bytes();
    let mut in_quotes = false;
    let mut escaped = false;
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if in_quotes {
            if escaped {
                escaped = false;
            } else if b == b'\\' {
                escaped = true;
            } else if b == b'"' {
                in_quotes = false;
            }
        } else if b == b'"' {
            in_quotes = true;
        } else if b == b' ' && i + 2 < bytes.len() && bytes[i + 1] == b'#' && bytes[i + 2] == b' ' {
            return &line[..i];
        }
        i += 1;
    }
    line
}

fn parse_line(line: &str) -> Result<ExposedSample, String> {
    let bytes = line.as_bytes();
    let mut position = 0usize;

    let name_start = position;
    while position < bytes.len() && is_metric_char(bytes[position]) {
        position += 1;
    }
    if position == name_start {
        return Err("missing metric name".to_string());
    }
    let name = &line[name_start..position];
    let mut labels: LabelSet = vec![("__name__".to_string(), name.to_string())];

    skip_spaces(bytes, &mut position);
    if position < bytes.len() && bytes[position] == b'{' {
        position += 1;
        loop {
            skip_spaces(bytes, &mut position);
            if position >= bytes.len() {
                return Err("unterminated label set".to_string());
            }
            if bytes[position] == b'}' {
                position += 1;
                break;
            }
            let label_name_start = position;
            while position < bytes.len() && is_metric_char(bytes[position]) {
                position += 1;
            }
            let label_name = &line[label_name_start..position];
            if label_name.is_empty() {
                return Err("missing label name".to_string());
            }
            skip_spaces(bytes, &mut position);
            if position >= bytes.len() || bytes[position] != b'=' {
                return Err(format!("expected '=' after label {label_name}"));
            }
            position += 1;
            skip_spaces(bytes, &mut position);
            if position >= bytes.len() || bytes[position] != b'"' {
                return Err(format!("expected quoted value for label {label_name}"));
            }
            position += 1;
            let mut value_bytes = Vec::new();
            let mut closed = false;
            while position < bytes.len() {
                match bytes[position] {
                    b'\\' => {
                        position += 1;
                        if position >= bytes.len() {
                            return Err("unterminated escape".to_string());
                        }
                        match bytes[position] {
                            b'n' => value_bytes.push(b'\n'),
                            b'\\' => value_bytes.push(b'\\'),
                            b'"' => value_bytes.push(b'"'),
                            other => value_bytes.push(other),
                        }
                        position += 1;
                    }
                    b'"' => {
                        position += 1;
                        closed = true;
                        break;
                    }
                    other => {
                        value_bytes.push(other);
                        position += 1;
                    }
                }
            }
            if !closed {
                return Err("unterminated label value".to_string());
            }
            let value = String::from_utf8(value_bytes).map_err(|_| "invalid UTF-8 in label value".to_string())?;
            labels.push((label_name.to_string(), value));
            skip_spaces(bytes, &mut position);
            if position < bytes.len() && bytes[position] == b',' {
                position += 1;
            } else if position < bytes.len() && bytes[position] != b'}' {
                return Err("expected ',' or '}' in label set".to_string());
            }
        }
    }

    let rest = line[position..].trim();
    if rest.is_empty() {
        return Err("missing value".to_string());
    }
    let mut parts = rest.split_whitespace();
    let value_text = parts.next().ok_or("missing value")?;
    let value = parse_value(value_text)?;
    let timestamp_ms = match parts.next() {
        Some(text) => Some(text.parse::<i64>().map_err(|_| format!("invalid timestamp {text}"))?),
        None => None,
    };
    let labels = crate::tsdb::labels::canonicalize(labels);
    Ok(ExposedSample {
        labels,
        value,
        timestamp_ms,
    })
}

fn parse_value(text: &str) -> Result<f64, String> {
    match text {
        "NaN" => Ok(f64::NAN),
        "+Inf" | "Inf" => Ok(f64::INFINITY),
        "-Inf" => Ok(f64::NEG_INFINITY),
        other => other.parse::<f64>().map_err(|_| format!("invalid value {other}")),
    }
}

fn is_metric_char(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_' || byte == b':'
}

fn skip_spaces(bytes: &[u8], position: &mut usize) {
    while *position < bytes.len() && (bytes[*position] == b' ' || bytes[*position] == b'\t') {
        *position += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_metrics_labels_and_timestamps() {
        let input = "# HELP up whether up\n# TYPE up gauge\nup{job=\"api\",method=\"GET\"} 1 1700000000000\ncpu 2.5\n";
        let samples = parse(input).unwrap();
        assert_eq!(samples.len(), 2);
        assert_eq!(samples[0].labels.len(), 3);
        assert_eq!(samples[0].value, 1.0);
        assert_eq!(samples[0].timestamp_ms, Some(1_700_000_000_000));
        assert_eq!(samples[1].value, 2.5);
        assert_eq!(samples[1].timestamp_ms, None);
    }

    #[test]
    fn parses_special_values_and_escapes() {
        let samples = parse("m{a=\"x\\\"y\\n\"} NaN\nn -Inf\n").unwrap();
        assert!(samples[0].value.is_nan());
        assert_eq!(samples[0].labels[1].1, "x\"y\n");
        assert_eq!(samples[1].value, f64::NEG_INFINITY);
    }
}
