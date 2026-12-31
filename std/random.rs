//! Keys that differ from run to run, so that hash maps cannot be filled on purpose
//! with colliding names. Not for secrets: an old processor has no RDRAND, and then
//! the clocks have to do.
use crate::sys::osaiku;

fn word(turn: u64) -> u64 {
    if core::arch::x86_64::__cpuid(1).ecx & (1 << 30) != 0 {
        for _ in 0..16 {
            let (value, good): (u64, u8);
            // SAFETY: the processor has the instruction, which touches only these.
            unsafe { core::arch::asm!("rdrand {}", "setc {}", out(reg) value, out(reg_byte) good) };
            if good != 0 {
                return value;
            }
        }
    }
    let mut x = osaiku::wall_micros() ^ osaiku::clock_ms().rotate_left(40) ^ turn.wrapping_mul(0x9e37_79b9_7f4a_7c15);
    for _ in 0..3 {
        x = (x ^ (x >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        x = (x ^ (x >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    }
    x ^ (x >> 31)
}
pub fn fill_bytes(bytes: &mut [u8]) {
    for (turn, piece) in bytes.chunks_mut(8).enumerate() {
        piece.copy_from_slice(&word(turn as u64).to_ne_bytes()[..piece.len()]);
    }
}
