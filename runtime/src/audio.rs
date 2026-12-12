//! Foreground stereo PCM output at 48 kHz. A short write leaves the suffix with the caller.
pub fn write(frames: &[[i16; 2]]) -> Result<usize, isize> {
    if frames.is_empty() || frames.len() > 4096 {
        return Err(crate::abi::SYSCALL_ERR_INVALID_BUFFER);
    }
    let bytes = core::mem::size_of_val(frames);
    // The kernel copies whole interleaved frames before returning.
    let result =
        unsafe { crate::raw::syscall(417, [frames.as_ptr() as u64, bytes as u64, 0, 0, 0]) }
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
