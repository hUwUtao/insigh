use assert_no_alloc::{AllocDisabler, assert_no_alloc};
use insigh_rt::{DenormalGuard, ring, triple_buffer};
use std::thread;

#[global_allocator]
static A: AllocDisabler = AllocDisabler;

#[test]
fn spsc_wrap_and_order() {
    let (mut p, mut c) = ring::<u32>(8);
    assert_eq!(p.capacity(), 8);
    let mut out = [0u32; 5];
    for round in 0..1000u32 {
        let base = round * 5;
        let data = [base, base + 1, base + 2, base + 3, base + 4];
        assert_eq!(p.push_slice(&data), 5);
        assert_eq!(c.pop_slice(&mut out), 5);
        assert_eq!(out, data);
    }
    assert_eq!(p.dropped(), 0);
}

#[test]
fn spsc_overflow_drops_without_blocking() {
    let (mut p, mut c) = ring::<u32>(4);
    assert_eq!(p.push_slice(&[1, 2, 3, 4, 5, 6]), 4);
    assert_eq!(p.dropped(), 2);
    assert!(!p.push(7));
    assert_eq!(p.dropped(), 3);
    let mut out = [0u32; 4];
    assert_eq!(c.pop_slice(&mut out), 4);
    assert_eq!(out, [1, 2, 3, 4]);
}

#[test]
fn spsc_cross_thread_stream() {
    let (mut p, mut c) = ring::<u64>(1024);
    let total = 200_000u64;
    let producer = thread::spawn(move || {
        let mut i = 0u64;
        while i < total {
            if p.push(i) {
                i += 1;
            }
        }
    });
    let mut expected = 0u64;
    while expected < total {
        if let Some(v) = c.pop() {
            assert_eq!(v, expected);
            expected += 1;
        }
    }
    producer.join().unwrap();
}

#[test]
fn spsc_zero_alloc_hot_path() {
    let (mut p, mut c) = ring::<f32>(256);
    let src = [0.5f32; 64];
    let mut dst = [0.0f32; 64];
    assert_no_alloc(|| {
        let _g = DenormalGuard::new();
        for _ in 0..1000 {
            let n = p.push_slice(&src);
            assert_eq!(n, 64);
            let m = c.pop_slice(&mut dst);
            assert_eq!(m, 64);
        }
    });
}

#[test]
fn triple_buffer_latest_wins() {
    let (mut p, mut c) = triple_buffer(0u64);
    assert_eq!(*c.read(), 0);
    assert!(!c.update());
    for i in 1..=50 {
        p.write(i);
    }
    assert!(c.update());
    assert_eq!(*c.output(), 50);
    assert!(!c.update());
}

#[test]
fn triple_buffer_zero_alloc() {
    let (mut p, mut c) = triple_buffer([0.0f32; 16]);
    assert_no_alloc(|| {
        for i in 0..1000 {
            let slot = p.input_mut();
            slot[0] = i as f32;
            p.publish();
            let out = c.read();
            assert_eq!(out[0], i as f32);
        }
    });
}
