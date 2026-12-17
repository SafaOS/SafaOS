mod llist;
mod rbtree;

use core::{borrow::Borrow, cmp::Ordering};

pub use llist::*;
pub use rbtree::*;

/// A query trait for searching a collection by key.
///
/// K is the raw value type stored in the tree.
pub trait QueryFor<Q: ?Sized> {
    /// Match this against key, returning an [`Ordering`] indicating how the key compares to the value.
    fn compare(&self, key: &Q) -> Ordering;
}

pub trait RawQueryFor<Q: ?Sized> {
    fn compare(&self, key: &Q) -> Ordering;
}

impl<K, Q: ?Sized + Ord> QueryFor<Q> for K
where
    K: Borrow<Q>,
{
    fn compare(&self, query: &Q) -> Ordering {
        query.cmp(self.borrow())
    }
}
