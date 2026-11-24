//! The WASI Preview 1 types and constants used by `poll_oneoff`.

pub(crate) const ERRNO_SUCCESS: u16 = 0;
pub(crate) const ERRNO_INVAL: u16 = 28;
pub(crate) const EVENTTYPE_CLOCK: u8 = 0;
pub(crate) const EVENTTYPE_FD_READ: u8 = 1;
pub(crate) const EVENTTYPE_FD_WRITE: u8 = 2;

#[repr(C)]
#[derive(Copy, Clone)]
pub(crate) struct EventFdReadwrite {
    pub(crate) nbytes: u64,
    pub(crate) flags: u16,
}

#[repr(C)]
#[derive(Copy, Clone)]
pub(crate) struct Event {
    pub(crate) userdata: u64,
    pub(crate) error: u16,
    pub(crate) type_: u8,
    pub(crate) fd_readwrite: EventFdReadwrite,
}

/// The size in bytes of a WASI Preview 1 `subscription` record.
///
/// `poll_oneoff` reads only the first 9 bytes: `userdata` (`u64`, offset 0)
/// and the `u8` tag of the `u` union (offset 8). The rest of the record holds
/// the union's payload, aligned to 8 bytes.
pub(crate) const SUBSCRIPTION_SIZE: usize = 48;

#[cfg(test)]
mod tests {
    use super::Event;

    #[test]
    fn record_sizes_match_wasi_preview_1_abi() {
        assert_eq!(std::mem::size_of::<Event>(), 32);
    }
}
