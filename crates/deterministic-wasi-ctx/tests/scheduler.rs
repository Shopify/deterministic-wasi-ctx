use anyhow::Result;
use std::time::Instant;
use wasmtime::{Memory, Store, TypedFunc};
use wasmtime_wasi::p1::WasiP1Ctx;

mod common;

#[macro_use]
extern crate more_asserts;

#[test]
fn test_sleep() -> Result<()> {
    common::test_instance::<_, (), _>("scheduler.wasm", |invoke_func| {
        let start = Instant::now();
        invoke_func("sleep", ())?;
        let duration = start.elapsed();
        assert_lt!(duration.as_millis(), 100);
        Ok(())
    })
}

#[test]
fn test_poll_oneoff_with_bad_in_ptr() -> Result<()> {
    common::test_instance("scheduler.wasm", |invoke_func| {
        // we want to ensure this doesn't cause a panic in the host and the error looks relevant
        let result: Result<i32, wasmtime::Error> =
            invoke_func("poll_oneoff_test", (i32::MAX - 16, 0, 1, 0));
        assert_has_ptr_related_error(result)
    })
}

#[test]
fn test_poll_oneoff_with_bad_out_ptr() -> Result<()> {
    common::test_instance("scheduler.wasm", |invoke_func| {
        // we want to ensure this doesn't cause a panic in the host and the error looks relevant
        let result: Result<i32, wasmtime::Error> =
            invoke_func("poll_oneoff_test", (0, i32::MAX - 16, 1, 0));
        assert_has_ptr_related_error(result)
    })
}

#[test]
fn test_poll_oneoff_with_bad_nevents_ptr() -> Result<()> {
    common::test_instance("scheduler.wasm", |invoke_func| {
        // we want to ensure this doesn't cause a panic in the host and the error looks relevant
        let result: Result<i32, wasmtime::Error> =
            invoke_func("poll_oneoff_test", (0, 0, 1, i32::MAX - 16));
        assert_has_ptr_related_error(result)
    })
}

fn assert_has_ptr_related_error(result: Result<i32, wasmtime::Error>) -> wasmtime::Result<()> {
    let error = result.unwrap_err();
    let inner_error = error.source().unwrap();
    let err_message = inner_error.to_string();
    if err_message.contains("Pointer out of bounds")
        || err_message.contains("out of bounds memory access")
    {
        Ok(())
    } else {
        Err(error)
    }
}

#[test]
fn test_poll_oneoff_with_missing_memory_export() -> wasmtime::Result<()> {
    let wat = r#"
(module
    (import "wasi_snapshot_preview1" "poll_oneoff" (func (;0;) (param i32 i32 i32 i32) (result i32)))
    (func (export "")
        (call 0 (i32.const 0) (i32.const 0) (i32.const 0) (i32.const 0))
        drop
    )
)    
    "#;
    common::test_instance_with_bytes(wat.as_bytes(), |invoke_func| {
        let result: Result<(), wasmtime::Error> = invoke_func("", ());
        let error = result.unwrap_err();
        let inner_error = error.source().unwrap();
        let err_message = inner_error.to_string();
        if err_message.contains("missing required memory export") {
            Ok(())
        } else {
            Err(error)
        }
    })
}

#[test]
fn test_poll_oneoff_with_memory_export_that_isnt_memory() -> wasmtime::Result<()> {
    let wat = r#"
(module
    (import "wasi_snapshot_preview1" "poll_oneoff" (func (;0;) (param i32 i32 i32 i32) (result i32)))
    (global (export "memory") i32 (i32.const 0))
    (func (export "")
        (call 0 (i32.const 0) (i32.const 0) (i32.const 0) (i32.const 0))
        drop
    )
)    
    "#;
    common::test_instance_with_bytes(wat.as_bytes(), |invoke_func| {
        let result: Result<(), wasmtime::Error> = invoke_func("", ());
        let error = result.unwrap_err();
        let inner_error = error.source().unwrap();
        let err_message = inner_error.to_string();
        if err_message.contains("missing required memory export") {
            Ok(())
        } else {
            Err(error)
        }
    })
}

const ERRNO_SUCCESS: i32 = 0;
const ERRNO_INVAL: i32 = 28;
const SUBSCRIPTION_SIZE: usize = 48;
const EVENT_SIZE: usize = 32;
const MEMORY_SIZE: usize = 65536;
const SENTINEL: u8 = 0xaa;

/// A guest with one page of memory that exports a direct wrapper around `poll_oneoff`.
struct PollOneoffGuest {
    store: Store<WasiP1Ctx>,
    memory: Memory,
    poll_oneoff: TypedFunc<(i32, i32, i32, i32), i32>,
}

impl PollOneoffGuest {
    fn new() -> wasmtime::Result<Self> {
        let wat = r#"
(module
    (import "wasi_snapshot_preview1" "poll_oneoff"
        (func $poll_oneoff (param i32 i32 i32 i32) (result i32)))
    (memory (export "memory") 1)
    (func (export "poll_oneoff") (param i32 i32 i32 i32) (result i32)
        (call $poll_oneoff (local.get 0) (local.get 1) (local.get 2) (local.get 3)))
)
        "#;
        let (mut store, instance) = common::instantiate_with_bytes(wat.as_bytes())?;
        let memory = instance.get_memory(&mut store, "memory").unwrap();
        let poll_oneoff = instance.get_typed_func(&mut store, "poll_oneoff")?;
        Ok(Self {
            store,
            memory,
            poll_oneoff,
        })
    }

    fn write(&mut self, offset: usize, bytes: &[u8]) {
        self.memory.write(&mut self.store, offset, bytes).unwrap();
    }

    fn fill(&mut self, offset: usize, len: usize) {
        self.fill_with(offset, len, SENTINEL);
    }

    fn fill_with(&mut self, offset: usize, len: usize, byte: u8) {
        self.write(offset, &vec![byte; len]);
    }

    fn read(&self, offset: usize, len: usize) -> Vec<u8> {
        let mut bytes = vec![0; len];
        self.memory.read(&self.store, offset, &mut bytes).unwrap();
        bytes
    }

    fn call(
        &mut self,
        in_ptr: i32,
        out_ptr: i32,
        nsubscriptions: i32,
        nevents_ptr: i32,
    ) -> wasmtime::Result<i32> {
        self.poll_oneoff.call(
            &mut self.store,
            (in_ptr, out_ptr, nsubscriptions, nevents_ptr),
        )
    }
}

/// Encodes a WASI Preview 1 `subscription` with the given `userdata` and tag.
fn subscription(userdata: u64, tag: u8) -> [u8; SUBSCRIPTION_SIZE] {
    let mut bytes = [0; SUBSCRIPTION_SIZE];
    bytes[..8].copy_from_slice(&userdata.to_le_bytes());
    bytes[8] = tag;
    bytes
}

/// Asserts the fields (not the padding) of the WASI Preview 1 `event` at `offset`.
fn assert_event(guest: &PollOneoffGuest, offset: usize, userdata: u64, type_: u8) {
    let event = guest.read(offset, EVENT_SIZE);
    assert_eq!(event[..8], userdata.to_le_bytes(), "event.userdata");
    assert_eq!(event[8..10], [0, 0], "event.error");
    assert_eq!(event[10], type_, "event.type");
    assert_eq!(event[16..24], [0; 8], "event.fd_readwrite.nbytes");
    assert_eq!(event[24..26], [0, 0], "event.fd_readwrite.flags");
}

#[test]
fn test_poll_oneoff_writes_zeroed_event_padding() -> wasmtime::Result<()> {
    const IN: usize = 0;
    const OUT: usize = 1024;
    const NEVENTS: usize = 2048;
    const NSUBSCRIPTIONS: usize = 8;

    let mut guest = PollOneoffGuest::new()?;
    for i in 0..NSUBSCRIPTIONS {
        let userdata = u64::MAX - i as u64;
        let tag = (i % 3) as u8;
        guest.write(IN + i * SUBSCRIPTION_SIZE, &subscription(userdata, tag));
    }
    guest.fill(OUT, NSUBSCRIPTIONS * EVENT_SIZE);

    let errno = guest.call(IN as i32, OUT as i32, NSUBSCRIPTIONS as i32, NEVENTS as i32)?;

    assert_eq!(errno, ERRNO_SUCCESS);
    for i in 0..NSUBSCRIPTIONS {
        let userdata = u64::MAX - i as u64;
        let tag = (i % 3) as u8;
        // Every byte of the event is written. The padding at bytes 11..16
        // and 26..32 is zero, so no host memory reaches the guest.
        let mut expected = [0; EVENT_SIZE];
        expected[..8].copy_from_slice(&userdata.to_le_bytes());
        expected[10] = tag;
        assert_eq!(
            guest.read(OUT + i * EVENT_SIZE, EVENT_SIZE),
            expected,
            "event {i}"
        );
    }
    Ok(())
}

#[test]
fn test_poll_oneoff_returns_inval_for_unknown_subscription_tag() -> wasmtime::Result<()> {
    const IN: usize = 0;
    const OUT: usize = 1024;
    const NEVENTS: usize = 2048;

    for tag in [3, 4, 0x7f, 0x80, 0xff] {
        let mut guest = PollOneoffGuest::new()?;
        guest.write(IN, &subscription(1, 0));
        guest.write(IN + SUBSCRIPTION_SIZE, &subscription(2, tag));
        guest.fill(OUT, 2 * EVENT_SIZE);
        guest.fill(NEVENTS, 4);

        let errno = guest.call(IN as i32, OUT as i32, 2, NEVENTS as i32)?;

        assert_eq!(errno, ERRNO_INVAL, "tag {tag}");
        // A subscription is validated before any event is written.
        assert_eq!(guest.read(OUT, 2 * EVENT_SIZE), [SENTINEL; 2 * EVENT_SIZE]);
        assert_eq!(guest.read(NEVENTS, 4), [SENTINEL; 4], "tag {tag}");
    }
    Ok(())
}

#[test]
fn test_poll_oneoff_returns_an_event_for_each_subscription() -> wasmtime::Result<()> {
    const IN: usize = 0;
    const OUT: usize = 1024;
    const NEVENTS: usize = 2048;

    let mut guest = PollOneoffGuest::new()?;
    for (i, tag) in [0u8, 1, 2].into_iter().enumerate() {
        let userdata = 0x0102_0304_0506_0700 + i as u64;
        guest.write(IN + i * SUBSCRIPTION_SIZE, &subscription(userdata, tag));
    }

    let errno = guest.call(IN as i32, OUT as i32, 3, NEVENTS as i32)?;

    assert_eq!(errno, ERRNO_SUCCESS);
    for (i, tag) in [0u8, 1, 2].into_iter().enumerate() {
        let userdata = 0x0102_0304_0506_0700 + i as u64;
        assert_event(&guest, OUT + i * EVENT_SIZE, userdata, tag);
    }
    assert_eq!(guest.read(NEVENTS, 4), 3u32.to_le_bytes());
    Ok(())
}

#[test]
fn test_poll_oneoff_reads_subscriptions_at_unaligned_addresses() -> wasmtime::Result<()> {
    const IN: usize = 1;
    const OUT: usize = 1027;
    const NEVENTS: usize = 2049;

    let mut guest = PollOneoffGuest::new()?;
    guest.write(IN, &subscription(0x1122_3344_5566_7788, 1));
    guest.write(
        IN + SUBSCRIPTION_SIZE,
        &subscription(0x99aa_bbcc_ddee_ff00, 2),
    );

    let errno = guest.call(IN as i32, OUT as i32, 2, NEVENTS as i32)?;

    assert_eq!(errno, ERRNO_SUCCESS);
    assert_event(&guest, OUT, 0x1122_3344_5566_7788, 1);
    assert_event(&guest, OUT + EVENT_SIZE, 0x99aa_bbcc_ddee_ff00, 2);
    assert_eq!(guest.read(NEVENTS, 4), 2u32.to_le_bytes());
    Ok(())
}

#[test]
fn test_poll_oneoff_writes_nevents_as_four_bytes() -> wasmtime::Result<()> {
    const IN: usize = 0;
    const OUT: usize = 1024;
    const NEVENTS: usize = 2048;

    let mut guest = PollOneoffGuest::new()?;
    guest.write(IN, &subscription(1, 0));
    guest.write(IN + SUBSCRIPTION_SIZE, &subscription(2, 0));
    guest.fill(NEVENTS, 8);

    let errno = guest.call(IN as i32, OUT as i32, 2, NEVENTS as i32)?;

    assert_eq!(errno, ERRNO_SUCCESS);
    assert_eq!(guest.read(NEVENTS, 4), 2u32.to_le_bytes());
    // The 4 bytes after the `nevents` slot are unchanged.
    assert_eq!(guest.read(NEVENTS + 4, 4), [SENTINEL; 4]);
    Ok(())
}

#[test]
fn test_poll_oneoff_writes_nevents_in_the_last_four_bytes_of_memory() -> wasmtime::Result<()> {
    const NEVENTS: usize = MEMORY_SIZE - 4;

    let mut guest = PollOneoffGuest::new()?;
    guest.write(0, &subscription(1, 0));

    let errno = guest.call(0, 1024, 1, NEVENTS as i32)?;

    assert_eq!(errno, ERRNO_SUCCESS);
    assert_eq!(guest.read(NEVENTS, 4), 1u32.to_le_bytes());
    Ok(())
}

#[test]
fn test_poll_oneoff_treats_arguments_as_unsigned() -> wasmtime::Result<()> {
    const OUT: usize = 32768;
    const NEVENTS: usize = 2048;
    // A huge `nsubscriptions` makes the host read all of memory as
    // subscriptions. Fill with a valid tag (`fd_write`) so that the read fails
    // only when it passes the end of memory.
    const FILL: u8 = 2;

    // Each case has one argument that is negative as an `i32`. As a WASI
    // `pointer` or `size` it is a large `u32`, so the call must fail with an
    // out-of-bounds error, and must not panic or write to guest memory.
    let cases = [
        (-(SUBSCRIPTION_SIZE as i32), OUT as i32, 1, NEVENTS as i32),
        (0, -(EVENT_SIZE as i32), 1, NEVENTS as i32),
        (0, OUT as i32, 1, -4),
        (0, OUT as i32, -1, NEVENTS as i32),
        (0, OUT as i32, i32::MIN, NEVENTS as i32),
    ];
    for (in_ptr, out_ptr, nsubscriptions, nevents_ptr) in cases {
        let mut guest = PollOneoffGuest::new()?;
        guest.fill_with(OUT, MEMORY_SIZE - OUT, FILL);
        guest.fill_with(NEVENTS, 4, FILL);

        let result = guest.call(in_ptr, out_ptr, nsubscriptions, nevents_ptr);

        assert_has_ptr_related_error(result)?;
        assert_eq!(guest.read(NEVENTS, 4), [FILL; 4]);
        if nsubscriptions < 0 {
            // Every subscription is read before any event is written.
            assert_eq!(
                guest.read(OUT, MEMORY_SIZE - OUT),
                vec![FILL; MEMORY_SIZE - OUT]
            );
        }
    }
    Ok(())
}

#[test]
fn test_yield() -> Result<()> {
    common::test_instance("scheduler.wasm", |invoke_func| {
        // it's difficult to test that yielding isn't yielding in practice since sched_yield is very fast
        // it's still worth testing that it doesn't panic
        invoke_func("yield", ())
    })
}
