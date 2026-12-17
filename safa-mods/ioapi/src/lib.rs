#![no_std]
#![no_main]
#![feature(arbitrary_self_types)]
#![feature(allocator_ext)]

pub mod driver;
pub mod path;

pub mod fs {
    use libakernel::{
        io::{IOHandle, IOResult},
        path::Path,
    };

    use crate::path::Drive;

    #[libakernel::import("io::fs::register")]
    /// Registers a given filesystem under [`fs_name`] given an I/O implementation.
    pub fn register<'a>(fs_name: &'a str, handle: IOHandle) -> IOResult<'a, ()>;

    #[libakernel::import("io::fs::mount")]
    /// Mounts a given filesystem named `fs` under `drive`.
    pub fn mount<'a>(drive: Drive, fs: &'a str) -> IOResult<'a, ()>;

    #[libakernel::import("io::fs::open")]
    /// Opens a given path to a file, returning the file as a resource.
    pub fn open<'a>(path: Path<'a>) -> IOResult<'a, IOHandle>;

    #[libakernel::import("io::fs::create_file")]
    /// Creates a given path to an empty plain file, returning the file as a resource.
    pub fn create_file<'a>(path: Path<'a>) -> IOResult<'a, IOHandle>;

    #[libakernel::import("io::fs::create_directory")]
    /// Creates a given path to an empty plain directory, returning the directory as a resource.
    pub fn create_directory<'a>(path: Path<'a>) -> IOResult<'a, IOHandle>;
}
