use core::borrow::Borrow;

use crate::{ffi::FFIStr, misc::CompactString};

/// The maximum number of characters a path may contain
pub const MAX_PATH_LEN: usize = 1024;

/// The maximum number of characters a single part may contain in a path.
pub const MAX_NAME_LEN: usize = 104;

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
/// A path part name of maximum [`MAX_NAME_LEN`] characters.
pub struct Name(CompactString<MAX_NAME_LEN>);

impl Name {
    #[inline(always)]
    /// Creates a new Name referencing a given str if str.len() > [`MAX_NAME_LEN`]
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
/// Represents a reference to a path inside a resource, seperated by `/` and is utf8.
#[repr(C)]
pub struct Path<'a>(FFIStr<'a>);

impl<'a> Path<'a> {
    /// Path to the Root of a resource
    pub const ROOT: Path<'a> = Path::new("/");

    /// EMPTY path
    pub const EMPTY: Path<'a> = Path::new("");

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
        self.as_str().split('/').filter(|s| !s.is_empty())
    }

    /// Split the path into (path/name) where name is the last part that this path points to.
    pub fn split_end(&self) -> (Path<'a>, &'a str) {
        let str = self.as_str().trim_end_matches(|c| c == '/');
        let mut i = str.len();

        while i != 0 {
            i -= 1;

            if str.as_bytes()[i] == b'/' {
                break;
            }
        }

        let (path, name) = str.split_at(i + 1);

        (Path::new(path), name)
    }

    pub fn split_drive(&self) -> Option<(&'a str, Path<'a>)> {
        let str = self.as_str();
        let mut i = 0;

        while i < str.len() {
            if str.as_bytes()[i] == b':' {
                break;
            }

            i += 1;
        }

        let (drive, path) = str.split_at(i + 1);

        if drive.is_empty() || !drive.ends_with(':') {
            return None;
        }

        Some((&drive[..drive.len() - 1], Path::new(path)))
    }

    #[inline]
    pub fn is_root(&self) -> bool {
        self.as_str().is_empty() || self.as_str() == Self::ROOT.as_str()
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

impl Borrow<str> for Name {
    fn borrow(&self) -> &str {
        self.as_str()
    }
}
