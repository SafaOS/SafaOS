use crate::misc::IterPage;

/// Performs a TLB shootdown for addresses starting at `start`, and ending at `end`.
///
/// Exclusive but if start == end, it is going to flush start.
///
/// # Safety
/// Current implementations for all current architectures are safe however, you must make sure `start` and `end` are a multiple of [`PAGE_SIZE`], and end > start.
pub fn flush_cache_pages(pages: IterPage) {
    // The number 33 was picked based on configuration I found on my linux machine
    // /sys/kernel/debug/x86/tlb_single_page_flush_ceiling
    if pages.len() > 33 {
        unsafe {
            core::arch::asm!("mov {0}, cr3; mov cr3, {0}", out(reg) _, options(nostack, preserves_flags))
        };
    } else {
        for page in pages {
            unsafe {
                core::arch::asm!("invlpg [{}]", in(reg) *page.addr(), options(nostack, preserves_flags))
            }
        }
    }
}
