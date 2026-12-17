#![no_std]
#![no_main]
#![feature(allocator_ext)]
#![feature(arbitrary_self_types)]

mod fs;
mod ramfs;
extern crate alloc;

use ioapi::{
    driver::register_filesystem,
    path::{Drive, Path},
};
use libakernel::{
    io::{IOError, SeekOffset},
    logging, task,
};

use crate::ramfs::RamFS;

async fn main_task() {
    register_filesystem::<RamFS>("ramfs")
        .await
        .expect("Failed to register ramfs");

    ioapi::fs::mount(Drive::new("ram").unwrap(), "ramfs")
        .await
        .expect("Failed to register ram:/ under ramfs");
    let root = ioapi::fs::open(Path::new("ram:/"))
        .await
        .expect("root should be found");
    assert_eq!(
        ioapi::fs::open(Path::new("ram:/test_file")).await,
        Err(IOError::NotFound)
    );

    drop(root);
    let test_file = ioapi::fs::create_file(Path::new("ram:/test_file"))
        .await
        .expect("Create should succeed");
    test_file
        .write_next(b"Hello, World!")
        .await
        .expect("Should manage to write");
    let mut buf = [0u8; 64];

    let amount = test_file
        .read(SeekOffset::Start(0), &mut buf)
        .await
        .expect("Should manage to read");

    assert_eq!(&buf[..amount], b"Hello, World!");
}
#[libakernel::export]
fn module_main() -> Result<(), IOError> {
    logging::info!("I/O", "loaded");
    task::try_spawn(main_task())?;
    Ok(())
}
