//! Text clipboard sync (ported from uu-remote-linux `clipboard_rich.rs`, `clipboard_protocol.rs`,
//! `viewer/clipboard.rs`, GPL-3.0; the official Mac host's behaviour there was verified live).
//!
//! Two forms exist:
//! - "rich" format negotiation, RpcRequest case 9: an offer lists formats {1 id, 2 name}; the peer
//!   acks and asks for one format (2 {1 id, 2 key, 3 name}); the owner confirms (response 2 {1 status,
//!   2 key, 3 block count}) and sends blocks (3 {1 key, 2 index, 3 data}). The official Mac host uses
//!   format id 0 "public.utf8-plain-text" (UTF-8); Windows hosts CF_UNICODETEXT (13, UTF-16LE + CRLF).
//! - plain ClipboardChange, RpcRequest case 10 {1 id 1, 2 text, 3 more}: what Windows hosts apply.
//!
//! Messages travel as CONTROL envelopes (Message 21 request / 22 response / 17 change) on the TEXT
//! data channel. Clipboard text is user data: never log it. Sans-IO: no clocks, the caller seeds keys.
use crate::wire::{bytes as put_bytes, decode, int, Value};

/// Clipboard messages go out as the bare Message field, without the seq field 1, as the official
/// viewer sends them on TEXT (trace 2026-11-26: `{21:{…}}`, `{22:{…}}`).
fn envelope(_seq: u64, kind: u32, payload: &[u8]) -> Vec<u8> { let mut out = Vec::new(); put_bytes(kind, payload, &mut out); out }
use std::collections::BTreeMap;

pub const MAX_TEXT: usize = 30 * 1024;
/// Data channel index used for clipboard traffic (TEXT_DATA_CHANNEL).
pub const CHANNEL: usize = 1;
const UNICODE_TEXT: u64 = 13;
const MAC_TEXT: &str = "public.utf8-plain-text";
const BLOCK_BYTES: usize = 0x20000;
const MAX_BYTES: usize = MAX_TEXT * 2 + 2;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Format { Windows, Mac }
impl Format {
    fn of(format: &[u8]) -> Option<Self> {
        if number(format, 1) == Ok(UNICODE_TEXT) { return Some(Self::Windows) }
        let named = |n| text_field(format, n).is_ok_and(|s| s == MAC_TEXT);
        (named(2) || named(3)).then_some(Self::Mac)
    }
    fn id(self) -> u64 { match self { Self::Windows => UNICODE_TEXT, Self::Mac => 0 } }
    fn name(self) -> &'static str { match self { Self::Windows => "CF_UNICODETEXT", Self::Mac => MAC_TEXT } }
    /// Windows registers even a named id 13 as a custom format, so it goes unnamed (upstream #151).
    fn offer_name(self) -> Option<&'static str> { match self { Self::Windows => None, Self::Mac => Some(MAC_TEXT) } }
    fn encode(self, text: &str) -> Vec<u8> { match self { Self::Windows => encode_windows(text), Self::Mac => text.as_bytes().to_vec() } }
    fn decode(self, data: &[u8]) -> Result<String, &'static str> {
        match self {
            Self::Windows => decode_windows(data),
            Self::Mac => {
                let data = data.strip_suffix(&[0]).unwrap_or(data);
                if data.len() > MAX_TEXT { return Err("clipboard text exceeds limit") }
                let text = std::str::from_utf8(data).map_err(|_| "invalid UTF-8 clipboard text")?;
                if text.contains('\0') { return Err("embedded NUL in clipboard text") }
                Ok(text.to_owned())
            }
        }
    }
}

fn number(data: &[u8], field: u32) -> Result<u64, &'static str> {
    let fields = decode(data).ok_or("invalid clipboard message")?;
    match fields.iter().find(|f| f.number == field).map(|f| f.value) {
        Some(Value::Varint(v)) => Ok(v), None => Ok(0), _ => Err("invalid clipboard integer"),
    }
}
fn bytes(data: &[u8], field: u32) -> Result<Option<&[u8]>, &'static str> {
    let fields = decode(data).ok_or("invalid clipboard message")?;
    match fields.iter().find(|f| f.number == field).map(|f| f.value) {
        Some(Value::Bytes(v)) => Ok(Some(v)), None => Ok(None), _ => Err("invalid clipboard bytes"),
    }
}
fn text_field(data: &[u8], field: u32) -> Result<&str, &'static str> {
    std::str::from_utf8(bytes(data, field)?.unwrap_or(&[])).map_err(|_| "invalid clipboard string")
}
fn header(rpc: &[u8]) -> Result<&[u8], &'static str> {
    let h = bytes(rpc, 1)?.ok_or("missing clipboard request header")?;
    if h.len() > 32 { return Err("clipboard header exceeds limit") }
    number(h, 1)?;
    Ok(h)
}
fn request(id: u64, kind: u32, body: &[u8]) -> Vec<u8> {
    let mut h = Vec::new(); int(1, id, &mut h);
    let mut clip = Vec::new(); put_bytes(kind, body, &mut clip);
    let mut rpc = Vec::new(); put_bytes(1, &h, &mut rpc); put_bytes(9, &clip, &mut rpc); rpc
}
fn response(h: &[u8], kind: u32, body: &[u8]) -> Vec<u8> {
    let mut clip = Vec::new(); put_bytes(kind, body, &mut clip);
    let mut rpc = Vec::new(); put_bytes(1, h, &mut rpc); put_bytes(5, &clip, &mut rpc); rpc
}
fn encode_windows(text: &str) -> Vec<u8> {
    text.replace("\r\n", "\n").replace('\n', "\r\n").encode_utf16().chain(std::iter::once(0)).flat_map(u16::to_le_bytes).collect()
}
fn decode_windows(data: &[u8]) -> Result<String, &'static str> {
    if data.len() > MAX_BYTES || data.len() % 2 != 0 { return Err("invalid Unicode clipboard length") }
    let mut chars: Vec<u16> = data.chunks_exact(2).map(|v| u16::from_le_bytes([v[0], v[1]])).collect();
    if chars.last() == Some(&0) { chars.pop(); }
    if chars.contains(&0) { return Err("embedded NUL in clipboard text") }
    let text = String::from_utf16(&chars).map_err(|_| "invalid Unicode clipboard text")?.replace("\r\n", "\n");
    if text.len() > MAX_TEXT { return Err("clipboard text exceeds limit") }
    Ok(text)
}

struct Pending { key: String, format: Format, count: Option<usize>, blocks: BTreeMap<usize, Vec<u8>> }

/// Format negotiation state (both directions).
#[derive(Default)]
struct Rich { local: Option<String>, pending: Option<Pending>, seed: u32 }

impl Rich {
    fn offer(&mut self, id: u64, text: String, formats: &[Format]) -> Result<Vec<u8>, &'static str> {
        if text.len() > MAX_TEXT || text.contains('\0') || encode_windows(&text).len() > MAX_BYTES { return Err("clipboard text exceeds limit") }
        self.local = Some(text);
        let mut list = Vec::new();
        for kind in formats {
            let mut format = Vec::new(); int(1, kind.id(), &mut format);
            if let Some(name) = kind.offer_name() { put_bytes(2, name.as_bytes(), &mut format) }
            put_bytes(1, &format, &mut list);
        }
        Ok(request(id, 1, &list))
    }

    /// An incoming case-9 request: offer, data ask, or data block. Returns (kind, rpc) replies and text.
    fn request(&mut self, rpc: &[u8], next: &mut impl FnMut() -> u64) -> Result<(Vec<(u32, Vec<u8>)>, Option<String>), &'static str> {
        if rpc.len() > MAX_BYTES + 512 { return Err("clipboard RPC exceeds limit") }
        let Some(clip) = bytes(rpc, 9)? else { return Ok((Vec::new(), None)) };
        let h = header(rpc)?;
        let mut out = Vec::new();
        if let Some(list) = bytes(clip, 1)? {
            // Offer: ack it, then ask for the best text format.
            out.push((22, response(h, 1, &[])));
            let offered: Vec<Format> = decode(list).ok_or("invalid clipboard format list")?.iter()
                .filter(|f| f.number == 1).filter_map(|f| match f.value { Value::Bytes(b) => Format::of(b), _ => None }).collect();
            let chosen = if offered.contains(&Format::Windows) { Some(Format::Windows) } else { offered.first().copied() };
            self.pending = None;
            if let Some(format) = chosen {
                let id = next();
                let key = format!("{:08x}-0000-4000-8000-{:012x}", self.seed, id & 0xffff_ffff_ffff);
                let mut ask = Vec::new(); int(1, format.id(), &mut ask); put_bytes(2, key.as_bytes(), &mut ask); put_bytes(3, format.name().as_bytes(), &mut ask);
                self.pending = Some(Pending { key, format, count: None, blocks: BTreeMap::new() });
                out.push((21, request(id, 2, &ask)));
            }
            return Ok((out, None));
        }
        if let Some(ask) = bytes(clip, 2)? {
            // The peer asks for our offered text.
            let key = text_field(ask, 2)?;
            if key.is_empty() || key.len() > 256 { return Err("invalid clipboard block key") }
            let format = if number(ask, 1)? == UNICODE_TEXT { Some(Format::Windows) } else if text_field(ask, 3).is_ok_and(|s| s == MAC_TEXT) { Some(Format::Mac) } else { None };
            let data = format.zip(self.local.as_ref()).map(|(f, t)| f.encode(t));
            let mut confirm = Vec::new(); int(1, if data.is_some() { 1 } else { 2 }, &mut confirm); put_bytes(2, key.as_bytes(), &mut confirm);
            if let Some(d) = &data { int(3, d.chunks(BLOCK_BYTES).len() as u64, &mut confirm) }
            out.push((22, response(h, 2, &confirm)));
            if let Some(d) = data {
                // Blocks are numbered from 1, as the official viewer does.
                for (index, part) in d.chunks(BLOCK_BYTES).enumerate() {
                    let mut block = Vec::new(); put_bytes(1, key.as_bytes(), &mut block); int(2, index as u64 + 1, &mut block); put_bytes(3, part, &mut block);
                    out.push((21, request(next(), 3, &block)));
                }
            }
            return Ok((out, None));
        }
        if let Some(block) = bytes(clip, 3)? {
            // A data block of text we asked for.
            let key = text_field(block, 1)?;
            let index = usize::try_from(number(block, 2)?).map_err(|_| "invalid clipboard block index")?;
            let data = bytes(block, 3)?.unwrap_or(&[]);
            if index > MAX_BYTES / BLOCK_BYTES + 1 || data.len() > MAX_BYTES { return Err("clipboard block exceeds limit") }
            let pending = self.pending.as_mut().ok_or("unsolicited clipboard block")?;
            if key != pending.key { return Err("unexpected clipboard block key") }
            match pending.blocks.get(&index) {
                Some(existing) if existing != data => return Err("conflicting clipboard block"),
                Some(_) => {}
                None => {
                    if pending.blocks.values().map(Vec::len).sum::<usize>() + data.len() > MAX_BYTES { return Err("clipboard transfer exceeds limit") }
                    pending.blocks.insert(index, data.to_vec());
                }
            }
            let mut confirm = Vec::new(); put_bytes(1, key.as_bytes(), &mut confirm); int(2, index as u64, &mut confirm); int(3, 1, &mut confirm);
            out.push((22, response(h, 3, &confirm)));
            return Ok((out, self.complete()?));
        }
        Ok((out, None))
    }

    /// An incoming response: the data confirmation (status, block count) for our ask.
    fn response(&mut self, rpc: &[u8]) -> Result<Option<String>, &'static str> {
        let Some(clip) = bytes(rpc, 5)? else { return Ok(None) };
        let Some(confirm) = bytes(clip, 2)? else { return Ok(None) };
        let Some(pending) = self.pending.as_mut() else { return Ok(None) };
        if text_field(confirm, 2)? != pending.key { return Ok(None) }
        if number(confirm, 1)? != 1 { self.pending = None; return Ok(None) }
        let count = usize::try_from(number(confirm, 3)?).map_err(|_| "invalid clipboard block count")?;
        if count == 0 || count > MAX_BYTES / BLOCK_BYTES + 2 { self.pending = None; return Err("invalid clipboard block count") }
        pending.count = Some(count);
        self.complete()
    }

    fn complete(&mut self) -> Result<Option<String>, &'static str> {
        let Some(pending) = &self.pending else { return Ok(None) };
        let Some(count) = pending.count else { return Ok(None) };
        // Providers may number blocks from 0 or 1; accept a complete contiguous set either way.
        let first = if (0..count).all(|i| pending.blocks.contains_key(&i)) { 0 }
            else if (1..=count).all(|i| pending.blocks.contains_key(&i)) { 1 }
            else { return Ok(None) };
        let data: Vec<u8> = (first..first + count).flat_map(|i| pending.blocks[&i].iter().copied()).collect();
        let format = pending.format;
        self.pending = None;
        format.decode(&data).map(Some)
    }
}

/// Plain ClipboardChange text, possibly in several chunks with the same id.
#[derive(Default)]
struct Assembly { pending: Option<(u32, String)> }
impl Assembly {
    fn accept(&mut self, message: &[u8]) -> Result<Option<String>, &'static str> {
        let fields = decode(message).ok_or("invalid clipboard wire")?;
        let (mut id, mut text, mut more) = (0u32, "", false);
        for f in fields {
            match (f.number, f.value) {
                (1, Value::Varint(v)) => id = u32::try_from(v).map_err(|_| "invalid clipboard content id")?,
                (2, Value::Bytes(v)) => text = std::str::from_utf8(v).map_err(|_| "invalid clipboard UTF-8")?,
                (3, Value::Varint(v @ 0..=1)) => more = v != 0,
                (1..=3, _) => { self.pending = None; return Err("invalid clipboard field type") }
                _ => {}
            }
        }
        let mut combined = match self.pending.take() { Some((prev, t)) if prev == id => t, _ => String::new() };
        if combined.len() + text.len() > MAX_TEXT { return Err("clipboard text exceeds limit") }
        combined.push_str(text);
        if more { self.pending = Some((id, combined)); Ok(None) } else { Ok(Some(combined)) }
    }
}

/// Case 10 ClipboardChange request with plain text (format id 1), for Windows hosts.
fn text_request(request_id: u64, text: &str) -> Vec<u8> {
    let mut header = Vec::new(); int(1, request_id, &mut header);
    let mut data = Vec::new(); int(1, 1, &mut data); put_bytes(2, text.as_bytes(), &mut data);
    let mut rpc = Vec::new(); put_bytes(1, &header, &mut rpc); put_bytes(10, &data, &mut rpc); rpc
}

/// One session's clipboard: feed received CONTROL/TEXT messages and local copies; send what comes back
/// on the TEXT channel.
pub struct Clipboard {
    rich: Rich,
    plain: Assembly,
    rpc_plain: Assembly,
    seq: u64,
    /// Last text we offered: the same local text is not offered twice.
    last: Option<String>,
    /// Last text received, so the copy we just wrote locally is not offered back.
    received: Option<String>,
    target_mac: bool,
}

#[derive(Debug, Default, PartialEq)]
pub struct Received { pub replies: Vec<Vec<u8>>, pub text: Option<String> }

impl Clipboard {
    pub fn new(target_mac: bool, seed: u32) -> Self {
        Self { rich: Rich { seed, ..Default::default() }, plain: Assembly::default(), rpc_plain: Assembly::default(), seq: 100, last: None, received: None, target_mac }
    }
    fn next(&mut self) -> u64 { self.seq = self.seq.wrapping_add(1).max(100); self.seq }

    /// Text copied locally. Returns messages for the TEXT channel (empty if nothing changed).
    pub fn local(&mut self, text: &str) -> Result<Vec<Vec<u8>>, &'static str> {
        if text.is_empty() || self.last.as_deref() == Some(text) || self.received.as_deref() == Some(text) { return Ok(Vec::new()) }
        let id = self.next();
        let mut out = Vec::new();
        if self.target_mac {
            // The official Mac host only takes the rich offer; same format order upstream verified live.
            let offer = self.rich.offer(id, text.to_owned(), &[Format::Windows, Format::Mac])?;
            let seq = self.next(); out.push(envelope(seq, 21, &offer));
        } else {
            // Windows hosts apply case 10 and only acknowledge a rich offer.
            let rpc = text_request(id, text);
            let seq = self.next(); out.push(envelope(seq, 21, &rpc));
            self.rich.local = Some(text.to_owned());
        }
        self.last = Some(text.to_owned());
        Ok(out)
    }

    /// A message from the CONTROL or TEXT channel. Non-clipboard messages return nothing.
    pub fn receive(&mut self, data: &[u8]) -> Result<Received, &'static str> {
        if data.len() > MAX_BYTES + 1024 { return Err("clipboard message exceeds limit") }
        let Some(fields) = decode(data) else { return Ok(Received::default()) };
        let mut out = Received::default();
        for f in fields {
            let Value::Bytes(payload) = f.value else { continue };
            match f.number {
                17 => if let Some(text) = self.plain.accept(payload)? { out.text = Some(text) },
                21 => {
                    let mut seq = self.seq;
                    let (messages, text) = self.rich.request(payload, &mut || { seq = seq.wrapping_add(1).max(100); seq })?;
                    self.seq = seq;
                    if text.is_some() { out.text = text }
                    for (kind, body) in messages { let s = self.next(); out.replies.push(envelope(s, kind, &body)) }
                    // Case 10 plain text from a Windows host: apply and acknowledge.
                    if bytes(payload, 10)?.is_some() {
                        let h = header(payload)?.to_vec();
                        if let Some(text) = self.rpc_plain.accept(bytes(payload, 10)?.unwrap_or(&[]))? {
                            out.text = Some(text);
                            let mut resp = Vec::new(); put_bytes(1, &h, &mut resp); put_bytes(6, &[8, 1], &mut resp);
                            let s = self.next(); out.replies.push(envelope(s, 22, &resp));
                        }
                    }
                }
                22 => if let Some(text) = self.rich.response(payload)? { out.text = Some(text) },
                _ => {}
            }
        }
        if let Some(t) = &out.text {
            if t.contains('\0') { return Err("clipboard text contains NUL") }
            self.received = Some(t.clone());
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wire::blob;

    fn rpc_of(envelope: &[u8], kind: u32) -> Vec<u8> { blob(envelope, kind).unwrap().to_vec() }

    #[test]
    fn mac_host_round_trip() {
        // Mac host offers its pasteboard → we ack and ask → it confirms and sends a block → text.
        let mut c = Clipboard::new(true, 7);
        let mut mac = Vec::new(); int(1, 0, &mut mac); put_bytes(2, MAC_TEXT.as_bytes(), &mut mac);
        let mut list = Vec::new(); put_bytes(1, &mac, &mut list);
        let r = c.receive(&envelope(1, 21, &request(50, 1, &list))).unwrap();
        assert_eq!(r.replies.len(), 2);
        let ask_rpc = rpc_of(&r.replies[1], 21);
        let ask = bytes(bytes(&ask_rpc, 9).unwrap().unwrap(), 2).unwrap().unwrap().to_vec();
        assert_eq!(text_field(&ask, 3), Ok(MAC_TEXT));
        let key = text_field(&ask, 2).unwrap().to_owned();
        assert!(key.starts_with("00000007-"));
        let mut confirm = Vec::new(); int(1, 1, &mut confirm); put_bytes(2, key.as_bytes(), &mut confirm); int(3, 1, &mut confirm);
        assert_eq!(c.receive(&envelope(2, 22, &response(header(&ask_rpc).unwrap(), 2, &confirm))).unwrap().text, None);
        let mut block = Vec::new(); put_bytes(1, key.as_bytes(), &mut block); int(2, 0, &mut block); put_bytes(3, "中文 text\n".as_bytes(), &mut block);
        let r = c.receive(&envelope(3, 21, &request(51, 3, &block))).unwrap();
        assert_eq!(r.text.as_deref(), Some("中文 text\n"));
        // The text we just received is not offered back.
        assert!(c.local("中文 text\n").unwrap().is_empty());
    }

    #[test]
    fn local_copy_to_mac_host_serves_utf8() {
        let mut c = Clipboard::new(true, 1);
        let out = c.local("hi 你好").unwrap();
        assert_eq!(out.len(), 1);
        let offer = rpc_of(&out[0], 21);
        let list = bytes(bytes(&offer, 9).unwrap().unwrap(), 1).unwrap().unwrap().to_vec();
        let formats: Vec<Vec<u8>> = decode(&list).unwrap().into_iter().filter_map(|f| match f.value { Value::Bytes(b) => Some(b.to_vec()), _ => None }).collect();
        assert_eq!(formats.len(), 2);
        assert_eq!((number(&formats[1], 1), text_field(&formats[1], 2)), (Ok(0), Ok(MAC_TEXT)));
        // Same text again: nothing.
        assert!(c.local("hi 你好").unwrap().is_empty());
        // Host asks for the Mac format: confirmation + one UTF-8 block.
        let mut ask = Vec::new(); int(1, 0, &mut ask); put_bytes(2, b"k", &mut ask); put_bytes(3, MAC_TEXT.as_bytes(), &mut ask);
        let r = c.receive(&envelope(9, 21, &request(60, 2, &ask))).unwrap();
        assert_eq!(r.replies.len(), 2);
        let data = bytes(bytes(bytes(&rpc_of(&r.replies[1], 21), 9).unwrap().unwrap(), 3).unwrap().unwrap(), 3).unwrap().unwrap().to_vec();
        assert_eq!(data, "hi 你好".as_bytes());
    }

    #[test]
    fn windows_host_gets_case_10_and_utf16_on_request() {
        let mut c = Clipboard::new(false, 1);
        let out = c.local("A中\n").unwrap();
        let rpc = rpc_of(&out[0], 21);
        let data = bytes(&rpc, 10).unwrap().unwrap().to_vec();
        assert_eq!((number(&data, 1), text_field(&data, 2)), (Ok(1), Ok("A中\n")));
        let mut ask = Vec::new(); int(1, 13, &mut ask); put_bytes(2, b"k", &mut ask);
        let r = c.receive(&envelope(9, 21, &request(60, 2, &ask))).unwrap();
        let block = bytes(bytes(&rpc_of(&r.replies[1], 21), 9).unwrap().unwrap(), 3).unwrap().unwrap().to_vec();
        assert_eq!(bytes(&block, 3).unwrap().unwrap(), &[0x41, 0, 0x2d, 0x4e, 13, 0, 10, 0, 0, 0]);
    }

    #[test]
    fn plain_changes_and_case_10_from_host() {
        let mut c = Clipboard::new(false, 1);
        let mut part1 = Vec::new(); int(1, 5, &mut part1); put_bytes(2, b"ab", &mut part1); int(3, 1, &mut part1);
        let mut part2 = Vec::new(); int(1, 5, &mut part2); put_bytes(2, b"cd", &mut part2);
        assert_eq!(c.receive(&envelope(1, 17, &part1)).unwrap().text, None);
        assert_eq!(c.receive(&envelope(2, 17, &part2)).unwrap().text.as_deref(), Some("abcd"));
        let r = c.receive(&envelope(3, 21, &text_request(77, "x"))).unwrap();
        assert_eq!(r.text.as_deref(), Some("x"));
        assert_eq!(r.replies.len(), 1, "acknowledged");
    }

    #[test]
    fn ignores_other_messages_and_rejects_junk() {
        let mut c = Clipboard::new(true, 1);
        assert_eq!(c.receive(&envelope(1, 3, &[8, 1])).unwrap(), Received::default());
        assert_eq!(c.receive(&[0xff]).unwrap(), Received::default());
        let mut block = Vec::new(); put_bytes(1, b"unknown", &mut block); put_bytes(3, &[0, 0], &mut block);
        assert!(c.receive(&envelope(1, 21, &request(1, 3, &block))).is_err(), "unsolicited block");
        assert!(c.local(&"x".repeat(MAX_TEXT + 1)).is_err());
    }
}
