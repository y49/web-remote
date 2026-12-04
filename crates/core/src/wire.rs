//! Minimal protobuf wire codec for the CONTROL channel. The message set we need is small and
//! partly undocumented, so fields are read and written by number rather than through generated
//! types; builders live next to their message (control.rs).

pub fn varint(mut n: u64, out: &mut Vec<u8>) {
    while n >= 0x80 { out.push(n as u8 | 0x80); n >>= 7; }
    out.push(n as u8);
}
pub fn int(field: u32, value: u64, out: &mut Vec<u8>) { varint(u64::from(field) << 3, out); varint(value, out); }
pub fn bytes(field: u32, value: &[u8], out: &mut Vec<u8>) { varint((u64::from(field) << 3) | 2, out); varint(value.len() as u64, out); out.extend_from_slice(value); }
/// `Message {1 seq, <kind> payload}`, the CONTROL envelope.
pub fn envelope(seq: u64, kind: u32, payload: &[u8]) -> Vec<u8> { let mut out = Vec::new(); int(1, seq, &mut out); bytes(kind, payload, &mut out); out }

#[derive(Debug, PartialEq, Clone, Copy)]
pub enum Value<'a> { Varint(u64), Fixed64([u8; 8]), Bytes(&'a [u8]), Fixed32([u8; 4]) }

#[derive(Debug, PartialEq, Clone, Copy)]
pub struct Field<'a> { pub number: u32, pub value: Value<'a> }

fn read_varint(input: &[u8], at: &mut usize) -> Option<u64> {
    let mut out = 0u64;
    for shift in (0..64).step_by(7) {
        let b = *input.get(*at)?;
        *at += 1;
        if shift == 63 && b > 1 { return None }
        out |= u64::from(b & 0x7f) << shift;
        if b & 0x80 == 0 { return Some(out) }
    }
    None
}

/// All top-level fields, or None for malformed input.
pub fn decode(input: &[u8]) -> Option<Vec<Field<'_>>> {
    let mut at = 0;
    let mut out = Vec::new();
    while at < input.len() {
        let key = read_varint(input, &mut at)?;
        let number = u32::try_from(key >> 3).ok().filter(|n| *n > 0)?;
        let value = match key & 7 {
            0 => Value::Varint(read_varint(input, &mut at)?),
            1 => { let v = input.get(at..at + 8)?; at += 8; Value::Fixed64(v.try_into().ok()?) }
            2 => { let len = usize::try_from(read_varint(input, &mut at)?).ok()?; let v = input.get(at..at.checked_add(len)?)?; at += len; Value::Bytes(v) }
            5 => { let v = input.get(at..at + 4)?; at += 4; Value::Fixed32(v.try_into().ok()?) }
            _ => return None,
        };
        out.push(Field { number, value });
    }
    Some(out)
}

/// First varint field `n` (proto3 default 0 when absent).
pub fn uint(data: &[u8], n: u32) -> u64 {
    decode(data).and_then(|f| f.into_iter().find_map(|f| match f.value { Value::Varint(v) if f.number == n => Some(v), _ => None })).unwrap_or(0)
}
pub fn has(data: &[u8], n: u32) -> bool { decode(data).is_some_and(|f| f.iter().any(|f| f.number == n)) }
pub fn blob(data: &[u8], n: u32) -> Option<&[u8]> {
    decode(data)?.into_iter().find_map(|f| match f.value { Value::Bytes(v) if f.number == n => Some(v), _ => None })
}
pub fn double(data: &[u8], n: u32) -> Option<f64> {
    decode(data)?.into_iter().find_map(|f| match f.value { Value::Fixed64(v) if f.number == n => Some(f64::from_le_bytes(v)), _ => None })
}

/// Debug view of a message: nested fields as `n:value`, bytes shown as nested messages when they
/// parse, else as short text or a length. Development aid for undocumented messages.
pub fn dump(data: &[u8], depth: usize) -> String {
    let Some(fields) = decode(data) else { return format!("<{} bytes>", data.len()) };
    fields.iter().map(|f| match f.value {
        Value::Varint(v) => format!("{}:{}", f.number, if v > i64::MAX as u64 { (v as i64).to_string() } else { v.to_string() }),
        Value::Fixed64(b) => format!("{}:{}", f.number, f64::from_le_bytes(b)),
        Value::Fixed32(b) => format!("{}:{}", f.number, f32::from_le_bytes(b)),
        Value::Bytes(b) if depth > 0 && !b.is_empty() && decode(b).is_some_and(|x| !x.is_empty()) && std::str::from_utf8(b).map_or(true, |t| t.chars().any(char::is_control)) =>
            format!("{}:{{{}}}", f.number, dump(b, depth - 1)),
        Value::Bytes(b) => match std::str::from_utf8(b) {
            Ok(t) if t.len() <= 64 => format!("{}:{:?}", f.number, t),
            _ => format!("{}:<{} bytes>", f.number, b.len()),
        },
    }).collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_and_bounds() {
        let mut b = Vec::new();
        int(1, u64::MAX, &mut b);
        bytes(3, b"abc", &mut b);
        int(4, 300, &mut b);
        assert_eq!(uint(&b, 1), u64::MAX);
        assert_eq!(blob(&b, 3), Some(&b"abc"[..]));
        assert_eq!(uint(&b, 4), 300);
        assert_eq!(uint(&b, 9), 0);
        assert!(has(&b, 4) && !has(&b, 9));
        assert!(decode(&[0x1a, 0x05, 1]).is_none(), "truncated bytes");
        assert!(decode(&[0x0b]).is_none(), "group wire type");
        assert!(decode(&[0x00, 0x01]).is_none(), "field 0");
        let mut f = Vec::new(); varint(7 << 3 | 1, &mut f); f.extend(2.5f64.to_le_bytes());
        assert_eq!(double(&f, 7), Some(2.5));
    }
}
