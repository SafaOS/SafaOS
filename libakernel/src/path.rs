use crate::ffi::FFIStr;

/// Path to the Root of a resource
pub const ROOT: Path<'static> = Path::new("/");

/// The maximum number of characters a path may contain
pub const MAX_PATH_LEN: usize = 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
/// Represents a reference to a path inside a resource, seperated by `/` and is utf8.
#[repr(C)]
pub struct Path<'a>(FFIStr<'a>);

impl<'a> Path<'a> {
    #[inline(always)]
    pub const fn new(s: &'a str) -> Self {
        Self(FFIStr::from_str(s))
    }

    #[inline(always)]
    /// Returns the path as a string slice
    pub const fn as_str(&self) -> &'a str {
        self.0.into_str()
    }

    #[inline]
    /// Returns an iterator over all path parts
    pub fn parts(&self) -> impl Iterator<Item = &'a str> {
        self.as_str().split('/')
    }

    #[inline]
    pub fn is_root(&self) -> bool {
        self.as_str().is_empty() || self.as_str() == ROOT.as_str()
    }
}

impl<'a> From<Path<'a>> for &'a str {
    #[inline(always)]
    fn from(value: Path<'a>) -> Self {
        value.as_str()
    }
}

impl<'a> From<&'a str> for Path<'a> {
    #[inline(always)]
    fn from(value: &'a str) -> Self {
        Self::new(value)
    }
}
