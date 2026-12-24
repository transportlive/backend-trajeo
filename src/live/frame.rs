//! Binary frame of the contract, shared by the live socket and the history.

use bytes::{BufMut, Bytes, BytesMut};

pub const RECORD_BYTES: usize = 24;
pub const HEADER_BYTES: usize = 12;
pub const UNKNOWN_DELAY: i16 = i16::MIN;
pub const UNKNOWN_BYTE: u8 = u8::MAX;
/// Route index of a vehicle whose route is not in the current timetable.
pub const UNKNOWN_ROUTE: u16 = u16::MAX;
pub const FLAG_AT_STOP: u8 = 1;
pub const FLAG_STALE: u8 = 2;
/// Bits 2 and 3: body of the bus, 0 = unknown.
pub const BODY_SHIFT: u8 = 2;

pub type Record = [u8; RECORD_BYTES];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum FrameKind {
    Snapshot = 0,
    Delta = 1,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VehicleRecord {
    pub handle: u32,
    pub lat5: i32,
    pub lon5: i32,
    pub route: u16,
    pub delay: Option<i32>,
    pub time: u32,
    pub bearing: Option<u16>,
    pub speed_kmh: Option<u8>,
    pub crowding: u8,
    pub flags: u8,
}

impl VehicleRecord {
    pub fn encode(&self) -> Record {
        let delay = self.delay.map_or(UNKNOWN_DELAY, |d| d.clamp(-32_767, 32_767) as i16);
        let mut out = [0u8; RECORD_BYTES];
        out[0..4].copy_from_slice(&self.handle.to_le_bytes());
        out[4..8].copy_from_slice(&self.lat5.to_le_bytes());
        out[8..12].copy_from_slice(&self.lon5.to_le_bytes());
        out[12..14].copy_from_slice(&self.route.to_le_bytes());
        out[14..16].copy_from_slice(&delay.to_le_bytes());
        out[16..20].copy_from_slice(&self.time.to_le_bytes());
        out[20] = self.bearing.map_or(UNKNOWN_BYTE, |b| (b % 360 / 2) as u8);
        out[21] = self.speed_kmh.map_or(UNKNOWN_BYTE, |s| s.min(254));
        out[22] = self.crowding;
        out[23] = self.flags;
        out
    }
}

/// The counts are 16-bit: more vehicles than that cannot be sent in one frame,
/// and the network has at most about 1 600.
pub fn encode_frame<'a>(
    kind: FrameKind,
    feed_time: i64,
    records: impl Iterator<Item = &'a Record>,
    removed: &[u32],
) -> Bytes {
    let limit = usize::from(u16::MAX);
    let removed = &removed[..removed.len().min(limit)];
    let mut out = BytesMut::with_capacity(
        HEADER_BYTES + records.size_hint().0 * RECORD_BYTES + removed.len() * 4,
    );
    out.put_u8(1);
    out.put_u8(kind as u8);
    out.put_u16_le(0);
    out.put_u16_le(removed.len() as u16);
    out.put_u16_le(0);
    out.put_u32_le(u32::try_from(feed_time).unwrap_or(0));
    let mut count = 0u16;
    for record in records.take(limit) {
        out.put_slice(record);
        count += 1;
    }
    out[2..4].copy_from_slice(&count.to_le_bytes());
    for handle in removed {
        out.put_u32_le(*handle);
    }
    out.freeze()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout_matches_the_contract() {
        let record = VehicleRecord {
            handle: 0x0102_0304,
            lat5: 5_046_374,
            lon5: -1,
            route: 7,
            delay: Some(-90),
            time: 1_798_052_218,
            bearing: Some(359),
            speed_kmh: Some(36),
            crowding: 3,
            flags: FLAG_AT_STOP | FLAG_STALE,
        };
        let frame =
            encode_frame(FrameKind::Delta, 1_798_052_227, [record.encode()].iter(), &[9, 10]);
        assert_eq!(frame.len(), 12 + 24 + 8);
        assert_eq!(&frame[..8], &[1, 1, 1, 0, 2, 0, 0, 0]);
        assert_eq!(frame[8..12], 1_798_052_227u32.to_le_bytes());
        let r = &frame[12..36];
        assert_eq!(r[0..4], [4, 3, 2, 1]);
        assert_eq!(r[4..8], 5_046_374i32.to_le_bytes());
        assert_eq!(r[8..12], [0xff; 4]);
        assert_eq!(r[12..16], [7, 0, 0xa6, 0xff]);
        assert_eq!(r[16..20], 1_798_052_218u32.to_le_bytes());
        assert_eq!(r[20..24], [179, 36, 3, 3]);
        assert_eq!(frame[36..40], [9, 0, 0, 0]);
    }

    #[test]
    fn unknown_values() {
        let record = VehicleRecord {
            handle: 1,
            lat5: 0,
            lon5: 0,
            route: UNKNOWN_ROUTE,
            delay: None,
            time: 0,
            bearing: None,
            speed_kmh: None,
            crowding: 0,
            flags: 0,
        };
        let r = record.encode();
        assert_eq!(i16::from_le_bytes([r[14], r[15]]), -32_768);
        assert_eq!((r[20], r[21]), (255, 255));
    }
}
