#![no_std]
#![feature(allocator_ext)]
#![feature(const_trait_impl)]
#![feature(const_ops)]
#![feature(try_trait_v2)]
#![feature(sync_unsafe_cell)]
#![feature(core_io)]
#![feature(arbitrary_self_types)]
#![cfg_attr(not(test), feature(linkage))]

extern crate alloc;
pub mod bootloader;
pub mod collections;
pub mod ffi;
pub mod future;
pub mod io;
#[cfg(not(test))]
pub mod kalloc;
pub mod logging;
pub mod misc;
#[cfg(not(test))]
pub mod modules;
#[cfg(not(test))]
pub mod oninit;
pub mod paging;
#[cfg(not(any(test, loom)))]
pub mod panic;
pub mod path;
pub mod percpu;
pub mod pmm;
pub mod rt;
#[cfg(not(loom))]
pub mod slab;
pub mod sync;
pub mod task;
pub mod time;
pub mod vmm;

pub use macros::export;
pub use macros::import;
