use core::alloc::{AllocError, Allocator};
use core::fmt::Debug;
use core::marker::PhantomData;
use core::ops::Deref;
use core::{mem::ManuallyDrop, ptr::NonNull};

use alloc::alloc::AllocatorClone;
use alloc::sync::Arc;
use thiserror::Error;

use crate::ffi::*;
use crate::future::DynResult;
use crate::path::{Name, Path};
use crate::task::TaskSpawnError;
use macros::vtable;

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
/// Represents reconogized important categorization of files in a File System.
pub enum ResourceKind {
    #[default]
    /// A plain boring file.
    File = 0,
    /// A Collection of other objects (directory).
    Directory = 1,
    /// I/O Interface, a special [`Self::File`].
    Interface = 2,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
#[repr(C)]
pub struct DirectoryEntry {
    size: u64,
    name: Name,
    kind: ResourceKind,
    __rsvd: [u8; 7],
}

impl DirectoryEntry {
    #[inline]
    /// Returns the size the entry occupies in bytes.
    pub const fn size(&self) -> u64 {
        self.size
    }

    #[inline]
    /// Returns the name of the entry
    pub const fn name(&self) -> &Name {
        &self.name
    }
    #[inline]
    /// Returns the kind of the entry.
    pub const fn kind(&self) -> ResourceKind {
        self.kind
    }
}

/// Describes all interfaces that can be read from.
pub trait IORead {
    fn read_next(&mut self, buf: &mut [u8]) -> Result<usize>;
}

/// A trait for interfaces where you can change the read/write position.
pub trait IOSeek {
    fn seek(&mut self, wrench: SeekWhence) -> Result<u64>;
}

impl<T> IORead for core::io::Cursor<T>
where
    T: AsRef<[u8]>,
{
    fn read_next(&mut self, buf: &mut [u8]) -> Result<usize> {
        let position = self.position();

        let reader: &[u8] = &self.get_ref().as_ref()[position as usize..];
        let amount: usize = buf.len().min(reader.len());
        buf.copy_from_slice(&reader[..amount]);

        self.set_position(position + amount as u64);
        Ok(amount)
    }
}

impl<T> IOSeek for core::io::Cursor<T>
where
    T: AsRef<[u8]>,
{
    fn seek(&mut self, wrench: SeekWhence) -> Result<u64> {
        let len: usize = self.get_ref().as_ref().len();
        let position = self.position();
        let new_position = match wrench {
            SeekWhence::Current(am) => position + am,
            SeekWhence::End(e) => (len as u64).checked_sub(e).ok_or(IOError::OutOfBounds)?,
            SeekWhence::Start(s) => s,
        };

        if new_position > len as u64 {
            return Err(IOError::OutOfBounds);
        }

        self.set_position(new_position);
        Ok(new_position)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[repr(u16)]
pub enum IOError {
    #[error("Offset Out Of Bounds")]
    OutOfBounds,
    #[error("Out Of Memory")]
    OutOfMemory,
    #[error("Operation not Implemented")]
    NotImplemented,
    #[error("Unknown Label or Drive")]
    UnknownLabel,
    #[error("Resource Already Used")]
    AlreadyUsed,
    #[error("Resource Not Found")]
    NotFound,
    #[error("Resource Is Not A Directory")]
    NotADirectory,
    #[error("Resource Is Not A File")]
    NotAFile,
    #[error("Given String is too long")]
    StringTooLong,
    #[error("Integer overflow")]
    Overflow,
    #[error("Path is Invalid")]
    InvalidPath,
}

impl From<AllocError> for IOError {
    fn from(value: AllocError) -> Self {
        let AllocError = value;
        Self::OutOfMemory
    }
}

impl From<core::num::TryFromIntError> for IOError {
    fn from(value: core::num::TryFromIntError) -> Self {
        _ = value;
        Self::Overflow
    }
}

impl From<crate::task::TaskSpawnError> for IOError {
    fn from(value: crate::task::TaskSpawnError) -> Self {
        match value {
            TaskSpawnError::AllocError => Self::OutOfMemory,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum SeekWhence {
    Start(u64),
    End(u64),
    Current(u64),
}

impl SeekWhence {
    /// Returns the offset that this points to given the current offset and a size.
    pub const fn compute(self, off: u64, size: u64) -> u64 {
        match self {
            SeekWhence::Current(am) => off.saturating_add(am),
            SeekWhence::End(am) => size.saturating_sub(am),
            SeekWhence::Start(am) => am,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
/// Similar to [`SeekWhence`] but without Current
pub enum SeekOffset {
    Start(u64),
    End(u64),
}

impl SeekOffset {
    /// Returns the offset that this points to given a file size.
    pub const fn compute(self, size: u64) -> u64 {
        match self {
            Self::End(am) => size.saturating_sub(am),
            Self::Start(am) => am,
        }
    }
}

/// [`DynResult`]<'a, T, IOError>
pub type IOResult<'a, T> = DynResult<'a, T, IOError>;
pub type Result<T> = core::result::Result<T, IOError>;

#[inline(always)]
/// A not implemented error.
pub fn not_implemented<'a, T: Send + 'a>() -> IOResult<'a, T> {
    IOResult::err(IOError::NotImplemented)
}

/// A handle to an open IO interface.
#[vtable]
pub trait IOHandler: Send + Sync + Sized {
    /// Equiavlent to [`Self::open_at`](Path::EMPTY, subpath)
    fn open<'a>(self: &'a IORef<Self>, subpath: Path<'a>) -> IOResult<'a, IOHandle> {
        self.open_at(Path::EMPTY, subpath)
    }

    /// Opens a given `work_dir`/`subpath`  from the given I/O Handle returning another I/O Handle that represents that resource.
    ///
    /// Opening the root subpath `/` is supposed to create a new filesystem instance in case of a filesystem handle.
    fn open_at<'a>(
        self: &'a IORef<Self>,
        work_dir: Path<'a>,
        subpath: Path<'a>,
    ) -> IOResult<'a, IOHandle> {
        _ = work_dir;
        _ = subpath;
        not_implemented()
    }

    /// Creates a given `work_dir`/`subpath` "empty file" resource from the given I/O Handle returning another I/O Handle that represents that resource.
    fn create_file<'a>(
        self: &'a IORef<Self>,
        work_dir: Path<'a>,
        subpath: Path<'a>,
    ) -> IOResult<'a, IOHandle> {
        _ = work_dir;
        _ = subpath;
        not_implemented()
    }

    /// [`Self::create_file`] but for directories.
    fn create_directory<'a>(
        self: &'a IORef<Self>,
        work_dir: Path<'a>,
        subpath: Path<'a>,
    ) -> IOResult<'a, IOHandle> {
        _ = work_dir;
        _ = subpath;
        not_implemented()
    }

    /// [`Self::create_file`] but for interface files.
    fn create_interface<'a>(
        self: &'a IORef<Self>,
        work_dir: Path<'a>,
        subpath: Path<'a>,
        interface: IOHandle,
    ) -> IOResult<'a, ()> {
        _ = work_dir;
        _ = subpath;
        _ = interface;
        not_implemented()
    }

    /// Reads next directory entries from an open directory handle
    ///
    /// Seek may be used to confgiure this function if implemented.
    /// returns number of entries read.
    fn read_next_entries<'a>(
        self: &'a IORef<Self>,
        buf: &'a mut [DirectoryEntry],
    ) -> IOResult<'a, usize> {
        _ = buf;
        not_implemented()
    }

    fn size<'a>(self: &'a IORef<Self>) -> IOResult<'a, usize> {
        not_implemented()
    }

    /// Reads next maximum bytes to self returning number of bytes read.
    fn read_next<'a>(self: &'a IORef<Self>, buf: &'a mut [u8]) -> IOResult<'a, usize> {
        _ = buf;
        not_implemented()
    }

    /// Similar to [`Self::read_next`] but at a given offset.
    fn read<'a>(self: &'a IORef<Self>, at: SeekOffset, buf: &'a mut [u8]) -> IOResult<'a, usize> {
        _ = at;
        _ = buf;
        not_implemented()
    }

    /// Writes next maximum bytes to self returning number of bytes wrote.
    fn write_next<'a>(self: &'a IORef<Self>, buf: &'a [u8]) -> IOResult<'a, usize> {
        _ = buf;
        not_implemented()
    }

    /// Similar to [`Self::write_next`] but at a given offset.
    fn write<'a>(self: &'a IORef<Self>, at: SeekOffset, buf: &'a [u8]) -> IOResult<'a, usize> {
        _ = at;
        _ = buf;
        not_implemented()
    }
}

#[repr(C)]
/// An Opaque FFI safe IOHandle that refers to an [`IOHandler`].
pub struct IOHandle {
    private: OpaqueSelf<'static>,
    pub vtable: &'static IOHandlerVTable,
}

impl IOHandle {
    pub const fn this<'a>(&'a self) -> OpaqueSelf<'a> {
        self.private
    }

    const unsafe fn this_ref<'a>(&'a self) -> OpaqueSelf<'a> {
        OpaqueSelf::new(NonNull::from_ref(self).cast())
    }
}

impl Drop for IOHandle {
    fn drop(&mut self) {
        unsafe { (self.vtable.drop)(self.this()) }
    }
}

impl Clone for IOHandle {
    fn clone(&self) -> Self {
        let new_ptr = unsafe { (self.vtable.clone)(self.this()) };
        Self {
            private: new_ptr,
            vtable: self.vtable,
        }
    }
}

impl IOHandle {
    #[inline]
    /// [`IOHandler::open`]
    pub fn open<'a>(&'a self, subpath: Path<'a>) -> IOResult<'a, IOHandle> {
        let f = self.vtable.open;
        unsafe { (f)(self.this_ref(), subpath) }
    }

    #[inline]
    /// [`IOHandler::create_file`]
    pub fn create_file<'a>(
        &'a self,
        work_dir: Path<'a>,
        subpath: Path<'a>,
    ) -> IOResult<'a, IOHandle> {
        let f = self.vtable.create_file;
        unsafe { (f)(self.this_ref(), work_dir, subpath) }
    }

    #[inline]
    /// [`IOHandler::create_directory`]
    pub fn create_directory<'a>(
        &'a self,
        work_dir: Path<'a>,
        subpath: Path<'a>,
    ) -> IOResult<'a, IOHandle> {
        let f = self.vtable.create_directory;
        unsafe { (f)(self.this_ref(), work_dir, subpath) }
    }

    #[inline(always)]
    /// [`IOHandler::size`]
    pub fn size<'a>(&'a self) -> IOResult<'a, usize> {
        let f = self.vtable.size;
        unsafe { (f)(self.this_ref()) }
    }

    #[inline(always)]
    /// [`IOHandler::read`]
    pub fn read<'a>(&'a self, offset: SeekOffset, buf: &'a mut [u8]) -> IOResult<'a, usize> {
        let f = self.vtable.read;

        unsafe { (f)(self.this_ref(), offset, FFISliceMut::from(buf)) }
    }

    #[inline(always)]
    /// [`IOHandler::write`]
    pub fn write<'a>(&'a self, offset: SeekOffset, buf: &'a [u8]) -> IOResult<'a, usize> {
        let f = self.vtable.write;

        unsafe { (f)(self.this_ref(), offset, FFISlice::from(buf)) }
    }

    #[inline(always)]
    /// [`IOHandler::read_next_entries`]
    pub fn read_next_entries<'a>(&'a self, buf: &'a mut [DirectoryEntry]) -> IOResult<'a, usize> {
        let f = self.vtable.read_next_entries;

        unsafe { (f)(self.this_ref(), FFISliceMut::from(buf)) }
    }

    #[inline(always)]
    /// [`IOHandler::read_next]
    pub fn read_next<'a>(&'a self, buf: &'a mut [u8]) -> IOResult<'a, usize> {
        let f = self.vtable.read_next;

        unsafe { (f)(self.this_ref(), FFISliceMut::from(buf)) }
    }

    #[inline(always)]
    /// [`IOHandler::write_next]
    pub fn write_next<'a>(&'a self, buf: &'a [u8]) -> IOResult<'a, usize> {
        let f = self.vtable.write_next;

        unsafe { (f)(self.this_ref(), FFISlice::from(buf)) }
    }
}

impl PartialEq for IOHandle {
    fn eq(&self, other: &Self) -> bool {
        core::ptr::eq::<()>(
            self.private.as_ptr().as_ptr(),
            other.private.as_ptr().as_ptr(),
        )
    }
}

const fn arc_vtable<T: IOHandler + 'static, A: AllocatorClone>() -> &'static IOHandlerVTable {
    const { &IOHandlerVTable::new_with::<T>(arc_drop::<T, A>, arc_clone::<T, A>) }
}

const fn zst_vtable<T: IOHandler + 'static>() -> &'static IOHandlerVTable {
    const { &IOHandlerVTable::new_with::<T>(noop_drop, zst_clone::<T>) }
}

unsafe extern "C" fn noop_drop(_ptr: OpaqueSelf) {}
unsafe extern "C" fn zst_clone<T>(_ptr: OpaqueSelf) -> OpaqueSelf<'static> {
    OpaqueSelf::new(NonNull::<T>::dangling().cast())
}

unsafe extern "C" fn arc_drop<T, A: Allocator>(ptr: OpaqueSelf) {
    drop(unsafe { Arc::<T, A>::from_raw_in(ptr.as_ptr::<T>().as_ptr(), core::mem::conjure_zst()) });
}

unsafe extern "C" fn arc_clone<T, A: AllocatorClone>(ptr: OpaqueSelf) -> OpaqueSelf<'static> {
    unsafe {
        OpaqueSelf::new(
            NonNull::new_unchecked(
                Arc::<T, A>::into_raw_with_allocator(
                    (&*ManuallyDrop::new(Arc::<T, A>::from_raw_in(
                        ptr.as_ptr::<T>().as_ptr(),
                        core::mem::conjure_zst(),
                    )))
                        .clone(),
                )
                .0
                .cast_mut(),
            )
            .cast(),
        )
    }
}

impl IOHandle {
    #[inline(always)]
    /// Converts a given reference to an IOHandle into a reference to an IORef<T>, which is a typed IOHandle
    ///
    /// Safety: IOHandle must point to something of the given type.
    pub const unsafe fn as_ref_to<'a, T: IOHandler>(&'a self) -> &'a IORef<T> {
        // Safety: Layout of IORef is reper(transparent) to this.
        unsafe { core::mem::transmute::<&Self, &IORef<T>>(self) }
    }

    #[inline]
    /// # Safety: must follow [`core::mem::conjure_zst`] safety guidelines.
    pub const unsafe fn from_zst<T: IOHandler + 'static>() -> Self {
        const {
            assert!(
                size_of::<T>() == 0,
                "from_zst can only be called on a zero-sized type"
            )
        };

        Self {
            private: OpaqueSelf::new(NonNull::dangling()),
            vtable: zst_vtable::<T>(),
        }
    }

    /// Returns a generic `IOHandle` over an Arc Handle.
    #[inline]
    pub fn from_arc<T: IOHandler + 'static>(arc: Arc<T>) -> Self {
        unsafe { Self::from_arc_with_alloc(arc) }
    }

    #[inline]
    /// Same as [`Self::from_arc`] but arc can have a ZST Allocator.
    ///
    /// # Safety: [`core::mem::conjure_zst`] will be used to construct the allocator.
    pub unsafe fn from_arc_with_alloc<T: IOHandler + 'static, A: AllocatorClone>(
        arc: Arc<T, A>,
    ) -> Self {
        const {
            assert!(size_of::<A>() == 0, "Cannot store allocator in a IOHandle");
        }
        Self {
            private: unsafe {
                OpaqueSelf::new(
                    NonNull::new_unchecked(Arc::into_raw_with_allocator(arc).0.cast_mut()).cast(),
                )
            },
            vtable: arc_vtable::<T, A>(),
        }
    }
}

unsafe impl Send for IOHandle {}
unsafe impl Sync for IOHandle {}

impl Debug for IOHandle {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "IOHandle <{:p}>", self.private.as_ptr::<()>())
    }
}

impl IOHandler for () {}

#[repr(transparent)]
/// A not type erased version of [`IOHandle`].
///
/// It is particullary a shared wrapper around [`T`] such as [`Arc`].
pub struct IORef<T>(IOHandle, PhantomData<NonNull<T>>);

unsafe impl<T: Send> Send for IORef<T> {}
unsafe impl<T: Sync> Sync for IORef<T> {}

const _: () = assert!(size_of::<IORef<()>>() == size_of::<IOHandle>());

impl<T> IORef<T> {
    pub fn into_handle(self) -> IOHandle {
        self.0
    }
}
impl<T> Deref for IORef<T> {
    type Target = T;
    fn deref(&self) -> &Self::Target {
        unsafe { self.0.this().into_ref() }
    }
}

impl<T> Clone for IORef<T> {
    fn clone(&self) -> Self {
        Self {
            0: self.0.clone(),
            1: PhantomData,
        }
    }
}
