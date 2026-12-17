use core::{
    marker::PhantomData,
    sync::atomic::{AtomicU64, Ordering},
};

use libakernel::{
    io::{self, IOError, IOHandle, IOHandler, IORef, IOResult, SeekOffset, not_implemented},
    path::Path,
    sync::Arc,
};

pub type Inode = usize;

libakernel::slab::quick_slab!(
    "IoFile",
    pub IoFileSlab,
    { core::alloc::Layout::new::<IOFile<()>>().extend(core::alloc::Layout::new::<[usize; 2]>()).expect("failed to get layout").0 },
    IO_FILE_INI
);

pub struct IOFile<T> {
    fs_handle: IORef<T>,
    offset: AtomicU64,
    inode: Inode,
}

pub fn handle<F: FileSystem>(f: &IORef<F>, inode: Inode) -> io::Result<IOHandle> {
    let arc = Arc::<IOFile<F>, IoFileSlab>::try_new_in(
        IOFile {
            fs_handle: f.clone(),
            inode,
            offset: AtomicU64::new(0),
        },
        IoFileSlab,
    )?;
    // Safety: inhabited with no drop destructor
    Ok(unsafe { IOHandle::from_arc_with_alloc(arc) })
}

impl<T: FileSystem> IOHandler for IOFile<T> {
    fn read<'a>(self: &'a IORef<Self>, at: SeekOffset, buf: &'a mut [u8]) -> IOResult<'a, usize> {
        <T as FileSystem>::read(&*self.fs_handle, at, self.inode, buf)
    }

    fn read_next<'a>(self: &'a IORef<Self>, buf: &'a mut [u8]) -> IOResult<'a, usize> {
        IOResult::new(async move {
            let offset = self.offset.load(Ordering::Acquire);
            let am = self.read(SeekOffset::Start(offset), buf).await?;

            _ = self.offset.store(offset + am as u64, Ordering::Release);
            Ok(am)
        })
    }

    fn write<'a>(self: &'a IORef<Self>, at: SeekOffset, buf: &'a [u8]) -> IOResult<'a, usize> {
        <T as FileSystem>::write(&*self.fs_handle, at, self.inode, buf)
    }

    fn write_next<'a>(self: &'a IORef<Self>, buf: &'a [u8]) -> IOResult<'a, usize> {
        IOResult::new(async move {
            let offset = self.offset.load(Ordering::Acquire);
            let am = self.write(SeekOffset::Start(offset), buf).await?;

            _ = self.offset.store(offset + am as u64, Ordering::Release);
            Ok(am)
        })
    }
}

#[derive(Debug)]
pub enum CreateRequest {
    EmptyFile,
    EmptyDirectory,
    Interface(IOHandle),
}

pub trait FileSystem: Send + Sync + 'static {
    fn create_instance() -> Result<Self, IOError>
    where
        Self: Sized;
    fn lookup<'a>(&'a self, work_dir: Path<'a>, subpath: Path<'a>) -> IOResult<'a, Inode>;
    fn create<'a>(
        &'a self,
        node: Inode,
        name: &'a str,
        request: CreateRequest,
    ) -> IOResult<'a, Inode> {
        _ = node;
        _ = name;
        _ = request;
        not_implemented()
    }
    fn remove<'a>(&'a self, parent: Inode, name: &'a str, id: Inode) -> IOResult<'a, ()> {
        _ = parent;
        _ = name;
        _ = id;
        not_implemented()
    }
    fn on_sync<'a>(&'a self, node: Inode) -> IOResult<'a, ()> {
        _ = node;
        IOResult::ok(())
    }

    fn on_close<'a>(&'a self, node: Inode) -> IOResult<'a, ()> {
        _ = node;
        IOResult::ok(())
    }

    fn read<'a>(
        &'a self,
        offset: SeekOffset,
        inode: Inode,
        buf: &'a mut [u8],
    ) -> IOResult<'a, usize>;
    fn write<'a>(&'a self, offset: SeekOffset, inode: Inode, buf: &'a [u8]) -> IOResult<'a, usize> {
        _ = offset;
        _ = inode;
        _ = buf;
        not_implemented()
    }
}

#[macro_export]
macro_rules! __impl_io {
    ($t: ty) => {
        mod __priv_impl_io {
            use super::*;
            use libakernel::{
                io::{IOHandle, IOHandler, IORef, IOResult},
                path::Path,
                sync::Arc,
            };
            use $crate::driver::*;

            impl IOHandler for $t {
                fn open_at<'a>(
                    self: &'a IORef<Self>,
                    work_dir: Path<'a>,
                    subpath: Path<'a>,
                ) -> IOResult<'a, IOHandle> {
                    IOResult::new(async move {
                        let inode = self.lookup(work_dir, subpath).await?;
                        handle(self, inode)
                    })
                }

                fn create_directory<'a>(
                    self: &'a IORef<Self>,
                    work_dir: Path<'a>,
                    subpath: Path<'a>,
                ) -> IOResult<'a, IOHandle> {
                    IOResult::new(async move {
                        let (subpath, name) = subpath.split_end();
                        let inode = self.lookup(work_dir, subpath).await?;
                        let created_node = self
                            .create(inode, name, ioapi::driver::CreateRequest::EmptyDirectory)
                            .await?;
                        Ok(handle(self, created_node)?)
                    })
                }

                fn create_file<'a>(
                    self: &'a IORef<Self>,
                    work_dir: Path<'a>,
                    subpath: Path<'a>,
                ) -> IOResult<'a, IOHandle> {
                    IOResult::new(async move {
                        let (subpath, name) = subpath.split_end();
                        let inode = self.lookup(work_dir, subpath).await?;
                        let created_node = self
                            .create(inode, name, ioapi::driver::CreateRequest::EmptyFile)
                            .await?;
                        Ok(handle(self, created_node)?)
                    })
                }
            }
        }
    };
}

pub use __impl_io as impl_io;

pub async fn register_filesystem<F: FileSystem + IOHandler>(name: &str) -> Result<(), IOError> {
    struct RegisteredFS<F: FileSystem>(PhantomData<F>);

    impl<F: FileSystem + IOHandler> IOHandler for RegisteredFS<F> {
        fn open<'a>(self: &'a IORef<Self>, subpath: Path<'a>) -> IOResult<'a, IOHandle> {
            if subpath.is_root() {
                IOResult::new(async {
                    let f = F::create_instance()?;

                    let arc = Arc::<F>::try_new(f)?;
                    Ok(IOHandle::from_arc(arc))
                })
            } else {
                IOResult::err(IOError::NotFound)
            }
        }
    }

    let registerer_handle = unsafe { IOHandle::from_zst::<RegisteredFS<F>>() };

    crate::fs::register(name, registerer_handle).await
}
