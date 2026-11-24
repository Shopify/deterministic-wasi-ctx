use std::{mem, slice};

use crate::wasi_abi::{
    Event, EventFdReadwrite, ERRNO_INVAL, ERRNO_SUCCESS, EVENTTYPE_CLOCK, EVENTTYPE_FD_READ,
    EVENTTYPE_FD_WRITE, SUBSCRIPTION_SIZE,
};
use wasmtime::{format_err, AsContext, Caller, Linker, Memory, Result};

/// Adds implementations for WASI preview 1 `poll_oneoff` and `sched_yield` to
/// the linker which will return immediately.
/// Note: This function will enable shadowing on the linker.
pub fn replace_scheduling_functions<T>(linker: &mut Linker<T>) -> Result<()>
where
    T: Send + 'static,
{
    override_scheduling_functions(linker, "wasi_snapshot_preview1")
}

/// Adds implementations for WASI preview 0 `poll_oneoff` and `sched_yield` to
/// the linker which will return immediately.
/// Note: This function will enable shadowing on the linker.
pub fn replace_scheduling_functions_for_wasi_preview_0<T>(linker: &mut Linker<T>) -> Result<()>
where
    T: Send + 'static,
{
    override_scheduling_functions(linker, "wasi_unstable")
}

fn override_scheduling_functions<T: 'static>(linker: &mut Linker<T>, module: &str) -> Result<()> {
    linker.allow_shadowing(true);
    linker.func_wrap(
        module,
        "poll_oneoff",
        // All four arguments are WASI `pointer` or `size` values, which are
        // unsigned 32-bit integers. Taking them as `u32` makes the casts to
        // `usize` below zero-extend, not sign-extend.
        // See https://github.com/WebAssembly/WASI/blob/3d5e0553cd01dd4d6e2c06ad2a702ee9dda17b7f/legacy/tools/witx-docs.md#pointers
        |mut caller: Caller<'_, T>,
         in_ptr: u32,
         out_ptr: u32,
         nsubscriptions: u32,
         nevents_ptr: u32|
         -> Result<i32> {
            let in_ptr = in_ptr as usize;
            let out_ptr = out_ptr as usize;
            let nevents_ptr = nevents_ptr as usize;
            let memory = caller
                .get_export("memory")
                .map_or_else(|| Err(format_err!("missing required memory export")), Ok)?
                .into_memory()
                .map_or_else(|| Err(format_err!("missing required memory export")), Ok)?;

            // Validate every subscription before writing to guest memory. An
            // unknown subscription type then returns `inval` and leaves the
            // events and `nevents` unchanged, as `wasmtime-wasi` does.
            for i in 0..nsubscriptions as usize {
                let (_, event_type) = read_subscription(&memory, &caller, in_ptr, i)?;
                if event_type.is_none() {
                    return Ok(ERRNO_INVAL as i32);
                }
            }

            for i in 0..nsubscriptions as usize {
                let (userdata, event_type) = read_subscription(&memory, &caller, in_ptr, i)?;
                let Some(event_type) = event_type else {
                    return Ok(ERRNO_INVAL as i32);
                };

                // Create a successful `Event` for each subscription.
                let event = Event {
                    userdata,
                    error: ERRNO_SUCCESS,
                    type_: event_type,
                    fd_readwrite: EventFdReadwrite {
                        nbytes: 0,
                        flags: 0,
                    },
                };

                // Write the event into memory at `out_ptr`.
                let offset = record_offset(out_ptr, i, mem::size_of::<Event>())?;
                let event_buffer = unsafe {
                    slice::from_raw_parts(
                        &event as *const Event as *const u8,
                        mem::size_of::<Event>(),
                    )
                };
                memory.write(&mut caller, offset, event_buffer)?
            }

            // Copy number of subscriptions into number of events pointer.
            // `nevents` is a WASI `size`, so write 4 bytes (`u32`), not a
            // host `usize`.
            let buffer = nsubscriptions.to_le_bytes();
            memory.write(&mut caller, nevents_ptr, &buffer)?;

            Ok(ERRNO_SUCCESS as i32)
        },
    )?;

    linker.func_wrap(module, "sched_yield", || ERRNO_SUCCESS as i32)?;

    Ok(())
}

/// Reads the subscription at `index` in the array at `in_ptr`.
///
/// Returns the subscription's `userdata` and its event type. The event type is
/// `None` if the guest supplied an unknown subscription tag.
fn read_subscription(
    memory: &Memory,
    store: impl AsContext,
    in_ptr: usize,
    index: usize,
) -> Result<(u64, Option<u8>)> {
    let offset = record_offset(in_ptr, index, SUBSCRIPTION_SIZE)?;
    let mut buffer = [0u8; SUBSCRIPTION_SIZE];
    memory.read(store, offset, &mut buffer)?;

    // A `subscription` starts with `userdata: u64`, then the `u8` tag of `u`.
    // Decode the fields from the bytes; do not cast the buffer to a struct.
    let [u0, u1, u2, u3, u4, u5, u6, u7, tag, ..] = buffer;
    let userdata = u64::from_le_bytes([u0, u1, u2, u3, u4, u5, u6, u7]);

    // See https://github.com/WebAssembly/wasi-libc/blob/e9524a0980b9bb6bb92e87a41ed1055bdda5bb86/libc-bottom-half/headers/public/wasi/api.h#L1100-L1121
    // for the mapping between the integers and the event type.
    let event_type = match tag {
        0 => Some(EVENTTYPE_CLOCK),
        1 => Some(EVENTTYPE_FD_READ),
        2 => Some(EVENTTYPE_FD_WRITE),
        _ => None,
    };

    Ok((userdata, event_type))
}

/// Returns the guest address of the record at `index` in an array of
/// `record_size`-byte records that starts at `base`.
///
/// Fails if the address overflows `usize`. This can only happen on hosts with
/// a 32-bit `usize`.
fn record_offset(base: usize, index: usize, record_size: usize) -> Result<usize> {
    index
        .checked_mul(record_size)
        .and_then(|delta| base.checked_add(delta))
        .ok_or_else(|| format_err!("poll_oneoff record address overflows usize"))
}

#[cfg(test)]
mod tests {
    use super::record_offset;

    #[test]
    fn record_offset_adds_the_index_times_the_record_size_to_the_base() {
        assert_eq!(record_offset(100, 3, 48).unwrap(), 244);
    }

    #[test]
    fn record_offset_fails_when_the_address_overflows() {
        assert!(record_offset(usize::MAX, 1, 48).is_err());
        assert!(record_offset(0, usize::MAX, 48).is_err());
    }
}
