//! Bytes of a segment: a compressed header, then a chunk for each tile.

use anyhow::Result;

use super::{Header, MAGIC, Slot, Way};
use crate::carriers::qualified;
use crate::core::geo::{read_signed, read_varint, write_signed, write_varint};

pub(super) fn compress(bytes: &[u8]) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    let mut encoder = zstd::stream::write::Encoder::new(&mut out, 3)?;
    encoder.include_checksum(true)?;
    std::io::Write::write_all(&mut encoder, bytes)?;
    encoder.finish()?;
    Ok(out)
}

pub(super) fn decompress(bytes: &[u8], limit: usize) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    let reader = zstd::stream::read::Decoder::with_buffer(bytes)?;
    std::io::Read::read_to_end(&mut std::io::Read::take(reader, limit as u64), &mut out)?;
    Ok(out)
}

/// Writes a segment tile by tile.
pub(super) struct Writer {
    pub(super) header: Header,
    pub(super) chunks: Vec<u8>,
}

impl Writer {
    pub(super) fn tile(&mut self, key: u32, raw: &[u8]) -> Result<()> {
        if raw.is_empty() {
            return Ok(());
        }
        let bytes = compress(raw)?;
        let slot = Slot { offset: self.chunks.len() as u64, length: bytes.len() as u32 };
        self.header.tiles.insert(key, slot);
        self.chunks.extend(bytes);
        Ok(())
    }

    pub(super) fn finish(self) -> Result<Vec<u8>> {
        let h = &self.header;
        let mut head = Vec::new();
        write_signed(&mut head, h.start);
        write_varint(&mut head, h.recorded.len() as u64);
        h.recorded.iter().for_each(|mask| write_varint(&mut head, u64::from(*mask)));
        write_varint(&mut head, h.routes.len() as u64);
        for route in &h.routes {
            write_varint(&mut head, route.len() as u64);
            head.extend_from_slice(route.as_bytes());
        }
        write_varint(&mut head, h.ways.len() as u64);
        let mut last = 0i64;
        for way in &h.ways {
            write_signed(&mut head, way.root as i64 - last);
            last = way.root as i64;
            write_varint(&mut head, u64::from(way.route));
            write_varint(&mut head, way.last.map_or(0, |p| u64::from(p) + 1));
        }
        write_varint(&mut head, h.tiles.len() as u64);
        let mut last = 0;
        for (key, slot) in &h.tiles {
            write_varint(&mut head, u64::from(key - last));
            last = *key;
            write_varint(&mut head, u64::from(slot.length));
        }
        let head = compress(&head)?;
        let mut out = MAGIC.to_vec();
        out.extend((head.len() as u32).to_le_bytes());
        out.extend(head);
        out.extend(self.chunks);
        Ok(out)
    }
}

pub(super) fn read_header(bytes: &[u8]) -> Option<Header> {
    let input = &mut &bytes[..];
    let count = |input: &mut &[u8]| {
        let value = usize::try_from(read_varint(input)?).ok()?;
        (value <= input.len()).then_some(value)
    };
    let mut header = Header { start: read_signed(input)?, ..Default::default() };
    for _ in 0..count(input)? {
        header.recorded.push(u32::try_from(read_varint(input)?).ok()?);
    }
    for _ in 0..count(input)? {
        let length = count(input)?;
        let (id, rest) = input.split_at(length);
        header.routes.push(qualified(String::from_utf8(id.to_vec()).ok()?));
        *input = rest;
    }
    let mut root = 0i64;
    for _ in 0..count(input)? {
        root = root.checked_add(read_signed(input)?)?;
        let route = u32::try_from(read_varint(input)?).ok()?;
        header.routes.get(route as usize)?;
        let last = read_varint(input)?.checked_sub(1).map(|p| p as u32);
        header.ways.push(Way { root: root as u64, route, last });
    }
    let (mut key, mut offset) = (0u32, 0u64);
    for _ in 0..count(input)? {
        key = key.checked_add(u32::try_from(read_varint(input)?).ok()?)?;
        let length = u32::try_from(read_varint(input)?).ok()?;
        header.tiles.insert(key, Slot { offset, length });
        offset += u64::from(length);
    }
    Some(header)
}
