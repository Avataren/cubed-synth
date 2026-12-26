//! The processor's own counters of this thread: instructions and cycles, read in some
//! thirty instructions without asking the kernel each time.
//!
//! Linux on x86-64 only, by hand, as the crate has no use for `libc`. The kernel shows
//! each counter as a page of memory (`perf_event_open(2)`): which register it is in, and
//! what to add to it.

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
mod imp {
    use std::arch::asm;
    use std::sync::atomic::{compiler_fence, Ordering};

    const PERF_EVENT_OPEN: usize = 298;
    const MMAP: usize = 9;

    unsafe fn call(number: usize, args: [usize; 6]) -> isize {
        let result: isize;
        asm!("syscall", inlateout("rax") number as isize => result, in("rdi") args[0],
            in("rsi") args[1], in("rdx") args[2], in("r10") args[3], in("r8") args[4],
            in("r9") args[5], lateout("rcx") _, lateout("r11") _);
        result
    }

    pub struct Counters([*const u8; 2]);

    impl Counters {
        /// `None` where the kernel does not allow it.
        pub fn open() -> Option<Counters> {
            // Instructions and cycles, by the kernel's numbers.
            let [instructions, cycles] = [1u64, 0].map(|event| unsafe { open_one(event) });
            Some(Counters([instructions?, cycles?]))
        }

        /// Instructions and cycles of this thread so far.
        pub fn read(&self) -> [u64; 2] {
            self.0.map(|page| unsafe { read_one(page) })
        }
    }

    unsafe fn open_one(event: u64) -> Option<*const u8> {
        // `perf_event_attr` in its first form (64 bytes): the kind (hardware), the size,
        // the event; bits 5 and 6 leave out the kernel and the hypervisor.
        let mut attr = [0u64; 8];
        attr[0] = 64 << 32;
        attr[1] = event;
        attr[5] = 1 << 5 | 1 << 6;
        let here = attr.as_ptr() as usize;
        let file = call(PERF_EVENT_OPEN, [here, 0, usize::MAX, usize::MAX, 0, 0]);
        if file < 0 {
            return None;
        }
        // One page, to read, shared.
        let page = call(MMAP, [0, 4096, 1, 1, file as usize, 0]);
        if page < 0 && page > -4096 {
            return None;
        }
        let page = page as usize as *const u8;
        // Whether a program may read the register itself.
        let allowed = (page.add(40) as *const u64).read_volatile() >> 2 & 1 == 1;
        allowed.then_some(page)
    }

    #[inline(always)]
    unsafe fn read_one(page: *const u8) -> u64 {
        let lock = page.add(8) as *const u32;
        loop {
            let seen = lock.read_volatile();
            compiler_fence(Ordering::SeqCst);
            let index = (page.add(12) as *const u32).read_volatile();
            let offset = (page.add(16) as *const i64).read_volatile();
            let width = (page.add(48) as *const u16).read_volatile() as u32;
            let mut count = offset;
            if index != 0 {
                let (low, high): (u32, u32);
                asm!("rdpmc", in("ecx") index - 1, out("eax") low, out("edx") high,
                    options(nomem, nostack));
                let raw = ((high as u64) << 32 | low as u64) as i64;
                let shift = 64 - width.clamp(1, 64);
                count += raw << shift >> shift;
            }
            compiler_fence(Ordering::SeqCst);
            if lock.read_volatile() == seen {
                return count as u64;
            }
        }
    }

    pub fn flush_denormals() {
        let mut control = 0u32;
        unsafe {
            asm!("stmxcsr [{}]", in(reg) &mut control);
            // Results to zero, and operands taken as zero.
            control |= 1 << 15 | 1 << 6;
            asm!("ldmxcsr [{}]", in(reg) &control);
        }
    }
}

#[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
mod imp {
    pub struct Counters;

    impl Counters {
        pub fn open() -> Option<Counters> {
            None
        }

        pub fn read(&self) -> [u64; 2] {
            [0; 2]
        }
    }

    pub fn flush_denormals() {}
}

pub use imp::{flush_denormals, Counters};
