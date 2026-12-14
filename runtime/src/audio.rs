//! Stereo PCM output at 48 kHz. Start from a focused window. Once a write
//! succeeds the process may continue while that window stays open, including
//! when minimized. Other applications can play concurrently. Retry only the
//! unwritten suffix of a short write.
pub fn write(frames: &[[i16; 2]]) -> Result<usize, isize> {
    submit(frames, 0)
}

/// Optional elapsed times in monotonic milliseconds. No sample content or
/// absolute client clock is required. None means not measured. The kernel
/// never uses these application-reported fields for admission or scheduling.
#[derive(Clone, Copy, Default)]
pub struct Timing {
    pub sleep_overrun_ms: Option<u64>,
    pub callback_ms: Option<u64>,
    pub ready_to_submit_ms: Option<u64>,
}

impl Timing {
    fn word(self) -> u64 {
        let field = |n: Option<u64>| n.map_or(65535, |v| v.min(65534));
        (0xa17e_u64 << 48)
            | field(self.sleep_overrun_ms) << 32
            | field(self.callback_ms) << 16
            | field(self.ready_to_submit_ms)
    }
}

/// Same acceptance and short-write semantics as write. Older kernels ignore
/// the optional third argument of AudioWrite.
pub fn write_timed(frames: &[[i16; 2]], timing: Timing) -> Result<usize, isize> {
    submit(frames, timing.word())
}

fn submit(frames: &[[i16; 2]], timing: u64) -> Result<usize, isize> {
    if frames.is_empty() || frames.len() > 4096 {
        return Err(crate::abi::SYSCALL_ERR_INVALID_BUFFER);
    }
    let bytes = core::mem::size_of_val(frames);
    // The kernel copies whole interleaved frames before returning.
    let result =
        unsafe { crate::raw::syscall(417, [frames.as_ptr() as u64, bytes as u64, timing, 0, 0]) }
            as isize;
    if result < 0 {
        return Err(result);
    }
    let accepted = result as usize;
    if accepted > bytes || accepted % 4 != 0 {
        return Err(crate::abi::SYSCALL_ERR_INVALID_STATE);
    }
    Ok(accepted / 4)
}
