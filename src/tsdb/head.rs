use std::collections::HashMap;

use super::labels::{LabelSet, Matcher, fingerprint, matches_all};

#[derive(Default)]
pub struct Head {
    series: HashMap<u64, HeadSeries>,
}

pub struct HeadSeries {
    pub labels: LabelSet,
    pub samples: Vec<(i64, f64)>,
}

impl Head {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn append(&mut self, labels: LabelSet, samples: &[(i64, f64)]) -> u64 {
        let fp = fingerprint(&labels);
        let entry = self.series.entry(fp).or_insert_with(|| HeadSeries {
            labels,
            samples: Vec::new(),
        });
        entry.samples.extend_from_slice(samples);
        fp
    }

    pub fn contains(&self, fp: u64) -> bool {
        self.series.contains_key(&fp)
    }

    pub fn series_count(&self) -> usize {
        self.series.len()
    }

    pub fn sample_count(&self) -> usize {
        self.series.values().map(|entry| entry.samples.len()).sum()
    }

    pub fn is_empty(&self) -> bool {
        self.series.is_empty()
    }

    pub fn snapshot(&self) -> Vec<(LabelSet, Vec<(i64, f64)>)> {
        let mut out: Vec<(LabelSet, Vec<(i64, f64)>)> = self
            .series
            .values()
            .filter(|entry| !entry.samples.is_empty())
            .map(|entry| (entry.labels.clone(), entry.samples.clone()))
            .collect();
        out.sort_by(|a, b| a.0.cmp(&b.0));
        out
    }

    pub fn clear(&mut self) {
        self.series.clear();
    }

    pub fn snapshot_and_clear(&mut self) -> Vec<(LabelSet, Vec<(i64, f64)>)> {
        let mut out: Vec<(LabelSet, Vec<(i64, f64)>)> = self
            .series
            .drain()
            .map(|(_, entry)| (entry.labels, entry.samples))
            .filter(|(_, samples)| !samples.is_empty())
            .collect();
        out.sort_by(|a, b| a.0.cmp(&b.0));
        out
    }

    pub fn query(&self, matchers: &[Matcher], start_ms: i64, end_ms: i64) -> Vec<(LabelSet, Vec<(i64, f64)>)> {
        let mut out = Vec::new();
        for entry in self.series.values() {
            if !matches_all(matchers, &entry.labels) {
                continue;
            }
            let samples: Vec<(i64, f64)> = entry
                .samples
                .iter()
                .copied()
                .filter(|(ts, _)| *ts >= start_ms && *ts <= end_ms)
                .collect();
            if !samples.is_empty() {
                out.push((entry.labels.clone(), samples));
            }
        }
        out
    }

    pub fn labels_matching(&self, matchers: &[Matcher]) -> Vec<LabelSet> {
        self.series
            .values()
            .filter(|entry| matches_all(matchers, &entry.labels))
            .map(|entry| entry.labels.clone())
            .collect()
    }

    pub fn label_names(&self) -> Vec<String> {
        let mut names: Vec<String> = self
            .series
            .values()
            .flat_map(|entry| entry.labels.iter().map(|(name, _)| name.clone()))
            .collect();
        names.sort();
        names.dedup();
        names
    }

    pub fn label_values(&self, name: &str) -> Vec<String> {
        let mut values: Vec<String> = self
            .series
            .values()
            .filter_map(|entry| {
                entry
                    .labels
                    .iter()
                    .find(|(key, _)| key == name)
                    .map(|(_, value)| value.clone())
            })
            .collect();
        values.sort();
        values.dedup();
        values
    }
}
