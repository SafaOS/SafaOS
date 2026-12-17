use alloc::string::String;
use ioapi::path::{Drive, Path};
use libakernel::{
    collections::RBTree,
    future::DynResult,
    io::{IOError, IOHandle, IOResult},
    logging,
    sync::RwLock,
};

static FILE_SYSTEMS: RwLock<RBTree<String, IOHandle>> = RwLock::new(RBTree::new());
static MOUNTPOINTS: RwLock<RBTree<Drive, IOHandle>> = RwLock::new(RBTree::new());

#[libakernel::export("io::fs::register")]
/// Registers a given filesystem under [`fs_name`] given an I/O implementation.
pub fn register<'a>(fs_name: &'a str, handle: IOHandle) -> IOResult<'a, ()> {
    DynResult::new(async move {
        logging::info!("I/O", "Registering file system: {fs_name}");

        let mut file_systems = FILE_SYSTEMS.write().await;
        if !file_systems.contains_key(fs_name) {
            let mut name = String::new();
            name.try_reserve(fs_name.len())
                .map_err(|_| IOError::OutOfMemory)?;
            name.push_str(fs_name);

            file_systems.try_insert(name, handle)?;
        } else {
            return Err(IOError::AlreadyUsed);
        }
        Ok(())
    })
}

#[libakernel::export("io::fs::mount")]
/// Mounts a given filesystem named `fs` under `drive`.
pub fn mount<'a>(drive: Drive, fs: &'a str) -> IOResult<'a, ()> {
    DynResult::new(async move {
        logging::info!("I/O", "Mounting '{}:/' as {fs}", drive.as_str());

        let mut mounted = MOUNTPOINTS.write().await;
        if mounted.get(&drive).is_some() {
            return Err(IOError::AlreadyUsed);
        }

        let file_systems = FILE_SYSTEMS.read().await;
        let fs = file_systems.get(fs).ok_or(IOError::UnknownLabel)?;
        let root = fs.open(Path::ROOT).await?;
        mounted.try_insert(drive, root)?;
        Ok(())
    })
}

#[libakernel::export("io::fs::open")]
/// Opens a given path to a file, returning the file as a resource.
pub fn open<'a>(path: Path<'a>) -> IOResult<'a, IOHandle> {
    IOResult::new(async move {
        // TODO: work dir
        let (drive, rest) = path.split_drive().ok_or(IOError::InvalidPath)?;
        let drive = Drive::new(drive).ok_or(IOError::NotFound)?;

        let mountpoints = MOUNTPOINTS.read().await;
        let fs = mountpoints.get(&drive).ok_or(IOError::NotFound)?;

        fs.open(rest).await
    })
}

#[libakernel::export("io::fs::create_file")]
/// Creates a given path to an empty plain file, returning the file as a resource.
pub fn create_file<'a>(path: Path<'a>) -> IOResult<'a, IOHandle> {
    IOResult::new(async move {
        // TODO: work dir
        let (drive, rest) = path.split_drive().ok_or(IOError::InvalidPath)?;
        let drive = Drive::new(drive).ok_or(IOError::NotFound)?;

        let mountpoints = MOUNTPOINTS.read().await;
        let fs = mountpoints.get(&drive).ok_or(IOError::NotFound)?;

        fs.create_file(Path::EMPTY, rest).await
    })
}

#[libakernel::export("io::fs::create_directory")]
/// Creates a given path to an empty plain directory, returning the directory as a resource.
pub fn create_directory<'a>(path: Path<'a>) -> IOResult<'a, IOHandle> {
    IOResult::new(async move {
        // TODO: work dir
        let (drive, rest) = path.split_drive().ok_or(IOError::InvalidPath)?;
        let drive = Drive::new(drive).ok_or(IOError::NotFound)?;

        let mountpoints = MOUNTPOINTS.read().await;
        let fs = mountpoints.get(&drive).ok_or(IOError::NotFound)?;

        fs.create_directory(Path::EMPTY, rest).await
    })
}
