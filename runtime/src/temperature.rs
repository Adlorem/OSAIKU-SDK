//! The processor package's own thermal sensor. A GPU integrated in the
//! processor shares that package, so this is its temperature too; it says
//! nothing about a card of its own.
pub const SYSCALL: u64 = 430;

/// What the two registers of an Intel processor say, in degrees Celsius: how
/// far the package is below the temperature at which it protects itself
/// (`status`, IA32_PACKAGE_THERM_STATUS), and which one that is (`target`,
/// MSR_TEMPERATURE_TARGET). None for a reading no working processor gives.
pub const fn celsius(status: u64, target: u64) -> Option<u8> {
    let limit = (target >> 16 & 0xff) as u8;
    let below = (status >> 16 & 0x7f) as u8;
    if limit < 60 || limit > 125 || below >= limit {
        None
    } else {
        Some(limit - below)
    }
}

/// Degrees Celsius now. None on a computer, or in a virtual one, whose
/// processor has no such sensor.
#[cfg(all(target_arch = "x86_64", target_os = "none"))]
pub fn processor() -> Option<u8> {
    // SAFETY: no pointers; the kernel only returns a value.
    let value = unsafe { crate::raw::syscall(SYSCALL, [0; 5]) } as i64;
    u8::try_from(value).ok().filter(|degrees| *degrees != 0)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_reading_counts_down_from_the_limit() {
        // 100 degrees, 28 below it; the bits around both fields are ignored.
        assert_eq!(
            celsius(0x8800_0000 | 28 << 16 | 0xffff, 0x64_0a00),
            Some(72)
        );
        assert_eq!(celsius(0, 100 << 16), Some(100));
        // Neither an empty register nor a reading at or below zero.
        assert_eq!(celsius(28 << 16, 0), None);
        assert_eq!(celsius(100 << 16, 100 << 16), None);
        assert_eq!(celsius(0x7f << 16, 100 << 16), None);
        assert_eq!(celsius(0, 0xff << 16), None);
    }
}
