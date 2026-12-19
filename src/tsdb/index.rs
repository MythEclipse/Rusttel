use std::collections::HashMap;

use super::labels::{LabelSet, Matcher, matches_all};

const MAGIC: &[u8; 4] = b"RTIX";
const VERSION: u8 = 1;

#[derive(Clone, Debug, PartialEq)]
pub struct ChunkRef {
    pub offset: u64,
    pub len: u32,
    pub min_time: i64,
    pub max_time: i64,
}

#[derive(Clone, Debug)]
pub struct SeriesEntry {
    pub labels: LabelSet,
    pub chunks: Vec<ChunkRef>,
}

#[derive(Clone, Debug, Default)]
pub struct BlockIndex {
    pub series: Vec<SeriesEntry>,
    pub postings: HashMap<(String, String), Vec<u32>>,
}

impl BlockIndex {
    pub fn build(mut series: Vec<SeriesEntry>) -> Self {
        series.sort_by(|a, b| a.labels.cmp(&b.labels));
        let mut postings: HashMap<(String, String), Vec<u32>> = HashMap::new();
        for (id, entry) in series.iter().enumerate() {
            for (name, value) in &entry.labels {
                postings
                    .entry((name.clone(), value.clone()))
                    .or_default()
                    .push(id as u32);
            }
        }
        Self { series, postings }
    }

    /// Return the ids of series matching every matcher.
    pub fn match_series(&self, matchers: &[Matcher]) -> Vec<u32> {
        let positive: Vec<&Matcher> = matchers.iter().filter(|m| m.is_positive()).collect();
        let mut candidates: Option<Vec<u32>> = None;
        for matcher in &positive {
            let list = match matcher.op {
                super::labels::MatchOp::Equal => self
                    .postings
                    .get(&(matcher.name.clone(), matcher.value.clone()))
                    .cloned()
                    .unwrap_or_default(),
                _ => self
                    .series
                    .iter()
                    .enumerate()
                    .filter(|(_, entry)| matcher.matches(&entry.labels))
                    .map(|(id, _)| id as u32)
                    .collect(),
            };
            candidates = Some(match candidates {
                None => list,
                Some(existing) => intersect(&existing, &list),
            });
            if candidates.as_ref().is_some_and(Vec::is_empty) {
                return Vec::new();
            }
        }

        let ids: Vec<u32> = match candidates {
            Some(ids) => ids,
            None => (0..self.series.len() as u32).collect(),
        };
        ids.into_iter()
            .filter(|id| matches_all(matchers, &self.series[*id as usize].labels))
            .collect()
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let mut symbols: Vec<String> = Vec::new();
        let mut symbol_ids: HashMap<String, u32> = HashMap::new();
        let symbol_id = |value: &str, symbols: &mut Vec<String>, ids: &mut HashMap<String, u32>| -> u32 {
            if let Some(id) = ids.get(value) {
                return *id;
            }
            let id = symbols.len() as u32;
            symbols.push(value.to_string());
            ids.insert(value.to_string(), id);
            id
        };

        let mut series_section = Vec::new();
        series_section.extend_from_slice(&(self.series.len() as u32).to_le_bytes());
        for entry in &self.series {
            series_section.extend_from_slice(&(entry.labels.len() as u32).to_le_bytes());
            for (name, value) in &entry.labels {
                let name_id = symbol_id(name, &mut symbols, &mut symbol_ids);
                let value_id = symbol_id(value, &mut symbols, &mut symbol_ids);
                series_section.extend_from_slice(&name_id.to_le_bytes());
                series_section.extend_from_slice(&value_id.to_le_bytes());
            }
            series_section.extend_from_slice(&(entry.chunks.len() as u32).to_le_bytes());
            for chunk in &entry.chunks {
                series_section.extend_from_slice(&chunk.offset.to_le_bytes());
                series_section.extend_from_slice(&chunk.len.to_le_bytes());
                series_section.extend_from_slice(&chunk.min_time.to_le_bytes());
                series_section.extend_from_slice(&chunk.max_time.to_le_bytes());
            }
        }

        let mut postings: Vec<((String, String), Vec<u32>)> = self
            .postings
            .iter()
            .map(|(key, ids)| (key.clone(), ids.clone()))
            .collect();
        postings.sort_by(|a, b| a.0.cmp(&b.0));
        let mut postings_section = Vec::new();
        postings_section.extend_from_slice(&(postings.len() as u32).to_le_bytes());
        for ((name, value), ids) in &postings {
            let name_id = symbol_id(name, &mut symbols, &mut symbol_ids);
            let value_id = symbol_id(value, &mut symbols, &mut symbol_ids);
            postings_section.extend_from_slice(&name_id.to_le_bytes());
            postings_section.extend_from_slice(&value_id.to_le_bytes());
            postings_section.extend_from_slice(&(ids.len() as u32).to_le_bytes());
            for id in ids {
                postings_section.extend_from_slice(&id.to_le_bytes());
            }
        }

        let mut symbols_section = Vec::new();
        symbols_section.extend_from_slice(&(symbols.len() as u32).to_le_bytes());
        for symbol in &symbols {
            symbols_section.extend_from_slice(&(symbol.len() as u32).to_le_bytes());
            symbols_section.extend_from_slice(symbol.as_bytes());
        }

        let mut out = Vec::new();
        out.extend_from_slice(MAGIC);
        out.push(VERSION);
        for section in [&symbols_section, &series_section, &postings_section] {
            out.extend_from_slice(&(section.len() as u32).to_le_bytes());
            out.extend_from_slice(section);
        }
        let crc = crc32c::crc32c(&out);
        out.extend_from_slice(&crc.to_le_bytes());
        out
    }

    pub fn from_bytes(bytes: &[u8]) -> Result<Self, String> {
        if bytes.len() < 21 || &bytes[..4] != MAGIC {
            return Err("invalid index magic".to_string());
        }
        if bytes[4] != VERSION {
            return Err(format!("unsupported index version {}", bytes[4]));
        }
        let crc_offset = bytes.len() - 4;
        let expected = u32::from_le_bytes(bytes[crc_offset..].try_into().unwrap());
        let actual = crc32c::crc32c(&bytes[..crc_offset]);
        if expected != actual {
            return Err("index checksum mismatch".to_string());
        }

        let mut position = 5;
        let mut sections: Vec<&[u8]> = Vec::with_capacity(3);
        for _ in 0..3 {
            if position + 4 > crc_offset {
                return Err("truncated index section table".to_string());
            }
            let len = u32::from_le_bytes(bytes[position..position + 4].try_into().unwrap()) as usize;
            position += 4;
            if position + len > crc_offset {
                return Err("truncated index section".to_string());
            }
            sections.push(&bytes[position..position + len]);
            position += len;
        }

        let symbols = read_symbols(sections[0])?;
        let series = read_series(sections[1], &symbols)?;
        let postings = read_postings(sections[2], &symbols)?;
        Ok(Self { series, postings })
    }
}

fn read_symbols(section: &[u8]) -> Result<Vec<String>, String> {
    let mut cursor = Cursor::new(section);
    let count = cursor.u32()? as usize;
    let mut symbols = Vec::with_capacity(count);
    for _ in 0..count {
        let len = cursor.u32()? as usize;
        let bytes = cursor.bytes(len)?;
        let text = std::str::from_utf8(bytes).map_err(|_| "symbol is not utf8".to_string())?;
        symbols.push(text.to_string());
    }
    Ok(symbols)
}

fn read_series(section: &[u8], symbols: &[String]) -> Result<Vec<SeriesEntry>, String> {
    let mut cursor = Cursor::new(section);
    let count = cursor.u32()? as usize;
    let mut series = Vec::with_capacity(count);
    for _ in 0..count {
        let label_count = cursor.u32()? as usize;
        let mut labels: LabelSet = Vec::with_capacity(label_count);
        for _ in 0..label_count {
            let name_id = cursor.u32()? as usize;
            let value_id = cursor.u32()? as usize;
            let name = symbols.get(name_id).ok_or("symbol id out of range")?.clone();
            let value = symbols.get(value_id).ok_or("symbol id out of range")?.clone();
            labels.push((name, value));
        }
        let chunk_count = cursor.u32()? as usize;
        let mut chunks = Vec::with_capacity(chunk_count);
        for _ in 0..chunk_count {
            let offset = cursor.u64()?;
            let len = cursor.u32()?;
            let min_time = cursor.i64()?;
            let max_time = cursor.i64()?;
            chunks.push(ChunkRef {
                offset,
                len,
                min_time,
                max_time,
            });
        }
        series.push(SeriesEntry { labels, chunks });
    }
    Ok(series)
}

fn read_postings(section: &[u8], symbols: &[String]) -> Result<HashMap<(String, String), Vec<u32>>, String> {
    let mut cursor = Cursor::new(section);
    let count = cursor.u32()? as usize;
    let mut postings = HashMap::with_capacity(count);
    for _ in 0..count {
        let name_id = cursor.u32()? as usize;
        let value_id = cursor.u32()? as usize;
        let name = symbols.get(name_id).ok_or("symbol id out of range")?.clone();
        let value = symbols.get(value_id).ok_or("symbol id out of range")?.clone();
        let ids_count = cursor.u32()? as usize;
        let mut ids = Vec::with_capacity(ids_count);
        for _ in 0..ids_count {
            ids.push(cursor.u32()?);
        }
        postings.insert((name, value), ids);
    }
    Ok(postings)
}

fn intersect(a: &[u32], b: &[u32]) -> Vec<u32> {
    let (mut i, mut j) = (0, 0);
    let mut out = Vec::new();
    while i < a.len() && j < b.len() {
        match a[i].cmp(&b[j]) {
            std::cmp::Ordering::Less => i += 1,
            std::cmp::Ordering::Greater => j += 1,
            std::cmp::Ordering::Equal => {
                out.push(a[i]);
                i += 1;
                j += 1;
            }
        }
    }
    out
}

struct Cursor<'a> {
    bytes: &'a [u8],
    position: usize,
}

impl<'a> Cursor<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, position: 0 }
    }

    fn take(&mut self, len: usize) -> Result<&'a [u8], String> {
        if self.position + len > self.bytes.len() {
            return Err("truncated index".to_string());
        }
        let out = &self.bytes[self.position..self.position + len];
        self.position += len;
        Ok(out)
    }

    fn bytes(&mut self, len: usize) -> Result<&'a [u8], String> {
        self.take(len)
    }

    fn u32(&mut self) -> Result<u32, String> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }

    fn u64(&mut self) -> Result<u64, String> {
        Ok(u64::from_le_bytes(self.take(8)?.try_into().unwrap()))
    }

    fn i64(&mut self) -> Result<i64, String> {
        Ok(i64::from_le_bytes(self.take(8)?.try_into().unwrap()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tsdb::labels::Matcher;

    fn entry(name: &str, job: &str) -> SeriesEntry {
        SeriesEntry {
            labels: vec![
                ("__name__".to_string(), name.to_string()),
                ("job".to_string(), job.to_string()),
            ],
            chunks: vec![ChunkRef {
                offset: 0,
                len: 10,
                min_time: 1,
                max_time: 2,
            }],
        }
    }

    #[test]
    fn index_round_trip_and_matching() {
        let index = BlockIndex::build(vec![entry("up", "api"), entry("up", "db"), entry("cpu", "api")]);
        let bytes = index.to_bytes();
        let decoded = BlockIndex::from_bytes(&bytes).unwrap();
        assert_eq!(decoded.series.len(), 3);
        let ids = decoded.match_series(&[Matcher::equal("job", "api")]);
        assert_eq!(ids.len(), 2);
        let ids = decoded.match_series(&[Matcher::equal("job", "api"), Matcher::equal("__name__", "up")]);
        assert_eq!(ids.len(), 1);
        let ids = decoded.match_series(&[Matcher::new("job", super::super::labels::MatchOp::NotEqual, "api").unwrap()]);
        assert_eq!(ids.len(), 1);
    }

    #[test]
    fn rejects_corruption() {
        let index = BlockIndex::build(vec![entry("up", "api")]);
        let mut bytes = index.to_bytes();
        let len = bytes.len();
        bytes[len - 6] ^= 0xff;
        assert!(BlockIndex::from_bytes(&bytes).is_err());
    }
}
