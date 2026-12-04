use core::fmt::Display;

use libakernel::misc::VirtAddr;

use crate::{arch::registers::StackFrame, modules::get_name_of_address};

#[derive(Clone, Copy)]
/// Given an address format displays information about it.
pub struct DisplayAddr(pub VirtAddr);
impl Display for DisplayAddr {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        let address = self.0;
        write!(f, "{:#x}", address.raw())?;
        if let Some(r) = get_name_of_address(address, |module, name| {
            if let Some((module, base)) = module {
                let off = address - base;
                write!(f, " <{module} + {off}>")?;
            }

            write!(f, " <{:#}>", rustc_demangle::demangle(name))?;
            Ok::<_, core::fmt::Error>(())
        }) {
            r?;
        }
        writeln!(f)?;
        Ok(())
    }
}

#[derive(Clone, Copy)]
pub struct StackTrace<'a>(StackFrame<'a>);

impl<'a> StackTrace<'a> {
    #[allow(unused)]
    #[inline(always)]
    pub unsafe fn get_from_fp(fp: *const u8) -> Option<Self> {
        unsafe { StackFrame::from_fp(fp).map(|s| Self(s)) }
    }

    /// Gets the current Stack Trace, unsafe because the StackTrace may be corrupted
    #[inline(always)]
    pub unsafe fn current() -> Self {
        Self(unsafe { StackFrame::get_current() })
    }
}

impl<'a> Display for StackTrace<'a> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        unsafe {
            const MAX_TRACES: usize = 16;

            let mut fp = self.0;
            writeln!(f, "\x1B[34mStack trace:")?;
            for _ in 0..MAX_TRACES {
                let address = VirtAddr::from_ptr(fp.call_ptr());

                write!(f, " {}", DisplayAddr(address))?;

                let Some(frame) = fp.prev() else {
                    break;
                };

                fp = frame;
            }
            write!(f, "\x1B[0m")?;
        }
        Ok(())
    }
}
