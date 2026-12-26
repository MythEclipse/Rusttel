use std::collections::{BTreeMap, HashMap};

use regex::Regex;

use super::parser::{AggOp, BinaryOp, Expr, Grouping, Modifier, Selector, UnaryOp, VectorMatching, parse};
use crate::tsdb::Tsdb;
use crate::tsdb::labels::{LabelSet, canonicalize};

pub const LOOKBACK_MS: i64 = 300_000;

#[derive(Clone, Debug)]
pub enum Value {
    Scalar(f64),
    String(String),
    Vector(Vec<InstantSample>),
    Matrix(Vec<RangeSeries>),
}

#[derive(Clone, Debug)]
pub struct InstantSample {
    pub labels: LabelSet,
    pub ts_ms: i64,
    pub value: f64,
}

#[derive(Clone, Debug)]
pub struct RangeSeries {
    pub labels: LabelSet,
    pub samples: Vec<(i64, f64)>,
}

pub fn eval_query(tsdb: &Tsdb, query: &str, ts_ms: i64) -> Result<Value, String> {
    let expr = parse(query)?;
    eval_instant(tsdb, &expr, ts_ms)
}

pub fn eval_instant(tsdb: &Tsdb, expr: &Expr, ts_ms: i64) -> Result<Value, String> {
    eval(tsdb, expr, ts_ms)
}

/// Evaluate a range query at each step and merge instant-vector results into series.
pub fn eval_range(
    tsdb: &Tsdb,
    query: &str,
    start_ms: i64,
    end_ms: i64,
    step_ms: i64,
) -> Result<Vec<RangeSeries>, String> {
    if step_ms <= 0 {
        return Err("step must be positive".to_string());
    }
    const MAX_RANGE_STEPS: i64 = 11_000;
    if end_ms >= start_ms && (end_ms - start_ms) / step_ms > MAX_RANGE_STEPS {
        return Err(format!(
            "exceeded maximum resolution of {MAX_RANGE_STEPS} points per timeseries"
        ));
    }
    let expr = parse(query)?;
    let mut series: BTreeMap<LabelSet, Vec<(i64, f64)>> = BTreeMap::new();
    let mut ts = start_ms;
    while ts <= end_ms {
        match eval(tsdb, &expr, ts)? {
            Value::Vector(vector) => {
                for sample in vector {
                    series.entry(sample.labels).or_default().push((ts, sample.value));
                }
            }
            Value::Scalar(value) => {
                series.entry(Vec::new()).or_default().push((ts, value));
            }
            Value::Matrix(_) => return Err("range query expression must return a vector or scalar".to_string()),
            Value::String(_) => return Err("range query expression must return a vector or scalar".to_string()),
        }
        ts += step_ms;
    }
    Ok(series
        .into_iter()
        .map(|(labels, samples)| RangeSeries { labels, samples })
        .collect())
}

fn eval(tsdb: &Tsdb, expr: &Expr, ts_ms: i64) -> Result<Value, String> {
    match expr {
        Expr::Number(value) => Ok(Value::Scalar(*value)),
        Expr::String(value) => Ok(Value::String(value.clone())),
        Expr::Selector(selector) => eval_selector(tsdb, selector, ts_ms),
        Expr::Unary { op, expr } => {
            let value = eval(tsdb, expr, ts_ms)?;
            match op {
                UnaryOp::Plus => Ok(value),
                UnaryOp::Minus => Ok(match value {
                    Value::Scalar(number) => Value::Scalar(-number),
                    Value::Vector(mut vector) => {
                        for sample in &mut vector {
                            sample.value = -sample.value;
                        }
                        Value::Vector(vector)
                    }
                    Value::Matrix(mut matrix) => {
                        for series in &mut matrix {
                            for sample in &mut series.samples {
                                sample.1 = -sample.1;
                            }
                        }
                        Value::Matrix(matrix)
                    }
                    other => other,
                }),
            }
        }
        Expr::Binary {
            op,
            lhs,
            rhs,
            modifier,
            matching,
        } => {
            let left = eval(tsdb, lhs, ts_ms)?;
            let right = eval(tsdb, rhs, ts_ms)?;
            eval_binary(*op, left, right, *modifier, matching, ts_ms)
        }
        Expr::Aggregate {
            op,
            expr,
            param,
            grouping,
        } => {
            let vector = eval_vector(tsdb, expr, ts_ms)?;
            let param = match param {
                Some(param) => Some(eval(tsdb, param, ts_ms)?),
                None => None,
            };
            eval_aggregate(*op, vector, param, grouping, ts_ms)
        }
        Expr::Call { name, args } => eval_call(tsdb, name, args, ts_ms),
    }
}

fn eval_vector(tsdb: &Tsdb, expr: &Expr, ts_ms: i64) -> Result<Vec<InstantSample>, String> {
    match eval(tsdb, expr, ts_ms)? {
        Value::Vector(vector) => Ok(vector),
        other => Err(format!("expected instant vector, got {other:?}")),
    }
}

fn eval_matrix(tsdb: &Tsdb, expr: &Expr, ts_ms: i64) -> Result<Vec<RangeSeries>, String> {
    match eval(tsdb, expr, ts_ms)? {
        Value::Matrix(matrix) => Ok(matrix),
        other => Err(format!("expected range vector, got {other:?}")),
    }
}

fn eval_scalar(tsdb: &Tsdb, expr: &Expr, ts_ms: i64) -> Result<f64, String> {
    match eval(tsdb, expr, ts_ms)? {
        Value::Scalar(value) => Ok(value),
        Value::Vector(vector) if vector.len() == 1 => Ok(vector[0].value),
        other => Err(format!("expected scalar, got {other:?}")),
    }
}

fn eval_string(tsdb: &Tsdb, expr: &Expr, ts_ms: i64) -> Result<String, String> {
    match eval(tsdb, expr, ts_ms)? {
        Value::String(value) => Ok(value),
        other => Err(format!("expected string, got {other:?}")),
    }
}

fn eval_selector(tsdb: &Tsdb, selector: &Selector, ts_ms: i64) -> Result<Value, String> {
    let end = ts_ms - selector.offset_ms;
    let start = match selector.range_ms {
        Some(range) => end - range,
        None => end - LOOKBACK_MS,
    };
    let rows = tsdb.query(&selector.matchers, start, end)?;
    match selector.range_ms {
        Some(_) => Ok(Value::Matrix(
            rows.into_iter()
                .map(|(labels, samples)| RangeSeries { labels, samples })
                .collect(),
        )),
        None => {
            let mut out = Vec::new();
            for (labels, samples) in rows {
                if let Some((ts, value)) = samples.iter().rev().find(|(ts, _)| *ts <= end) {
                    out.push(InstantSample {
                        labels,
                        ts_ms: *ts,
                        value: *value,
                    });
                }
            }
            Ok(Value::Vector(out))
        }
    }
}

fn strip_name(labels: &LabelSet) -> LabelSet {
    labels.iter().filter(|(name, _)| name != "__name__").cloned().collect()
}

fn match_key(labels: &LabelSet, matching: &VectorMatching) -> LabelSet {
    let key: LabelSet = if matching.on {
        labels
            .iter()
            .filter(|(name, _)| matching.labels.iter().any(|label| label == name))
            .cloned()
            .collect()
    } else {
        labels
            .iter()
            .filter(|(name, _)| name != "__name__" && !matching.labels.iter().any(|label| label == name))
            .cloned()
            .collect()
    };
    canonicalize(key)
}

fn apply_op(op: BinaryOp, lhs: f64, rhs: f64) -> f64 {
    match op {
        BinaryOp::Add => lhs + rhs,
        BinaryOp::Sub => lhs - rhs,
        BinaryOp::Mul => lhs * rhs,
        BinaryOp::Div => lhs / rhs,
        BinaryOp::Mod => lhs % rhs,
        BinaryOp::Pow => lhs.powf(rhs),
        BinaryOp::Eq => f64::from(lhs == rhs),
        BinaryOp::Neq => f64::from(lhs != rhs),
        BinaryOp::Lt => f64::from(lhs < rhs),
        BinaryOp::Lte => f64::from(lhs <= rhs),
        BinaryOp::Gt => f64::from(lhs > rhs),
        BinaryOp::Gte => f64::from(lhs >= rhs),
        BinaryOp::And | BinaryOp::Or | BinaryOp::Unless => f64::NAN,
    }
}

fn compare(op: BinaryOp, lhs: f64, rhs: f64) -> bool {
    match op {
        BinaryOp::Eq => lhs == rhs,
        BinaryOp::Neq => lhs != rhs,
        BinaryOp::Lt => lhs < rhs,
        BinaryOp::Lte => lhs <= rhs,
        BinaryOp::Gt => lhs > rhs,
        BinaryOp::Gte => lhs >= rhs,
        _ => false,
    }
}

fn eval_binary(
    op: BinaryOp,
    left: Value,
    right: Value,
    modifier: Modifier,
    matching: &VectorMatching,
    ts_ms: i64,
) -> Result<Value, String> {
    if op.is_set() {
        let (Value::Vector(lhs), Value::Vector(rhs)) = (left, right) else {
            return Err("set operators require instant vectors".to_string());
        };
        let mut rhs_keys: HashMap<LabelSet, ()> = HashMap::new();
        for sample in &rhs {
            rhs_keys.insert(match_key(&sample.labels, matching), ());
        }
        return Ok(Value::Vector(match op {
            BinaryOp::And => lhs
                .into_iter()
                .filter(|sample| rhs_keys.contains_key(&match_key(&sample.labels, matching)))
                .collect(),
            BinaryOp::Unless => lhs
                .into_iter()
                .filter(|sample| !rhs_keys.contains_key(&match_key(&sample.labels, matching)))
                .collect(),
            BinaryOp::Or => {
                let lhs_keys: HashMap<LabelSet, ()> = lhs
                    .iter()
                    .map(|sample| (match_key(&sample.labels, matching), ()))
                    .collect();
                let mut out = lhs;
                out.extend(
                    rhs.into_iter()
                        .filter(|sample| !lhs_keys.contains_key(&match_key(&sample.labels, matching))),
                );
                out
            }
            _ => unreachable!(),
        }));
    }

    let is_comparison = op.is_comparison();
    let bool_modifier = modifier == Modifier::Bool;
    match (left, right) {
        (Value::Scalar(lhs), Value::Scalar(rhs)) => {
            if is_comparison && !bool_modifier {
                return Ok(Value::Scalar(if compare(op, lhs, rhs) { lhs } else { f64::NAN }));
            }
            Ok(Value::Scalar(apply_op(op, lhs, rhs)))
        }
        (Value::Vector(vector), Value::Scalar(scalar)) => {
            let mut out = Vec::new();
            for mut sample in vector {
                let value = sample.value;
                if is_comparison && !bool_modifier {
                    if compare(op, value, scalar) {
                        out.push(sample);
                    }
                } else {
                    sample.value = apply_op(op, value, scalar);
                    if !is_comparison {
                        sample.labels = strip_name(&sample.labels);
                    }
                    out.push(sample);
                }
            }
            Ok(Value::Vector(out))
        }
        (Value::Scalar(scalar), Value::Vector(vector)) => {
            let mut out = Vec::new();
            for mut sample in vector {
                let value = sample.value;
                if is_comparison && !bool_modifier {
                    if compare(op, scalar, value) {
                        out.push(sample);
                    }
                } else {
                    sample.value = apply_op(op, scalar, value);
                    if !is_comparison {
                        sample.labels = strip_name(&sample.labels);
                    }
                    out.push(sample);
                }
            }
            Ok(Value::Vector(out))
        }
        (Value::Vector(lhs), Value::Vector(rhs)) => {
            let mut rhs_map: HashMap<LabelSet, Vec<InstantSample>> = HashMap::new();
            for sample in rhs {
                rhs_map
                    .entry(match_key(&sample.labels, matching))
                    .or_default()
                    .push(sample);
            }
            let mut lhs_counts: BTreeMap<LabelSet, usize> = BTreeMap::new();
            for sample in &lhs {
                *lhs_counts.entry(match_key(&sample.labels, matching)).or_insert(0) += 1;
            }
            let mut out = Vec::new();
            for left_sample in lhs {
                let key = match_key(&left_sample.labels, matching);
                let Some(right_samples) = rhs_map.get(&key) else {
                    continue;
                };
                if right_samples.len() > 1 && !matching.group_right {
                    return Err("many-to-many matching not allowed: use group_right".to_string());
                }
                if matching.group_right && lhs_counts.get(&key).copied().unwrap_or(0) > 1 {
                    return Err("many-to-many matching not allowed: multiple left samples for group_right".to_string());
                }
                for right_sample in right_samples {
                    if is_comparison && !bool_modifier {
                        if compare(op, left_sample.value, right_sample.value) {
                            out.push(left_sample.clone());
                        }
                    } else {
                        let mut labels = if matching.group_right {
                            right_sample.labels.clone()
                        } else {
                            left_sample.labels.clone()
                        };
                        let other_labels = if matching.group_right {
                            &left_sample.labels
                        } else {
                            &right_sample.labels
                        };
                        labels = strip_name(&labels);
                        if matching.on && !matching.group_left && !matching.group_right {
                            labels.retain(|(name, _)| matching.labels.iter().any(|label| label == name));
                        }
                        if (matching.group_left || matching.group_right) && !matching.include.is_empty() {
                            for extra in &matching.include {
                                if let Some((_, value)) = other_labels.iter().find(|(name, _)| name == extra) {
                                    labels.retain(|(name, _)| name != extra);
                                    labels.push((extra.clone(), value.clone()));
                                }
                            }
                            labels = canonicalize(labels);
                        }
                        out.push(InstantSample {
                            labels,
                            ts_ms,
                            value: apply_op(op, left_sample.value, right_sample.value),
                        });
                    }
                }
            }
            Ok(Value::Vector(out))
        }
        (left, right) => {
            let _ = (left, right);
            Err("unsupported binary operation between vector and matrix".to_string())
        }
    }
}

fn group_labels(labels: &LabelSet, grouping: &Grouping) -> LabelSet {
    let mut out: LabelSet = match grouping {
        Grouping::None => Vec::new(),
        Grouping::By(names) => labels
            .iter()
            .filter(|(name, _)| names.iter().any(|wanted| wanted == name))
            .cloned()
            .collect(),
        Grouping::Without(names) => labels
            .iter()
            .filter(|(name, _)| name != "__name__" && !names.iter().any(|excluded| excluded == name))
            .cloned()
            .collect(),
    };
    canonicalize(std::mem::take(&mut out))
}

fn quantile(phi: f64, mut values: Vec<f64>) -> f64 {
    if values.is_empty() {
        return f64::NAN;
    }
    if phi.is_nan() {
        return f64::NAN;
    }
    if phi < 0.0 {
        return f64::NEG_INFINITY;
    }
    if phi > 1.0 {
        return f64::INFINITY;
    }
    values.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let rank = phi * (values.len() - 1) as f64;
    let lower = rank.floor() as usize;
    let upper = rank.ceil() as usize;
    if lower == upper {
        values[lower]
    } else {
        values[lower] + (values[upper] - values[lower]) * (rank - lower as f64)
    }
}

fn eval_aggregate(
    op: AggOp,
    vector: Vec<InstantSample>,
    param: Option<Value>,
    grouping: &Grouping,
    ts_ms: i64,
) -> Result<Value, String> {
    let mut groups: BTreeMap<LabelSet, Vec<InstantSample>> = BTreeMap::new();
    for sample in vector {
        groups
            .entry(group_labels(&sample.labels, grouping))
            .or_default()
            .push(sample);
    }

    let mut out = Vec::new();
    match op {
        AggOp::Topk | AggOp::Bottomk => {
            let k = match param {
                Some(Value::Scalar(value)) => value as usize,
                _ => return Err("topk/bottomk require a scalar parameter".to_string()),
            };
            for (_, mut samples) in groups {
                samples.sort_by(|a, b| {
                    if op == AggOp::Topk {
                        b.value.partial_cmp(&a.value).unwrap_or(std::cmp::Ordering::Equal)
                    } else {
                        a.value.partial_cmp(&b.value).unwrap_or(std::cmp::Ordering::Equal)
                    }
                });
                out.extend(samples.into_iter().take(k));
            }
        }
        AggOp::CountValues => {
            let label_name = match param {
                Some(Value::String(name)) => name,
                _ => return Err("count_values requires a string parameter".to_string()),
            };
            for (key, samples) in groups {
                let mut counts: BTreeMap<String, usize> = BTreeMap::new();
                for sample in &samples {
                    let value = format_value(sample.value);
                    *counts.entry(value).or_default() += 1;
                }
                for (value, count) in counts {
                    let mut labels = key.clone();
                    labels.push((label_name.clone(), value));
                    out.push(InstantSample {
                        labels: canonicalize(labels),
                        ts_ms,
                        value: count as f64,
                    });
                }
            }
        }
        _ => {
            for (key, samples) in groups {
                let values: Vec<f64> = samples.iter().map(|sample| sample.value).collect();
                let value = match op {
                    AggOp::Sum => values.iter().sum(),
                    AggOp::Avg => values.iter().sum::<f64>() / values.len() as f64,
                    AggOp::Min => values.iter().copied().fold(f64::INFINITY, f64::min),
                    AggOp::Max => values.iter().copied().fold(f64::NEG_INFINITY, f64::max),
                    AggOp::Count => values.len() as f64,
                    AggOp::Group => 1.0,
                    AggOp::Stdvar | AggOp::Stddev => {
                        let mean = values.iter().sum::<f64>() / values.len() as f64;
                        let variance =
                            values.iter().map(|v| (v - mean) * (v - mean)).sum::<f64>() / values.len() as f64;
                        if op == AggOp::Stddev { variance.sqrt() } else { variance }
                    }
                    AggOp::Quantile => {
                        let phi = match param {
                            Some(Value::Scalar(value)) => value,
                            _ => return Err("quantile requires a scalar parameter".to_string()),
                        };
                        quantile(phi, values)
                    }
                    _ => unreachable!(),
                };
                out.push(InstantSample {
                    labels: key,
                    ts_ms,
                    value,
                });
            }
        }
    }
    out.sort_by(|a, b| a.labels.cmp(&b.labels));
    Ok(Value::Vector(out))
}

fn format_value(value: f64) -> String {
    if value.fract() == 0.0 && value.is_finite() {
        format!("{}", value as i64)
    } else {
        format!("{value}")
    }
}

fn counter_delta(samples: &[(i64, f64)]) -> f64 {
    let mut total = 0.0;
    for pair in samples.windows(2) {
        let previous = pair[0].1;
        let current = pair[1].1;
        if current >= previous {
            total += current - previous;
        } else {
            total += current;
        }
    }
    total
}

fn eval_call(tsdb: &Tsdb, name: &str, args: &[Expr], ts_ms: i64) -> Result<Value, String> {
    match name {
        "rate" | "irate" | "increase" | "delta" | "idelta" | "deriv" | "resets" | "changes" | "avg_over_time"
        | "sum_over_time" | "min_over_time" | "max_over_time" | "count_over_time" | "last_over_time"
        | "stddev_over_time" | "stdvar_over_time" | "present_over_time" => {
            let matrix = eval_matrix(tsdb, args.first().ok_or("missing range vector argument")?, ts_ms)?;
            Ok(Value::Vector(apply_range_function(name, matrix, args, tsdb, ts_ms)?))
        }
        "quantile_over_time" => {
            let phi = eval_scalar(tsdb, args.first().ok_or("missing quantile")?, ts_ms)?;
            let matrix = eval_matrix(tsdb, args.get(1).ok_or("missing range vector")?, ts_ms)?;
            let mut out = Vec::new();
            for series in matrix {
                let values: Vec<f64> = series.samples.iter().map(|(_, value)| *value).collect();
                if values.is_empty() {
                    continue;
                }
                out.push(InstantSample {
                    labels: strip_name(&series.labels),
                    ts_ms,
                    value: quantile(phi, values),
                });
            }
            Ok(Value::Vector(out))
        }
        "absent_over_time" => {
            let matrix = eval_matrix(tsdb, args.first().ok_or("missing range vector")?, ts_ms)?;
            if matrix.is_empty() {
                Ok(Value::Vector(vec![InstantSample {
                    labels: Vec::new(),
                    ts_ms,
                    value: 1.0,
                }]))
            } else {
                Ok(Value::Vector(Vec::new()))
            }
        }
        "histogram_quantile" => {
            let phi = eval_scalar(tsdb, args.first().ok_or("missing quantile")?, ts_ms)?;
            let vector = eval_vector(tsdb, args.get(1).ok_or("missing vector")?, ts_ms)?;
            Ok(Value::Vector(histogram_quantile(phi, vector)))
        }
        "label_replace" => {
            let vector = eval_vector(tsdb, args.first().ok_or("missing vector")?, ts_ms)?;
            let dst = eval_string(tsdb, args.get(1).ok_or("missing dst")?, ts_ms)?;
            let replacement = eval_string(tsdb, args.get(2).ok_or("missing replacement")?, ts_ms)?;
            let src = eval_string(tsdb, args.get(3).ok_or("missing src")?, ts_ms)?;
            let pattern = eval_string(tsdb, args.get(4).ok_or("missing regex")?, ts_ms)?;
            let regex = Regex::new(&format!("^(?:{pattern})$")).map_err(|error| format!("invalid regex: {error}"))?;
            Ok(Value::Vector(label_replace(vector, &dst, &replacement, &src, &regex)))
        }
        "label_join" => {
            let vector = eval_vector(tsdb, args.first().ok_or("missing vector")?, ts_ms)?;
            let dst = eval_string(tsdb, args.get(1).ok_or("missing dst")?, ts_ms)?;
            let separator = eval_string(tsdb, args.get(2).ok_or("missing separator")?, ts_ms)?;
            let mut sources = Vec::new();
            for arg in args.iter().skip(3) {
                sources.push(eval_string(tsdb, arg, ts_ms)?);
            }
            Ok(Value::Vector(label_join(vector, &dst, &separator, &sources)))
        }
        "time" => Ok(Value::Scalar(ts_ms as f64 / 1000.0)),
        "vector" => {
            let value = eval_scalar(tsdb, args.first().ok_or("missing scalar")?, ts_ms)?;
            Ok(Value::Vector(vec![InstantSample {
                labels: Vec::new(),
                ts_ms,
                value,
            }]))
        }
        "scalar" => {
            let vector = eval_vector(tsdb, args.first().ok_or("missing vector")?, ts_ms)?;
            let value = if vector.len() == 1 { vector[0].value } else { f64::NAN };
            Ok(Value::Scalar(value))
        }
        "absent" => {
            let vector = eval_vector(tsdb, args.first().ok_or("missing vector")?, ts_ms)?;
            if vector.is_empty() {
                let labels = absent_labels(&args[0]);
                Ok(Value::Vector(vec![InstantSample {
                    labels,
                    ts_ms,
                    value: 1.0,
                }]))
            } else {
                Ok(Value::Vector(Vec::new()))
            }
        }
        "sort" | "sort_desc" => {
            let mut vector = eval_vector(tsdb, args.first().ok_or("missing vector")?, ts_ms)?;
            vector.sort_by(|a, b| {
                let ordering = a.value.partial_cmp(&b.value).unwrap_or(std::cmp::Ordering::Equal);
                if name == "sort" { ordering } else { ordering.reverse() }
            });
            Ok(Value::Vector(vector))
        }
        "timestamp" => {
            let vector = eval_vector(tsdb, args.first().ok_or("missing vector")?, ts_ms)?;
            Ok(Value::Vector(
                vector
                    .into_iter()
                    .map(|sample| InstantSample {
                        value: sample.ts_ms as f64 / 1000.0,
                        labels: strip_name(&sample.labels),
                        ts_ms,
                    })
                    .collect(),
            ))
        }
        "clamp" | "clamp_min" | "clamp_max" => {
            let vector = eval_vector(tsdb, args.first().ok_or("missing vector")?, ts_ms)?;
            let min = if name != "clamp_max" {
                eval_scalar(tsdb, args.get(1).ok_or("missing min")?, ts_ms)?
            } else {
                f64::NEG_INFINITY
            };
            let max = if name != "clamp_min" {
                eval_scalar(
                    tsdb,
                    args.get(if name == "clamp" { 2 } else { 1 }).ok_or("missing max")?,
                    ts_ms,
                )?
            } else {
                f64::INFINITY
            };
            Ok(Value::Vector(
                vector
                    .into_iter()
                    .map(|mut sample| {
                        sample.value = sample.value.clamp(min, max);
                        sample
                    })
                    .collect(),
            ))
        }
        "round" => {
            let vector = eval_vector(tsdb, args.first().ok_or("missing vector")?, ts_ms)?;
            let to_nearest = match args.get(1) {
                Some(arg) => eval_scalar(tsdb, arg, ts_ms)?,
                None => 1.0,
            };
            let to_nearest = if to_nearest == 0.0 { 1.0 } else { to_nearest };
            Ok(Value::Vector(
                vector
                    .into_iter()
                    .map(|mut sample| {
                        sample.value = (sample.value / to_nearest).round() * to_nearest;
                        sample
                    })
                    .collect(),
            ))
        }
        _ => {
            let unary = |function: fn(f64) -> f64| -> Result<Value, String> {
                let vector = eval_vector(tsdb, args.first().ok_or("missing vector")?, ts_ms)?;
                Ok(Value::Vector(
                    vector
                        .into_iter()
                        .map(|mut sample| {
                            sample.value = function(sample.value);
                            sample
                        })
                        .collect(),
                ))
            };
            match name {
                "abs" => unary(f64::abs),
                "ceil" => unary(f64::ceil),
                "floor" => unary(f64::floor),
                "sqrt" => unary(f64::sqrt),
                "exp" => unary(f64::exp),
                "ln" => unary(f64::ln),
                "log2" => unary(f64::log2),
                "log10" => unary(f64::log10),
                "sgn" => unary(f64::signum),
                "sin" => unary(f64::sin),
                "cos" => unary(f64::cos),
                "tan" => unary(f64::tan),
                "asin" => unary(f64::asin),
                "acos" => unary(f64::acos),
                "atan" => unary(f64::atan),
                "deg" => unary(f64::to_degrees),
                "rad" => unary(f64::to_radians),
                other => Err(format!("unknown function {other}")),
            }
        }
    }
}

fn absent_labels(expr: &Expr) -> LabelSet {
    if let Expr::Selector(selector) = expr {
        let mut labels: LabelSet = selector
            .matchers
            .iter()
            .filter(|matcher| matcher.op == crate::tsdb::labels::MatchOp::Equal && matcher.name != "__name__")
            .map(|matcher| (matcher.name.clone(), matcher.value.clone()))
            .collect();
        labels = canonicalize(std::mem::take(&mut labels));
        return labels;
    }
    Vec::new()
}

fn apply_range_function(
    name: &str,
    matrix: Vec<RangeSeries>,
    args: &[Expr],
    tsdb: &Tsdb,
    ts_ms: i64,
) -> Result<Vec<InstantSample>, String> {
    let _ = (args, tsdb, ts_ms);
    let mut out = Vec::new();
    for series in matrix {
        let samples = &series.samples;
        if samples.is_empty() {
            continue;
        }
        let value = match name {
            "rate" => {
                if samples.len() < 2 {
                    continue;
                }
                let delta = counter_delta(samples);
                let seconds = (samples.last().unwrap().0 - samples[0].0) as f64 / 1000.0;
                if seconds <= 0.0 {
                    continue;
                }
                delta / seconds
            }
            "increase" => {
                if samples.len() < 2 {
                    continue;
                }
                counter_delta(samples)
            }
            "irate" => {
                if samples.len() < 2 {
                    continue;
                }
                let (prev_ts, prev) = samples[samples.len() - 2];
                let (last_ts, last) = samples[samples.len() - 1];
                let delta = if last >= prev { last - prev } else { last };
                let seconds = (last_ts - prev_ts) as f64 / 1000.0;
                if seconds <= 0.0 {
                    continue;
                }
                delta / seconds
            }
            "delta" => {
                if samples.len() < 2 {
                    continue;
                }
                samples.last().unwrap().1 - samples[0].1
            }
            "idelta" => {
                if samples.len() < 2 {
                    continue;
                }
                samples[samples.len() - 1].1 - samples[samples.len() - 2].1
            }
            "deriv" => {
                if samples.len() < 2 {
                    continue;
                }
                linear_regression_slope(samples)
            }
            "resets" => samples.windows(2).filter(|pair| pair[1].1 < pair[0].1).count() as f64,
            "changes" => samples.windows(2).filter(|pair| pair[1].1 != pair[0].1).count() as f64,
            "avg_over_time" => samples.iter().map(|(_, v)| *v).sum::<f64>() / samples.len() as f64,
            "sum_over_time" => samples.iter().map(|(_, v)| *v).sum(),
            "min_over_time" => samples.iter().map(|(_, v)| *v).fold(f64::INFINITY, f64::min),
            "max_over_time" => samples.iter().map(|(_, v)| *v).fold(f64::NEG_INFINITY, f64::max),
            "count_over_time" => samples.len() as f64,
            "last_over_time" => samples.last().unwrap().1,
            "present_over_time" => 1.0,
            "stddev_over_time" | "stdvar_over_time" => {
                let values: Vec<f64> = samples.iter().map(|(_, v)| *v).collect();
                let mean = values.iter().sum::<f64>() / values.len() as f64;
                let variance = values.iter().map(|v| (v - mean) * (v - mean)).sum::<f64>() / values.len() as f64;
                if name == "stddev_over_time" {
                    variance.sqrt()
                } else {
                    variance
                }
            }
            _ => continue,
        };
        out.push(InstantSample {
            labels: strip_name(&series.labels),
            ts_ms,
            value,
        });
    }
    Ok(out)
}

fn linear_regression_slope(samples: &[(i64, f64)]) -> f64 {
    let base = samples[0].0 as f64;
    let mut sum_x = 0.0;
    let mut sum_y = 0.0;
    let mut sum_xy = 0.0;
    let mut sum_xx = 0.0;
    let count = samples.len() as f64;
    for (ts, value) in samples {
        let x = (*ts as f64 - base) / 1000.0;
        sum_x += x;
        sum_y += *value;
        sum_xy += x * *value;
        sum_xx += x * x;
    }
    let denominator = count * sum_xx - sum_x * sum_x;
    if denominator == 0.0 {
        return f64::NAN;
    }
    (count * sum_xy - sum_x * sum_y) / denominator
}

fn histogram_quantile(phi: f64, vector: Vec<InstantSample>) -> Vec<InstantSample> {
    let mut groups: BTreeMap<LabelSet, Vec<(f64, f64)>> = BTreeMap::new();
    for sample in vector {
        let Some(le) = sample
            .labels
            .iter()
            .find(|(name, _)| name == "le")
            .and_then(|(_, value)| value.parse::<f64>().ok())
        else {
            continue;
        };
        let key = sample
            .labels
            .iter()
            .filter(|(name, _)| name != "le" && name != "__name__")
            .cloned()
            .collect::<LabelSet>();
        groups.entry(canonicalize(key)).or_default().push((le, sample.value));
    }
    let mut out = Vec::new();
    for (labels, mut buckets) in groups {
        buckets.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
        let has_inf = buckets.iter().any(|(bound, _)| bound.is_infinite() && bound.is_sign_positive());
        let total = if has_inf {
            buckets.last().map(|(_, count)| *count).unwrap_or(0.0)
        } else {
            0.0
        };
        let mut value = f64::NAN;
        if has_inf && total > 0.0 && !phi.is_nan() && (0.0..=1.0).contains(&phi) {
            let rank = phi * total;
            let mut previous_bound = 0.0;
            let mut previous_count = 0.0;
            for (bound, count) in &buckets {
                if *count >= rank {
                    if bound.is_infinite() {
                        value = previous_bound;
                    } else if *count == previous_count {
                        value = *bound;
                    } else {
                        value = previous_bound
                            + (bound - previous_bound) * (rank - previous_count) / (count - previous_count);
                    }
                    break;
                }
                previous_bound = *bound;
                previous_count = *count;
            }
        }
        out.push(InstantSample {
            labels,
            ts_ms: 0,
            value,
        });
    }
    out
}

fn label_replace(
    vector: Vec<InstantSample>,
    dst: &str,
    replacement: &str,
    src: &str,
    regex: &Regex,
) -> Vec<InstantSample> {
    vector
        .into_iter()
        .map(|mut sample| {
            let source = sample
                .labels
                .iter()
                .find(|(name, _)| name == src)
                .map(|(_, value)| value.clone())
                .unwrap_or_default();
            if let Some(captures) = regex.captures(&source) {
                let mut value = String::new();
                captures.expand(replacement, &mut value);
                sample.labels.retain(|(name, _)| name != dst);
                if !value.is_empty() {
                    sample.labels.push((dst.to_string(), value));
                    sample.labels = canonicalize(std::mem::take(&mut sample.labels));
                }
            }
            sample
        })
        .collect()
}

fn label_join(vector: Vec<InstantSample>, dst: &str, separator: &str, sources: &[String]) -> Vec<InstantSample> {
    vector
        .into_iter()
        .map(|mut sample| {
            let joined: Vec<String> = sources
                .iter()
                .map(|source| {
                    sample
                        .labels
                        .iter()
                        .find(|(name, _)| name == source)
                        .map(|(_, value)| value.clone())
                        .unwrap_or_default()
                })
                .collect();
            let value = joined.join(separator);
            sample.labels.retain(|(name, _)| name != dst);
            if !value.is_empty() {
                sample.labels.push((dst.to_string(), value));
                sample.labels = canonicalize(std::mem::take(&mut sample.labels));
            }
            sample
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tsdb::Tsdb;

    fn tempdir() -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("rusttel-promql-{}", ulid::Ulid::generate()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn setup() -> (Tsdb, std::path::PathBuf) {
        let dir = tempdir();
        let tsdb = Tsdb::open(&dir, "t").unwrap();
        let labels = |name: &str, job: &str| {
            vec![
                ("__name__".to_string(), name.to_string()),
                ("job".to_string(), job.to_string()),
            ]
        };
        for i in 0..6 {
            let ts = 1000 * i;
            tsdb.append(labels("http_requests_total", "api"), &[(ts, (i * 10) as f64)])
                .unwrap();
            tsdb.append(labels("http_requests_total", "db"), &[(ts, (i * 5) as f64)])
                .unwrap();
            tsdb.append(labels("temperature", "sensor"), &[(ts, 20.0 + i as f64)])
                .unwrap();
        }
        (tsdb, dir)
    }

    #[test]
    fn evaluates_selectors_and_aggregations() {
        let (tsdb, dir) = setup();
        let value = eval_query(&tsdb, "http_requests_total", 5000).unwrap();
        match value {
            Value::Vector(vector) => {
                assert_eq!(vector.len(), 2);
                let api = vector.iter().find(|sample| sample.labels[1].1 == "api").unwrap();
                let db = vector.iter().find(|sample| sample.labels[1].1 == "db").unwrap();
                assert_eq!(api.value, 50.0);
                assert_eq!(db.value, 25.0);
            }
            other => panic!("unexpected {other:?}"),
        }
        let value = eval_query(&tsdb, "sum(http_requests_total)", 5000).unwrap();
        match value {
            Value::Vector(vector) => {
                assert_eq!(vector.len(), 1);
                assert_eq!(vector[0].value, 75.0);
            }
            other => panic!("unexpected {other:?}"),
        }
        let value = eval_query(&tsdb, "sum by (job) (http_requests_total)", 5000).unwrap();
        match value {
            Value::Vector(vector) => assert_eq!(vector.len(), 2),
            other => panic!("unexpected {other:?}"),
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn evaluates_rate_and_range_queries() {
        let (tsdb, dir) = setup();
        let value = eval_query(&tsdb, "rate(http_requests_total{job=\"api\"}[5s])", 5000).unwrap();
        match value {
            Value::Vector(vector) => {
                assert_eq!(vector.len(), 1);
                assert!((vector[0].value - 10.0).abs() < 1e-9, "rate {}", vector[0].value);
            }
            other => panic!("unexpected {other:?}"),
        }
        let range = eval_range(&tsdb, "temperature", 0, 5000, 1000).unwrap();
        assert_eq!(range.len(), 1);
        assert_eq!(range[0].samples.len(), 6);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn evaluates_binary_ops_and_functions() {
        let (tsdb, dir) = setup();
        let value = eval_query(&tsdb, "temperature * 2 + 1", 5000).unwrap();
        match value {
            Value::Vector(vector) => assert_eq!(vector[0].value, 51.0),
            other => panic!("unexpected {other:?}"),
        }
        let value = eval_query(&tsdb, "avg_over_time(temperature[5s])", 5000).unwrap();
        match value {
            Value::Vector(vector) => assert!((vector[0].value - 22.5).abs() < 1e-9),
            other => panic!("unexpected {other:?}"),
        }
        let value = eval_query(&tsdb, "topk(1, http_requests_total)", 5000).unwrap();
        match value {
            Value::Vector(vector) => {
                assert_eq!(vector.len(), 1);
                assert_eq!(vector[0].labels[1].1, "api");
            }
            other => panic!("unexpected {other:?}"),
        }
        assert!(eval_query(&tsdb, "nope(", 5000).is_err());
        let _ = std::fs::remove_dir_all(dir);
    }
}
