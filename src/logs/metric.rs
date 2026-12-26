use std::collections::BTreeMap;

use super::LogsStore;
use super::query::{LogQuery, parse as parse_log_query};
use crate::storage::tier::parse_duration_ms;
use crate::tsdb::labels::LabelSet;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LogOp {
    CountOverTime,
    Rate,
    BytesOverTime,
    BytesRate,
    SumOverTime,
    AvgOverTime,
    MinOverTime,
    MaxOverTime,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AggOp {
    Sum,
    Avg,
    Min,
    Max,
    Count,
}

#[derive(Clone, Debug)]
pub struct MetricQuery {
    pub agg: Option<AggOp>,
    /// `Some((true, labels))` for `by`, `Some((false, labels))` for `without`.
    pub grouping: Option<(bool, Vec<String>)>,
    pub op: LogOp,
    pub inner: LogQuery,
    pub range_ms: i64,
}

#[derive(Clone, Debug)]
pub struct MetricSeries {
    pub labels: BTreeMap<String, String>,
    pub values: Vec<(i64, f64)>,
}

fn matching_paren(input: &str, open: usize) -> Option<usize> {
    let bytes = input.as_bytes();
    let mut depth = 0i32;
    let mut in_string = false;
    let mut index = open;
    while index < bytes.len() {
        match bytes[index] {
            b'"' => in_string = !in_string,
            b'(' if !in_string => depth += 1,
            b')' if !in_string => {
                depth -= 1;
                if depth == 0 {
                    return Some(index);
                }
            }
            _ => {}
        }
        index += 1;
    }
    None
}

/// Parse a LogQL metric query:
/// `sum by (level) (rate({job="api"} |= "error" [5m]))`.
pub fn parse_metric(input: &str) -> Result<MetricQuery, String> {
    let input = input.trim();
    let first_open = input
        .find('(')
        .ok_or_else(|| "metric query must contain a function call".to_string())?;
    let head = input[..first_open].trim();
    let first_word = head.split_whitespace().next().unwrap_or("");

    let (agg, grouping, inner_expr) = if let Some(op) = parse_agg(first_word) {
        let after = head[first_word.len()..].trim();
        let (grouping, pos) = if after.is_empty() {
            ((true, Vec::new()), first_open)
        } else if after.starts_with("by") || after.starts_with("without") {
            let close = matching_paren(input, first_open).ok_or_else(|| "unterminated grouping clause".to_string())?;
            let labels: Vec<String> = input[first_open + 1..close]
                .split(',')
                .map(|name| name.trim().to_string())
                .filter(|name| !name.is_empty())
                .collect();
            ((after.starts_with("by"), labels), close + 1)
        } else {
            return Err(format!("invalid grouping clause {after:?}"));
        };
        let rest = input[pos..].trim_start();
        if !rest.starts_with('(') {
            return Err("metric query is missing its inner function".to_string());
        }
        let open = input.len() - rest.len();
        let close = matching_paren(input, open).ok_or_else(|| "unterminated metric query".to_string())?;
        (Some(op), Some(grouping), input[open + 1..close].trim())
    } else {
        let close = matching_paren(input, first_open).ok_or_else(|| "unterminated metric query".to_string())?;
        if !head.is_empty() && parse_log_op(head).is_none() {
            return Err(format!("unknown LogQL metric function {head:?}"));
        }
        (None, None, input[first_open + 1..close].trim())
    };

    let (op, body) = if agg.is_some() {
        let Some(inner_open) = inner_expr.find('(') else {
            return Err("metric query is missing its inner function".to_string());
        };
        let fn_name = inner_expr[..inner_open].trim();
        let Some(op) = parse_log_op(fn_name) else {
            return Err(format!("unknown LogQL metric function {fn_name:?}"));
        };
        let inner_close =
            matching_paren(inner_expr, inner_open).ok_or_else(|| "unterminated inner metric function".to_string())?;
        (op, inner_expr[inner_open + 1..inner_close].trim())
    } else {
        let op = parse_log_op(head).ok_or_else(|| format!("unknown LogQL metric function {head:?}"))?;
        (op, inner_expr)
    };

    let range_open = body
        .rfind('[')
        .ok_or("metric query requires a range selector like [5m]")?;
    let range_close = body[range_open..]
        .find(']')
        .map(|index| range_open + index)
        .ok_or("unterminated range selector")?;
    let range_text = &body[range_open + 1..range_close];
    let range_ms = parse_duration_ms(range_text)
        .ok_or_else(|| format!("invalid range duration {range_text:?}"))?
        .max(1);
    let selector = body[..range_open].trim();
    let inner = parse_log_query(selector)?;

    Ok(MetricQuery {
        agg,
        grouping,
        op,
        inner,
        range_ms,
    })
}

fn parse_agg(name: &str) -> Option<AggOp> {
    match name {
        "sum" => Some(AggOp::Sum),
        "avg" => Some(AggOp::Avg),
        "min" => Some(AggOp::Min),
        "max" => Some(AggOp::Max),
        "count" => Some(AggOp::Count),
        _ => None,
    }
}

fn parse_log_op(name: &str) -> Option<LogOp> {
    match name {
        "count_over_time" => Some(LogOp::CountOverTime),
        "rate" => Some(LogOp::Rate),
        "bytes_over_time" => Some(LogOp::BytesOverTime),
        "bytes_rate" => Some(LogOp::BytesRate),
        "sum_over_time" => Some(LogOp::SumOverTime),
        "avg_over_time" => Some(LogOp::AvgOverTime),
        "min_over_time" => Some(LogOp::MinOverTime),
        "max_over_time" => Some(LogOp::MaxOverTime),
        _ => None,
    }
}

/// Evaluate a metric query over `[start_ns, end_ns]` with `step_ns` resolution.
pub fn eval_metric(
    store: &LogsStore,
    query: &MetricQuery,
    start_ns: i64,
    end_ns: i64,
    step_ns: i64,
) -> Result<Vec<MetricSeries>, String> {
    let step_ns = step_ns.max(1_000_000);
    let range_ns = query.range_ms.saturating_mul(1_000_000);
    const MAX_METRIC_STEPS: i64 = 11_000;
    if end_ns >= start_ns && (end_ns - start_ns) / step_ns > MAX_METRIC_STEPS {
        return Err(format!(
            "exceeded maximum resolution of {MAX_METRIC_STEPS} points per series"
        ));
    }
    let mut steps: Vec<i64> = Vec::new();
    let mut timestamp = start_ns - (start_ns % step_ns);
    while timestamp <= end_ns {
        steps.push(timestamp);
        timestamp = match timestamp.checked_add(step_ns) {
            Some(next) => next,
            None => break,
        };
    }
    if steps.is_empty() {
        steps.push(end_ns);
    }

    let mut series: BTreeMap<LabelSet, Vec<Option<f64>>> = BTreeMap::new();
    for (step_index, &step) in steps.iter().enumerate() {
        let window_start = step - range_ns;
        let results = store.query(&query.inner, window_start, step, usize::MAX)?;
        let mut bucket: BTreeMap<LabelSet, Vec<f64>> = BTreeMap::new();
        for stream in results {
            for entry in stream.entries {
                let extracted = query.inner.extract(&entry.line, &entry.attributes);
                let mut labels = stream.labels.clone();
                for name in query
                    .grouping
                    .as_ref()
                    .map(|(_, names)| names.as_slice())
                    .unwrap_or(&[])
                {
                    if let Some(value) = extracted.get(name) {
                        labels.retain(|(key, _)| key != name);
                        labels.push((name.clone(), value.clone()));
                    }
                }
                let labels = crate::tsdb::labels::canonicalize(labels);
                bucket.entry(labels).or_default().push(match query.op {
                    LogOp::BytesOverTime | LogOp::BytesRate => entry.line.len() as f64,
                    LogOp::SumOverTime | LogOp::AvgOverTime | LogOp::MinOverTime | LogOp::MaxOverTime => {
                        query.inner.unwrap_value(&entry.line, &entry.attributes).unwrap_or(0.0)
                    }
                    _ => 1.0,
                });
            }
        }
        for (labels, values) in bucket {
            let value = match query.op {
                LogOp::CountOverTime => values.len() as f64,
                LogOp::Rate => values.len() as f64 / (query.range_ms as f64 / 1000.0),
                LogOp::BytesOverTime => values.iter().sum(),
                LogOp::BytesRate => values.iter().sum::<f64>() / (query.range_ms as f64 / 1000.0),
                LogOp::SumOverTime => values.iter().sum(),
                LogOp::AvgOverTime => values.iter().sum::<f64>() / values.len() as f64,
                LogOp::MinOverTime => values.iter().cloned().fold(f64::INFINITY, f64::min),
                LogOp::MaxOverTime => values.iter().cloned().fold(f64::NEG_INFINITY, f64::max),
            };
            series.entry(labels).or_insert_with(|| vec![None; steps.len()])[step_index] = Some(value);
        }
    }

    let mut output: Vec<MetricSeries> = Vec::new();
    for (labels, values) in series {
        let labels_map: BTreeMap<String, String> = labels.into_iter().filter(|(name, _)| name != "__name__").collect();
        let values: Vec<(i64, f64)> = steps
            .iter()
            .zip(values.iter())
            .map(|(step, value)| (*step / 1_000_000, value.unwrap_or(0.0)))
            .collect();
        output.push(MetricSeries {
            labels: labels_map,
            values,
        });
    }

    if let Some(agg) = query.agg {
        output = aggregate(output, agg, query.grouping.as_ref());
    }
    Ok(output)
}

fn aggregate(input: Vec<MetricSeries>, agg: AggOp, grouping: Option<&(bool, Vec<String>)>) -> Vec<MetricSeries> {
    let mut groups: BTreeMap<BTreeMap<String, String>, Vec<&MetricSeries>> = BTreeMap::new();
    for series in &input {
        let key = match grouping {
            Some((true, names)) if !names.is_empty() => series
                .labels
                .iter()
                .filter(|(name, _)| names.contains(name))
                .map(|(name, value)| (name.clone(), value.clone()))
                .collect(),
            Some((false, names)) => series
                .labels
                .iter()
                .filter(|(name, _)| !names.contains(name))
                .map(|(name, value)| (name.clone(), value.clone()))
                .collect(),
            _ => BTreeMap::new(),
        };
        groups.entry(key).or_default().push(series);
    }
    groups
        .into_iter()
        .map(|(labels, members)| {
            let length = members.first().map(|series| series.values.len()).unwrap_or(0);
            let values = (0..length)
                .map(|index| {
                    let column: Vec<f64> = members
                        .iter()
                        .filter_map(|series| series.values.get(index).map(|(_, value)| *value))
                        .collect();
                    let value = match agg {
                        AggOp::Sum => column.iter().sum(),
                        AggOp::Avg => {
                            if column.is_empty() {
                                0.0
                            } else {
                                column.iter().sum::<f64>() / column.len() as f64
                            }
                        }
                        AggOp::Min => column.iter().cloned().fold(f64::INFINITY, f64::min),
                        AggOp::Max => column.iter().cloned().fold(f64::NEG_INFINITY, f64::max),
                        AggOp::Count => column.len() as f64,
                    };
                    let timestamp = members[0].values[index].0;
                    (timestamp, value)
                })
                .collect();
            MetricSeries { labels, values }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::logs::LogEntry;

    #[test]
    fn parses_metric_queries() {
        let query = parse_metric("sum by (level) (count_over_time({job=\"api\"} |= \"error\" [5m]))").unwrap();
        assert_eq!(query.agg, Some(AggOp::Sum));
        assert_eq!(query.op, LogOp::CountOverTime);
        assert_eq!(query.range_ms, 300_000);
        assert_eq!(query.grouping, Some((true, vec!["level".to_string()])));

        let query = parse_metric("rate({job=\"api\"}[1m])").unwrap();
        assert!(query.agg.is_none());
        assert_eq!(query.op, LogOp::Rate);
        assert_eq!(query.range_ms, 60_000);

        assert!(parse_metric("nope({job=\"api\"}[5m])").is_err());
    }

    #[test]
    fn evaluates_count_and_rate() {
        let dir = std::env::temp_dir().join(format!("rusttel-logmetric-{}", ulid::Ulid::generate()));
        std::fs::create_dir_all(&dir).unwrap();
        let store = LogsStore::open(&dir).unwrap();
        let labels = vec![
            ("job".to_string(), "api".to_string()),
            ("level".to_string(), "error".to_string()),
        ];
        let entries: Vec<LogEntry> = (0..4)
            .map(|index| LogEntry {
                ts_ns: 1_000_000_000 + index * 1_000_000_000,
                line: format!("error {index}"),
                attributes: BTreeMap::new(),
                labels: labels.clone(),
            })
            .collect();
        store.push(entries).unwrap();
        store.flush().unwrap();
        let query = parse_metric("sum by (level) (count_over_time({job=\"api\"} |= \"error\" [5s]))").unwrap();
        let result = eval_metric(&store, &query, 0, 5_000_000_000, 5_000_000_000).unwrap();
        assert_eq!(result.len(), 1);
        assert_eq!(result[0].labels.get("level").map(String::as_str), Some("error"));
        assert_eq!(result[0].values.last().unwrap().1, 4.0);
        let _ = std::fs::remove_dir_all(dir);
    }
}
