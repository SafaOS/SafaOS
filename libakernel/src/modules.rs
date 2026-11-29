use crate::{ffi::FFIResult, io::IOError, oninit};

unsafe extern "C" {
    #[linkage = "extern_weak"]
    static module_main: Option<extern "C" fn() -> FFIResult<(), IOError>>;
}

use crate as libakernel;
#[crate::export]
extern "C" fn _module_start() -> FFIResult<(), IOError> {
    unsafe {
        // TODO: Allow init routines to return a result?.
        oninit::init()
    };

    if let Some(main) = unsafe { module_main } {
        main()
    } else {
        FFIResult::Ok(())
    }
}
