//! Exercise the real port helpers without executing a native system call.
#![cfg(target_arch = "x86_64")]

#[path = "../../std/osaiku.rs"]
mod bridge;
use osaiku_runtime::abi::{number::*, MAX_LOG_WRITE_LEN};

#[test]
fn worker_sleeps_respect_the_per_call_limit() {
    for (us, expected) in [
        (0, vec![]),
        (200_000, vec![200_000]),
        (201_000, vec![200_000, 1000]),
        (420_001, vec![200_000, 200_000, 20_001]),
    ] {
        let mut waits = vec![];
        bridge::sleep_with(us, |op, arg| match op {
            THREAD_SELF => 2,
            THREAD_SLEEP => {
                waits.push(arg);
                0
            }
            _ => panic!("unexpected operation {op}"),
        });
        assert_eq!(waits, expected);
    }
}

#[test]
fn main_waits_until_its_deadline_and_preserves_a_wakeup() {
    let mut time = 0i64;
    let mut notice = true;
    let mut restored = 0;
    bridge::sleep_with(201_000, |op, arg| match op {
        THREAD_SELF => 1,
        MODEL_RUNTIME_CLOCK => time / 1000,
        THREAD_EVENT_WAIT => {
            assert!((1..=200_000).contains(&arg));
            if !std::mem::take(&mut notice) {
                time += arg as i64;
            }
            0
        }
        THREAD_EVENT_NOTIFY => {
            assert_eq!(arg, 0);
            assert!(time >= 201_000);
            notice = true;
            restored += 1;
            0
        }
        _ => panic!("unexpected operation {op}"),
    });
    assert!(notice);
    assert_eq!(restored, 1);
}

#[test]
fn a_rejected_sleep_does_not_count_as_elapsed_time() {
    let mut time = 0;
    bridge::sleep_with(10_000, |op, _| match op {
        THREAD_SELF => 2,
        THREAD_SLEEP => -5,
        MODEL_RUNTIME_CLOCK => time,
        SCHEDULER_YIELD => {
            time += 1;
            0
        }
        _ => panic!("unexpected operation {op}"),
    });
    assert!(time >= 10);
}

#[test]
fn log_parts_keep_every_complete_character() {
    for offset in 0..4 {
        for letter in ["ą", "€", "🌿"] {
            let text = "a".repeat(MAX_LOG_WRITE_LEN - offset) + letter + &"dalszy ciąg ".repeat(48);
            let mut read = String::new();
            bridge::log_parts(text.as_bytes(), |part| {
                assert!((1..=MAX_LOG_WRITE_LEN).contains(&part.len()));
                read.push_str(part);
            });
            assert_eq!(read, text);
        }
    }
    let mut read = String::new();
    bridge::log_parts(b"a\xffb\xe2", |part| read.push_str(part));
    assert_eq!(read, "ab");
}
