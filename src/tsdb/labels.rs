use regex::Regex;

/// A sorted, canonical set of label name/value pairs.
pub type LabelSet = Vec<(String, String)>;

pub const METRIC_NAME: &str = "__name__";

/// Sort labels by name, drop empty values and duplicate names (last wins).
pub fn canonicalize(labels: LabelSet) -> LabelSet {
    let mut labels: LabelSet = labels
        .into_iter()
        .filter(|(name, value)| !name.is_empty() && !value.is_empty())
        .collect();
    labels.sort_by(|a, b| a.0.cmp(&b.0));
    labels.dedup_by(|a, b| a.0 == b.0);
    labels
}

/// Build a label set from a map.
pub fn from_map(map: &std::collections::BTreeMap<String, String>) -> LabelSet {
    canonicalize(map.iter().map(|(k, v)| (k.clone(), v.clone())).collect())
}

/// Stable fingerprint for a canonical label set.
pub fn fingerprint(labels: &LabelSet) -> u64 {
    let mut hasher = xxhash_rust::xxh3::Xxh3::new();
    for (name, value) in labels {
        hasher.update(name.as_bytes());
        hasher.update(&[0]);
        hasher.update(value.as_bytes());
        hasher.update(&[0]);
    }
    hasher.digest()
}

pub fn get<'a>(labels: &'a LabelSet, name: &str) -> &'a str {
    labels
        .binary_search_by(|(key, _)| key.as_str().cmp(name))
        .ok()
        .map(|index| labels[index].1.as_str())
        .unwrap_or("")
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MatchOp {
    Equal,
    NotEqual,
    Regex,
    NotRegex,
}

#[derive(Clone, Debug)]
pub struct Matcher {
    pub name: String,
    pub op: MatchOp,
    pub value: String,
    regex: Option<Regex>,
}

impl Matcher {
    pub fn new(name: impl Into<String>, op: MatchOp, value: impl Into<String>) -> Result<Self, String> {
        let name = name.into();
        let value = value.into();
        let regex = match op {
            MatchOp::Regex | MatchOp::NotRegex => {
                let pattern = format!("^(?:{value})$");
                Some(Regex::new(&pattern).map_err(|error| format!("invalid regex {value:?}: {error}"))?)
            }
            _ => None,
        };
        Ok(Self { name, op, value, regex })
    }

    pub fn equal(name: impl Into<String>, value: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            op: MatchOp::Equal,
            value: value.into(),
            regex: None,
        }
    }

    pub fn matches(&self, labels: &LabelSet) -> bool {
        let actual = get(labels, &self.name);
        match self.op {
            MatchOp::Equal => actual == self.value,
            MatchOp::NotEqual => actual != self.value,
            MatchOp::Regex => self.regex.as_ref().is_some_and(|regex| regex.is_match(actual)),
            MatchOp::NotRegex => self.regex.as_ref().is_some_and(|regex| !regex.is_match(actual)),
        }
    }

    /// Positive matchers (Equal/Regex) can be answered from postings lists.
    pub fn is_positive(&self) -> bool {
        matches!(self.op, MatchOp::Equal | MatchOp::Regex) && !self.value.is_empty()
    }
}

pub fn matches_all(matchers: &[Matcher], labels: &LabelSet) -> bool {
    matchers.iter().all(|matcher| matcher.matches(labels))
}
