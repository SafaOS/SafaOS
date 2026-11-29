use alloc::string::String;
use libkernel::{collections::RBTree, rt::io::IOHandle, sync::Mutex};

pub struct IOManager {
    filesystems: RBTree<String, IOHandle>,
}

static IO_MANAGER: Mutex<IOManager> = Mutex::new(IOManager {
    filesystems: RBTree::new(),
});
