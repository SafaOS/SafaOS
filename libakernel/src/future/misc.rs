use core::alloc::AllocError;

use crate::{ffi::FFIResult, future::DynFut};

#[inline(always)]
/// Maps a future output to another given a map function
pub async fn map_fut<E, O, F>(fut: F, map: impl FnOnce(O) -> E) -> E
where
    F: Future<Output = O>,
{
    map(fut.await)
}

pin_project_lite::pin_project! {
    #[repr(C)]
    /// A wrapper around [`DynFut`] that provides a more convient method to return a Results from an FFI call.
    ///
    /// Is FFI Safe and takes `Result`s and outputs `Result`s however it internally converts the results to `FFIResult`s.
    pub struct DynResult<'a, O, E> {
        #[pin]
        fut: DynFut<'a, FFIResult<O, E>>,
    }
}

impl<'a, O, E> DynResult<'a, O, E>
where
    O: Send + 'a,
    E: Send + 'a,
{
    /// Returns an Ok completed value
    #[inline(always)]
    pub fn ok(o: O) -> Self {
        Self::new(core::future::ready(Ok(o)))
    }
    #[inline(always)]
    /// Returns an Err completed value
    pub fn err(e: E) -> Self {
        Self::new(core::future::ready(Err(e)))
    }
}

impl<'a, O, E> DynResult<'a, O, E> {
    /// Constructs a new dynamic future.
    ///
    /// Panicks if this fails as opposite to [`Self::try_new`].
    pub fn new<F>(fut: F) -> Self
    where
        F: Future<Output = Result<O, E>> + Send + 'a,
    {
        Self {
            fut: DynFut::<'a>::new(map_fut(fut, |f| FFIResult::from_result(f))),
        }
    }

    #[inline]
    pub fn try_new<F>(fut: F) -> Result<Self, AllocError>
    where
        F: Future<Output = Result<O, E>> + Send + 'a,
    {
        DynFut::<'a>::try_new(map_fut(fut, |f| FFIResult::from_result(f))).map(|fut| Self { fut })
    }
}

impl<'a, O, E> Future for DynResult<'a, O, E> {
    type Output = Result<O, E>;
    #[inline(always)]
    fn poll(
        self: core::pin::Pin<&mut Self>,
        cx: &mut core::task::Context<'_>,
    ) -> core::task::Poll<Self::Output> {
        self.project().fut.poll(cx).map(|o| o.into_result())
    }
}
