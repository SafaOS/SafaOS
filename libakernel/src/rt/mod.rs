//! Kernel's runtime stuff, this provides abstraction to kernel I/O and scheduling primitives.

pub mod driver;
pub mod interrupt;

#[cfg(test)]
pub(crate) mod test_util;
