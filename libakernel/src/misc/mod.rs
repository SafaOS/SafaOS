mod frame;
mod memory;
mod page;

use core::{
    hash::Hash,
    ops::{Div, Mul},
};

pub use frame::*;
pub use memory::*;
pub use page::*;

#[inline(always)]
pub const fn to_previous_multiple_of<T: Copy>(x: T, alignment: T) -> T
where
    T: [const] Mul<Output = T> + [const] Div<Output = T>,
{
    (x / alignment) * alignment
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[repr(transparent)]
/// A Stack Stored UTF-8 string of maximum MAX characters.
pub struct CompactString<const MAX: usize>([u8; MAX]);

impl<const MAX: usize> CompactString<MAX> {
    #[inline(always)]
    /// Creates a new CompactString a given str if str.len() > [`MAX`]
    pub const fn new(v: &str) -> Option<Self> {
        let mut bytes = [0xff; MAX];

        if v.len() > MAX {
            return None;
        }

        let (used, _) = bytes.split_at_mut(v.len());
        used.copy_from_slice(v.as_bytes());

        Some(Self(bytes))
    }

    /// Computes the length of the string
    /// is O(N), not called len to not overlap with &str.
    pub const fn utf8_len(&self) -> usize {
        let mut len = 0;
        while len < self.0.len() {
            if self.0[len] == 0xff {
                break;
            }

            len += 1;
        }

        len
    }

    /// Returns as a string
    ///
    /// Might be a bit expensive as it calls [`Self::utf8_len`].
    pub const fn as_str(&self) -> &str {
        let (used, _) = self.0.split_at(self.utf8_len());
        // Safety: Only way to construct this is with [`Self::new`]
        unsafe { core::str::from_utf8_unchecked(used) }
    }

    /// Returns as a muttable string
    /// Might be a bit expensive as it calls [`Self::utf8_len`].
    pub const fn as_str_mut(&mut self) -> &mut str {
        let len = self.utf8_len();
        let (used, _) = self.0.split_at_mut(len);
        // Safety: Only way to construct this is with [`Self::new`]
        unsafe { core::str::from_utf8_unchecked_mut(used) }
    }

    #[inline(always)]
    /// Returns the bytes that makes this string, some of them may be unused.
    pub const fn into_bytes(self) -> [u8; MAX] {
        self.0
    }
}

impl<const MAX: usize> Hash for CompactString<MAX> {
    fn hash<H: core::hash::Hasher>(&self, state: &mut H) {
        self.as_str().hash(state);
    }
}

impl<const MAX: usize> Default for CompactString<MAX> {
    fn default() -> Self {
        Self([0xFF; MAX])
    }
}
