//! The WASI Preview 1 types and constants used by `poll_oneoff`.

pub(crate) const ERRNO_SUCCESS: u16 = 0;
pub(crate) const ERRNO_INVAL: u16 = 28;
pub(crate) const EVENTTYPE_CLOCK: u8 = 0;
pub(crate) const EVENTTYPE_FD_READ: u8 = 1;
pub(crate) const EVENTTYPE_FD_WRITE: u8 = 2;

/// The size in bytes of a WASI Preview 1 `event` record.
pub(crate) const EVENT_SIZE: usize = 32;

pub(crate) struct EventFdReadwrite {
    pub(crate) nbytes: u64,
    pub(crate) flags: u16,
}

pub(crate) struct Event {
    pub(crate) userdata: u64,
    pub(crate) error: u16,
    pub(crate) type_: u8,
    pub(crate) fd_readwrite: EventFdReadwrite,
}

impl Event {
    /// Encodes the event in the WASI Preview 1 `event` layout.
    ///
    /// Every byte is written. The padding bytes are zero, so no host memory
    /// reaches the guest.
    pub(crate) fn to_bytes(&self) -> [u8; EVENT_SIZE] {
        let mut bytes = [0u8; EVENT_SIZE];
        bytes[0..8].copy_from_slice(&self.userdata.to_le_bytes());
        bytes[8..10].copy_from_slice(&self.error.to_le_bytes());
        bytes[10] = self.type_;
        // Bytes 11..16 are padding.
        bytes[16..24].copy_from_slice(&self.fd_readwrite.nbytes.to_le_bytes());
        bytes[24..26].copy_from_slice(&self.fd_readwrite.flags.to_le_bytes());
        // Bytes 26..32 are padding.
        bytes
    }
}

/// The size in bytes of a WASI Preview 1 `subscription` record.
///
/// `poll_oneoff` reads only the first 9 bytes: `userdata` (`u64`, offset 0)
/// and the `u8` tag of the `u` union (offset 8). The rest of the record holds
/// the union's payload, aligned to 8 bytes.
pub(crate) const SUBSCRIPTION_SIZE: usize = 48;

#[cfg(test)]
mod tests {
    use super::{Event, EventFdReadwrite};

    #[test]
    fn event_to_bytes_matches_wasi_preview_1_layout_with_zeroed_padding() {
        let event = Event {
            userdata: 0x0102_0304_0506_0708,
            error: 0x090a,
            type_: 0x0b,
            fd_readwrite: EventFdReadwrite {
                nbytes: 0x1112_1314_1516_1718,
                flags: 0x191a,
            },
        };

        #[rustfmt::skip]
        let expected = [
            0x08, 0x07, 0x06, 0x05, 0x04, 0x03, 0x02, 0x01, // userdata
            0x0a, 0x09,                                     // error
            0x0b,                                           // type
            0x00, 0x00, 0x00, 0x00, 0x00,                   // padding
            0x18, 0x17, 0x16, 0x15, 0x14, 0x13, 0x12, 0x11, // fd_readwrite.nbytes
            0x1a, 0x19,                                     // fd_readwrite.flags
            0x00, 0x00, 0x00, 0x00, 0x00, 0x00,             // padding
        ];
        assert_eq!(event.to_bytes(), expected);
    }
}
