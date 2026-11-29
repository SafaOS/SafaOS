#![no_std]
#![no_main]

use libakernel::{ffi::FFIResult, io::IOError, logging};

#[libakernel::export]
extern "C" fn module_main() -> FFIResult<(), IOError> {
    logging::info!("I/O", "Succesful Output <=");
    FFIResult::Ok(())
}
