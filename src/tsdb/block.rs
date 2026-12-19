use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::chunk;
use super::index::{BlockIndex, ChunkRef, SeriesEntry};
use super::labels::{LabelSet, Matcher, matches_all};

pub const CHUNK_ENCODING_XOR: u8 = 1;
const SAMPLES_PER_CHUNK: usize = 120;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BlockMeta {
    pub ulid: String,
    pub tenant: String,
    pub min_time: i64,
    pub max_time: i64,
    pub series_count: usize,
    pub sample_count: usize,
    pub version: u8,
}

#[derive(Clone, Debug)]
pub struct LoadedBlock {
    pub dir: PathBuf,
    pub meta: BlockMeta,
    pub index: BlockIndex,
    pub chunks: Vec<u8>,
}

/// Write a block directory from raw series. Returns the block metadata.
pub fn write_block(
    blocks_root: &Path,
    tenant: &str,
    series: &[(LabelSet, Vec<(i64, f64)>)],
) -> Result<BlockMeta, String> {
    let mut normalized: Vec<(LabelSet, Vec<(i64, f64)>)> = series
        .iter()
        .filter(|(_, samples)| !samples.is_empty())
        .map(|(labels, samples)| {
            let mut samples = samples.clone();
            samples.sort_by_key(|(ts, _)| *ts);
            samples.dedup_by_key(|(ts, _)| *ts);
            (labels.clone(), samples)
        })
        .collect();
    normalized.sort_by(|a, b| a.0.cmp(&b.0));
    if normalized.is_empty() {
        return Err("cannot write an empty block".to_string());
    }

    let ulid = ulid::Ulid::generate().to_string();
    let dir = blocks_root.join(&ulid);
    let chunks_dir = dir.join("chunks");
    fs::create_dir_all(&chunks_dir).map_err(|error| error.to_string())?;

    let mut chunk_bytes: Vec<u8> = Vec::new();
    let mut entries: Vec<SeriesEntry> = Vec::with_capacity(normalized.len());
    let mut min_time = i64::MAX;
    let mut max_time = i64::MIN;
    let mut sample_count = 0usize;

    for (labels, samples) in &normalized {
        let mut refs = Vec::new();
        for group in samples.chunks(SAMPLES_PER_CHUNK) {
            let data = chunk::encode(group);
            let offset = chunk_bytes.len() as u64;
            chunk_bytes.push(CHUNK_ENCODING_XOR);
            chunk_bytes.extend_from_slice(&(data.len() as u32).to_le_bytes());
            chunk_bytes.extend_from_slice(&data);
            let crc = crc32c::crc32c(&data);
            chunk_bytes.extend_from_slice(&crc.to_le_bytes());
            let min = group.first().map(|(ts, _)| *ts).unwrap_or(0);
            let max = group.last().map(|(ts, _)| *ts).unwrap_or(0);
            min_time = min_time.min(min);
            max_time = max_time.max(max);
            sample_count += group.len();
            refs.push(ChunkRef {
                offset,
                len: (1 + 4 + data.len() + 4) as u32,
                min_time: min,
                max_time: max,
            });
        }
        entries.push(SeriesEntry {
            labels: labels.clone(),
            chunks: refs,
        });
    }

    let index = BlockIndex::build(entries);
    let index_bytes = index.to_bytes();
    fs::write(dir.join("index"), &index_bytes).map_err(|error| error.to_string())?;
    fs::write(chunks_dir.join("000001"), &chunk_bytes).map_err(|error| error.to_string())?;

    let meta = BlockMeta {
        ulid: ulid.clone(),
        tenant: tenant.to_string(),
        min_time,
        max_time,
        series_count: index.series.len(),
        sample_count,
        version: 1,
    };
    fs::write(
        dir.join("meta.json"),
        serde_json::to_vec_pretty(&meta).map_err(|error| error.to_string())?,
    )
    .map_err(|error| error.to_string())?;
    Ok(meta)
}

pub fn load_block(dir: &Path) -> Result<LoadedBlock, String> {
    let meta_bytes = fs::read(dir.join("meta.json")).map_err(|error| error.to_string())?;
    let meta: BlockMeta = serde_json::from_slice(&meta_bytes).map_err(|error| error.to_string())?;
    let index_bytes = fs::read(dir.join("index")).map_err(|error| error.to_string())?;
    let index = BlockIndex::from_bytes(&index_bytes)?;
    let chunks = fs::read(dir.join("chunks").join("000001")).map_err(|error| error.to_string())?;
    Ok(LoadedBlock {
        dir: dir.to_path_buf(),
        meta,
        index,
        chunks,
    })
}

impl LoadedBlock {
    #[allow(clippy::type_complexity)]
    pub fn query(
        &self,
        matchers: &[Matcher],
        start_ms: i64,
        end_ms: i64,
    ) -> Result<Vec<(LabelSet, Vec<(i64, f64)>)>, String> {
        if self.meta.max_time < start_ms || self.meta.min_time > end_ms {
            return Ok(Vec::new());
        }
        let ids = self.index.match_series(matchers);
        let mut out = Vec::new();
        for id in ids {
            let entry = &self.index.series[id as usize];
            let mut samples = Vec::new();
            for chunk_ref in &entry.chunks {
                if chunk_ref.max_time < start_ms || chunk_ref.min_time > end_ms {
                    continue;
                }
                let decoded = decode_chunk_ref(&self.chunks, chunk_ref)?;
                for (ts, value) in decoded {
                    if ts >= start_ms && ts <= end_ms {
                        samples.push((ts, value));
                    }
                }
            }
            if !samples.is_empty() {
                samples.sort_by_key(|(ts, _)| *ts);
                out.push((entry.labels.clone(), samples));
            }
        }
        Ok(out)
    }

    pub fn all_series(&self, start_ms: i64, end_ms: i64) -> Vec<LabelSet> {
        self.index
            .series
            .iter()
            .filter(|entry| {
                entry
                    .chunks
                    .iter()
                    .any(|chunk| chunk.max_time >= start_ms && chunk.min_time <= end_ms)
            })
            .map(|entry| entry.labels.clone())
            .collect()
    }

    #[allow(clippy::type_complexity)]
    pub fn all_samples(&self) -> Result<Vec<(LabelSet, Vec<(i64, f64)>)>, String> {
        let mut out = Vec::with_capacity(self.index.series.len());
        for entry in &self.index.series {
            let mut samples = Vec::new();
            for chunk_ref in &entry.chunks {
                samples.extend(decode_chunk_ref(&self.chunks, chunk_ref)?);
            }
            samples.sort_by_key(|(ts, _)| *ts);
            out.push((entry.labels.clone(), samples));
        }
        Ok(out)
    }

    pub fn label_names(&self) -> Vec<String> {
        let mut names: Vec<String> = self.index.postings.keys().map(|(name, _)| name.clone()).collect();
        names.sort();
        names.dedup();
        names
    }

    pub fn label_values(&self, name: &str) -> Vec<String> {
        let mut values: Vec<String> = self
            .index
            .postings
            .keys()
            .filter(|(key, _)| key == name)
            .map(|(_, value)| value.clone())
            .collect();
        values.sort();
        values.dedup();
        values
    }

    /// Find the label set for an exact series (used by tests and series lookup).
    pub fn labels_matching(&self, matchers: &[Matcher]) -> Vec<LabelSet> {
        self.index
            .series
            .iter()
            .filter(|entry| matches_all(matchers, &entry.labels))
            .map(|entry| entry.labels.clone())
            .collect()
    }
}

pub fn decode_chunk_ref(chunks: &[u8], chunk_ref: &ChunkRef) -> Result<Vec<(i64, f64)>, String> {
    let start = chunk_ref.offset as usize;
    let end = start + chunk_ref.len as usize;
    if end > chunks.len() {
        return Err("chunk reference out of range".to_string());
    }
    let encoding = chunks[start];
    if encoding != CHUNK_ENCODING_XOR {
        return Err(format!("unsupported chunk encoding {encoding}"));
    }
    let len = u32::from_le_bytes(chunks[start + 1..start + 5].try_into().unwrap()) as usize;
    let data_start = start + 5;
    let data_end = data_start + len;
    if data_end + 4 > end {
        return Err("truncated chunk".to_string());
    }
    let data = &chunks[data_start..data_end];
    let expected = u32::from_le_bytes(chunks[data_end..data_end + 4].try_into().unwrap());
    if crc32c::crc32c(data) != expected {
        return Err("chunk checksum mismatch".to_string());
    }
    chunk::decode(data)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_reads_and_queries_a_block() {
        let dir = tempdir();
        let series = vec![
            (
                vec![("__name__".into(), "up".into()), ("job".into(), "api".into())],
                vec![(1000, 1.0), (2000, 1.0), (3000, 1.0)],
            ),
            (
                vec![("__name__".into(), "up".into()), ("job".into(), "db".into())],
                vec![(1000, 0.0), (2000, 1.0)],
            ),
        ];
        let meta = write_block(&dir, "default", &series).unwrap();
        assert_eq!(meta.series_count, 2);
        assert_eq!(meta.sample_count, 5);
        let block = load_block(&dir.join(&meta.ulid)).unwrap();
        let rows = block.query(&[Matcher::equal("job", "api")], 0, 10_000).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].1.len(), 3);
        let rows = block.query(&[Matcher::equal("__name__", "up")], 1500, 10_000).unwrap();
        assert_eq!(rows.len(), 2);
        let names = block.label_names();
        assert!(names.iter().any(|i| i == "job"));
        let values = block.label_values("job");
        assert_eq!(values, vec!["api".to_string(), "db".to_string()]);
        let _ = fs::remove_dir_all(&dir);
    }

    fn tempdir() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("rusttel-block-test-{}", ulid::Ulid::generate()));
        fs::create_dir_all(&dir).unwrap();
        dir
    }
}
