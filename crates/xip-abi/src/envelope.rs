//! Envelope helpers for XIP modules and hosts: re-exports [`frpc::envelope`] and provides
//! the narrowed numeric-only [`DeviceEnvelope`] prefix decoder used by XIP stream routers.

pub use frpc::envelope::*;

use fval::wire::{Decoder as WireDecoder, Token, op};
use fval::{Error, MAX_TAG};

/// Narrowed numeric-only device request/notification envelope
/// (`{2: method | 14: event, 3: id, 5: fields, 13: cid}`) rejecting response/error (`6`, `7`)
/// and unsupported forwarding/payload (`4`, `9`, `10`) keys at parse time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DeviceEnvelope<'a> {
    /// Positive numeric component ID (`tag 13`, `1..=i32::MAX`).
    pub cid: u32,
    /// Positive RPC method ID (`tag 2`), or `0` for notifications.
    pub method: u32,
    /// Positive event/notification ID (`tag 14`), or `0` for RPC requests.
    pub event: u32,
    /// Optional non-negative correlation token (`tag 3`, `0..=i64::MAX`).
    pub id: Option<u64>,
    /// Borrowed container under field `5`, or empty `TAGGED` (`&[0xF4, 0xFF]`) when absent.
    pub fields: &'a [u8],
}

/// Result of parsing a numeric request/notification envelope prefix within `max_bytes`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DevicePrefix<'a> {
    /// Complete root envelope decoded; `body_offset` marks the first raw body byte.
    Complete {
        /// Narrowed envelope view.
        envelope: DeviceEnvelope<'a>,
        /// Byte offset immediately after the envelope header.
        body_offset: usize,
    },
    /// Valid prefix so far; read more bytes from the stream.
    Incomplete,
    /// Malformed Part 1 wire data, invalid keys, or over `max_bytes`.
    Invalid,
}

static EMPTY_TAGGED: [u8; 2] = [op::TAGGED, op::BREAK];

/// Decode a Part 1 numeric request or notification envelope prefix at the start of `data`
/// in a single pass, enforcing caller-selected header limit `max_bytes`.
pub fn decode_device_request_prefix(data: &[u8], max_bytes: usize) -> DevicePrefix<'_> {
    let mut dec = WireDecoder::new(data);
    let res = (|| -> fval::Result<DeviceEnvelope<'_>> {
        let is_tagged = match dec.next()? {
            Token::BeginTagged => true,
            Token::BeginMap => false,
            _ => return Err(Error::TypeMismatch),
        };
        let mut cid: u32 = 0;
        let mut method: u32 = 0;
        let mut event: u32 = 0;
        let mut id: Option<u64> = None;
        let mut fields: &'_ [u8] = &EMPTY_TAGGED;
        loop {
            match dec.peek_byte() {
                None => return Err(Error::NeedMore),
                Some(op::BREAK) => {
                    dec.consume_break();
                    break;
                }
                Some(op::EOM) => return Err(Error::Invalid),
                Some(_) => {}
            }
            let key = dec.u64()?;
            if is_tagged && (key == 0 || key > MAX_TAG as u64) {
                return Err(Error::TagOrder);
            }
            match key {
                2 => {
                    let v = dec.u64()?;
                    if v == 0 || v > i32::MAX as u64 {
                        return Err(Error::Bounds);
                    }
                    method = v as u32;
                }
                3 => {
                    let v = dec.u64()?;
                    if v > i64::MAX as u64 {
                        return Err(Error::Bounds);
                    }
                    id = Some(v);
                }
                5 => {
                    let start = dec.position();
                    match dec.peek_byte() {
                        Some(op::TAGGED | op::MAP | op::LIST) => {}
                        None => return Err(Error::NeedMore),
                        _ => return Err(Error::TypeMismatch),
                    }
                    dec.skip()?;
                    fields = &data[start..dec.position()];
                }
                13 => {
                    let v = dec.u64()?;
                    if v == 0 || v > i32::MAX as u64 {
                        return Err(Error::Bounds);
                    }
                    cid = v as u32;
                }
                14 => {
                    let v = dec.u64()?;
                    if v == 0 || v > i32::MAX as u64 {
                        return Err(Error::Bounds);
                    }
                    event = v as u32;
                }
                4 | 6 | 7 | 9 | 10 => return Err(Error::TypeMismatch),
                _ => {
                    dec.skip()?;
                }
            }
            if dec.position() > max_bytes {
                return Err(Error::Bounds);
            }
        }
        // Require non-zero cid and exactly one of `method` or `event`.
        if cid == 0 || (method == 0) == (event == 0) {
            return Err(Error::Invalid);
        }
        Ok(DeviceEnvelope {
            cid,
            method,
            event,
            id,
            fields,
        })
    })();
    match res {
        Ok(envelope) if dec.position() <= max_bytes => DevicePrefix::Complete {
            envelope,
            body_offset: dec.position(),
        },
        Ok(_) => DevicePrefix::Invalid,
        Err(Error::NeedMore) if data.len() < max_bytes => DevicePrefix::Incomplete,
        Err(_) => DevicePrefix::Invalid,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fval::compat::{Writer, get_int};
    use fval::wire::Encoder;

    #[test]
    fn decode_device_request_prefix_single_pass_and_rejects_unsupported_keys() {
        let mut buf = [0u8; 64];
        let mut w = Writer::new(&mut buf);
        w.begin_tagged()
            .uint(2)
            .uint(2)
            .uint(3)
            .uint(9)
            .uint(5)
            .begin_tagged()
            .uint(1)
            .int(-7)
            .end()
            .uint(13)
            .uint(8)
            .end();
        let wire = w.finish().unwrap();

        for prefix in 0..wire.len() {
            assert_eq!(
                decode_device_request_prefix(&wire[..prefix], 512),
                DevicePrefix::Incomplete,
                "prefix {prefix}"
            );
        }

        match decode_device_request_prefix(wire, 512) {
            DevicePrefix::Complete {
                envelope,
                body_offset,
            } => {
                assert_eq!(body_offset, wire.len());
                assert_eq!(envelope.cid, 8);
                assert_eq!(envelope.method, 2);
                assert_eq!(envelope.event, 0);
                assert_eq!(envelope.id, Some(9));
                assert_eq!(get_int(envelope.fields, 1), Ok(Some(-7)));
            }
            other => panic!("unexpected {other:?}"),
        }

        // Both method and event set must fail.
        let mut both = [0u8; 32];
        let mut be = Encoder::from_slice(&mut both);
        be.begin_tagged().unwrap();
        be.u64(2).unwrap();
        be.u64(1).unwrap();
        be.u64(13).unwrap();
        be.u64(8).unwrap();
        be.u64(14).unwrap();
        be.u64(1).unwrap();
        be.end().unwrap();
        let blen = be.len();
        assert_eq!(
            decode_device_request_prefix(&both[..blen], 256),
            DevicePrefix::Invalid
        );

        // Unsupported forwarding key (`to = 9`) must fail.
        let mut unsupported = [0u8; 48];
        let mut ue = Encoder::from_slice(&mut unsupported);
        ue.begin_tagged().unwrap();
        ue.u64(2).unwrap();
        ue.u64(1).unwrap();
        ue.u64(9).unwrap();
        ue.bytes(b"peer.local").unwrap();
        ue.u64(13).unwrap();
        ue.u64(8).unwrap();
        ue.end().unwrap();
        let ulen = ue.len();
        assert_eq!(
            decode_device_request_prefix(&unsupported[..ulen], 256),
            DevicePrefix::Invalid
        );
    }
}
