//! Implemention for file system Drive and re-exports for resource pathes.

use core::{hash::Hash, ops::Deref};

/// See [`Drive`]
pub const MAX_DRIVE_NAME_LEN: usize = 8;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(C, align(8))]
/// A Drive is the label the filesystem goes by
pub struct Drive(CompactString<8>);

impl Drive {
    #[inline(always)]
    /// Creates a new Drive referencing a given str if str.len() > [`MAX_NAME_LEN`]
    pub const fn new(v: &str) -> Option<Self> {
        match CompactString::new(v) {
            Some(c) => Some(Self(c)),
            None => None,
        }
    }

    /// Returns the Drive label as a string
    pub const fn as_str(&self) -> &str {
        self.0.as_str()
    }
}

impl Deref for Drive {
    type Target = str;
    fn deref(&self) -> &Self::Target {
        self.as_str()
    }
}
impl Hash for Drive {
    fn hash<H: core::hash::Hasher>(&self, state: &mut H) {
        self.as_str().hash(state);
    }
}

impl PartialOrd for Drive {
    #[inline(always)]
    fn partial_cmp(&self, other: &Self) -> Option<core::cmp::Ordering> {
        let s = u64::from_ne_bytes(self.0.into_bytes());
        let o = u64::from_ne_bytes(other.0.into_bytes());
        s.partial_cmp(&o)
    }
}
impl Ord for Drive {
    #[inline(always)]
    fn cmp(&self, other: &Self) -> core::cmp::Ordering {
        let s = u64::from_ne_bytes(self.0.into_bytes());
        let o = u64::from_ne_bytes(other.0.into_bytes());

        s.cmp(&o)
    }
}

use libakernel::misc::CompactString;
pub use libakernel::path::*;
