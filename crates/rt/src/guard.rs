//! RAII denormal (subnormal) floating-point guard.
//!
//! Sets FTZ (Flush-To-Zero) and DAZ (Denormals-Are-Zero) on x86/x86_64 (MXCSR)
//! and FZ on aarch64 (FPCR), restoring the host's previous register state on drop.

/// Restores the calling thread's floating-point control register on drop.
pub struct DenormalGuard {
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    prev_mxcsr: u32,
    #[cfg(target_arch = "aarch64")]
    prev_fpcr: u64,
}

impl DenormalGuard {
    /// Enable FTZ/DAZ for the lifetime of the returned guard.
    #[inline]
    pub fn new() -> Self {
        #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
        unsafe {
            let prev = get_mxcsr();
            // Bit 15: FTZ (Flush To Zero), Bit 6: DAZ (Denormals Are Zero)
            let desired = prev | (1 << 15) | (1 << 6);
            if desired != prev {
                set_mxcsr(desired);
            }
            Self { prev_mxcsr: prev }
        }
        #[cfg(target_arch = "aarch64")]
        unsafe {
            let prev: u64;
            core::arch::asm!("mrs {}, fpcr", out(reg) prev, options(nomem, nostack, preserves_flags));
            // Bit 24: FZ (Flushing Denormalized numbers to zero)
            let desired = prev | (1 << 24);
            if desired != prev {
                core::arch::asm!("msr fpcr, {}", in(reg) desired, options(nomem, nostack, preserves_flags));
            }
            Self { prev_fpcr: prev }
        }
        #[cfg(not(any(target_arch = "x86", target_arch = "x86_64", target_arch = "aarch64")))]
        {
            Self {}
        }
    }
}

impl Default for DenormalGuard {
    #[inline]
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for DenormalGuard {
    #[inline]
    fn drop(&mut self) {
        #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
        unsafe {
            let cur = get_mxcsr();
            if cur != self.prev_mxcsr {
                set_mxcsr(self.prev_mxcsr);
            }
        }
        #[cfg(target_arch = "aarch64")]
        unsafe {
            core::arch::asm!("msr fpcr, {}", in(reg) self.prev_fpcr, options(nomem, nostack, preserves_flags));
        }
    }
}

#[cfg(target_arch = "x86_64")]
#[inline]
unsafe fn get_mxcsr() -> u32 {
    let mut val: u32 = 0;
    unsafe {
        core::arch::asm!("stmxcsr [{}]", in(reg) &mut val, options(nostack, preserves_flags));
    }
    val
}

#[cfg(target_arch = "x86_64")]
#[inline]
unsafe fn set_mxcsr(val: u32) {
    unsafe {
        core::arch::asm!("ldmxcsr [{}]", in(reg) &val, options(nostack, preserves_flags));
    }
}

#[cfg(target_arch = "x86")]
#[inline]
unsafe fn get_mxcsr() -> u32 {
    let mut val: u32 = 0;
    unsafe {
        core::arch::asm!("stmxcsr [{}]", in(reg) &mut val, options(nostack, preserves_flags));
    }
    val
}

#[cfg(target_arch = "x86")]
#[inline]
unsafe fn set_mxcsr(val: u32) {
    unsafe {
        core::arch::asm!("ldmxcsr [{}]", in(reg) &val, options(nostack, preserves_flags));
    }
}
