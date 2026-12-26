/// Gorilla-inspired chunk codec for metric samples.
///
/// Timestamps are delta-of-delta encoded as zigzag varints; values are XORed with
/// the previous value and stored as one byte (unchanged) or a full 8-byte XOR.
const MAGIC: &[u8; 4] = b"RCH1";

pub fn encode(samples: &[(i64, f64)]) -> Vec<u8> {
    let mut out = Vec::with_capacity(samples.len() * 4 + 16);
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&(samples.len() as u32).to_le_bytes());
    let Some(((first_ts, first_value), rest)) = samples.split_first() else {
        return out;
    };
    out.extend_from_slice(&first_ts.to_le_bytes());
    out.extend_from_slice(&first_value.to_bits().to_le_bytes());

    let mut previous_ts = *first_ts;
    let mut previous_delta = 0i64;
    let mut previous_bits = first_value.to_bits();

    for (ts, value) in rest {
        let delta = ts - previous_ts;
        let delta_of_delta = delta - previous_delta;
        write_varint(&mut out, zigzag(delta_of_delta));
        previous_ts = *ts;
        previous_delta = delta;

        let bits = value.to_bits();
        let xor = bits ^ previous_bits;
        if xor == 0 {
            out.push(0);
        } else {
            out.push(1);
            out.extend_from_slice(&xor.to_le_bytes());
        }
        previous_bits = bits;
    }
    out
}

pub fn decode(bytes: &[u8]) -> Result<Vec<(i64, f64)>, String> {
    if bytes.len() < 8 || &bytes[..4] != MAGIC {
        return Err("invalid chunk magic".to_string());
    }
    let count = u32::from_le_bytes(bytes[4..8].try_into().unwrap()) as usize;
    if count == 0 {
        return Ok(Vec::new());
    }
    if bytes.len() < 24 {
        return Err("truncated chunk header".to_string());
    }
    let mut position = 8;
    let first_ts = i64::from_le_bytes(bytes[position..position + 8].try_into().unwrap());
    position += 8;
    let first_value = f64::from_bits(u64::from_le_bytes(bytes[position..position + 8].try_into().unwrap()));
    position += 8;

    // Bound initial allocation by remaining bytes (minimum ~2 bytes per sample).
    let max_possible = (bytes.len() - position) / 2 + 1;
    let mut samples = Vec::with_capacity(count.min(max_possible));
    samples.push((first_ts, first_value));

    let mut previous_ts = first_ts;
    let mut previous_delta = 0i64;
    let mut previous_bits = first_value.to_bits();

    for _ in 1..count {
        let (encoded, read) = read_varint(&bytes[position..])?;
        position += read;
        let delta_of_delta = unzigzag(encoded);
        let delta = previous_delta + delta_of_delta;
        let ts = previous_ts + delta;
        previous_ts = ts;
        previous_delta = delta;

        if position >= bytes.len() {
            return Err("truncated chunk value marker".to_string());
        }
        let marker = bytes[position];
        position += 1;
        let bits = if marker == 0 {
            previous_bits
        } else if marker == 1 {
            if position + 8 > bytes.len() {
                return Err("truncated chunk value".to_string());
            }
            let xor = u64::from_le_bytes(bytes[position..position + 8].try_into().unwrap());
            position += 8;
            previous_bits ^ xor
        } else {
            return Err(format!("invalid chunk value marker {marker}"));
        };
        previous_bits = bits;
        samples.push((ts, f64::from_bits(bits)));
    }

    Ok(samples)
}

fn zigzag(value: i64) -> u64 {
    ((value << 1) ^ (value >> 63)) as u64
}

fn unzigzag(value: u64) -> i64 {
    ((value >> 1) as i64) ^ -((value & 1) as i64)
}

fn write_varint(out: &mut Vec<u8>, mut value: u64) {
    loop {
        let mut byte = (value & 0x7f) as u8;
        value >>= 7;
        if value != 0 {
            byte |= 0x80;
        }
        out.push(byte);
        if value == 0 {
            break;
        }
    }
}

fn read_varint(bytes: &[u8]) -> Result<(u64, usize), String> {
    let mut value = 0u64;
    let mut shift = 0u32;
    for (index, byte) in bytes.iter().enumerate() {
        if index >= 10 {
            return Err("varint too long".to_string());
        }
        value |= ((byte & 0x7f) as u64) << shift;
        if byte & 0x80 == 0 {
            return Ok((value, index + 1));
        }
        shift += 7;
    }
    Err("truncated varint".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_samples() {
        let samples = vec![
            (1_700_000_000_000, 1.0),
            (1_700_000_015_000, 1.0),
            (1_700_000_030_000, 2.5),
            (1_700_000_045_000, f64::NAN),
            (1_700_000_060_000, -0.0),
        ];
        let encoded = encode(&samples);
        let decoded = decode(&encoded).unwrap();
        assert_eq!(decoded.len(), samples.len());
        for (a, b) in samples.iter().zip(decoded.iter()) {
            assert_eq!(a.0, b.0);
            assert_eq!(a.1.to_bits(), b.1.to_bits());
        }
    }

    #[test]
    fn round_trips_empty_and_single() {
        assert_eq!(decode(&encode(&[])).unwrap(), vec![]);
        let one = vec![(42, 7.5)];
        assert_eq!(decode(&encode(&one)).unwrap(), one);
    }

    #[test]
    fn rejects_garbage() {
        assert!(decode(b"nope").is_err());
    }
}
