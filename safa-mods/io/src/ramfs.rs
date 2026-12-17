use alloc::{alloc::AllocError, vec::Vec};
use ioapi::{
    driver::{CreateRequest, FileSystem, Inode},
    path::{Name, Path},
};
use libakernel::{
    collections::{InsertVacantError, RBTree},
    io::{IOError, IOHandle, IOResult, SeekOffset},
    sync::RwLock,
    vmm::VMMAlloc,
};

type NameMap = RBTree<Name, Inode, NameMapSlab>;
type ObjMap = RBTree<Inode, RamObject, ObjectMapSlab>;

libakernel::slab::quick_slab!(
    "RamFS->NameMap",
    NameMapSlab,
    NameMap::LAYOUT_OF_NODE,
    INI_NAME_SLAB
);

libakernel::slab::quick_slab!(
    "RamFS->Object",
    ObjectMapSlab,
    ObjMap::LAYOUT_OF_NODE,
    INI_OBJ_SLAB
);

enum RamObject {
    Data(Vec<u8, VMMAlloc>),
    Directory(NameMap),
    Interface(IOHandle),
}

impl RamObject {
    async fn read(&self, off: SeekOffset, buf: &mut [u8]) -> Result<usize, IOError> {
        match self {
            Self::Data(data) => {
                let data_len = data.len();
                let start: usize = off.compute(data_len as u64).try_into()?;
                if start > data_len {
                    return Err(IOError::OutOfBounds);
                }

                let amount = buf.len().min(data_len - start);

                buf[..amount].copy_from_slice(&data[start..start + amount]);

                Ok(amount)
            }
            Self::Directory(_) => Err(IOError::NotAFile),
            Self::Interface(io) => io.read(off, buf).await,
        }
    }

    async fn write(&mut self, off: SeekOffset, buf: &[u8]) -> Result<usize, IOError> {
        match self {
            Self::Data(data) => {
                let data_len = data.len();
                let start: usize = off.compute(data_len as u64).try_into()?;
                if start > data_len {
                    return Err(IOError::OutOfBounds);
                }

                let mut amount = buf.len().min(data_len - start);
                if amount < buf.len() {
                    if data.try_reserve(buf.len()).is_ok() {
                        data.resize(data_len + buf.len() - (data_len - start), 0);
                        amount = buf.len();
                    }
                }

                data[..amount].copy_from_slice(&buf[..amount]);

                Ok(amount)
            }
            Self::Interface(io) => io.write(off, &buf).await,
            Self::Directory(_) => Err(IOError::NotAFile),
        }
    }

    fn get_child(&self, name: &str) -> Result<Inode, IOError> {
        match self {
            Self::Data(_) | Self::Interface(_) => Err(IOError::NotADirectory),
            Self::Directory(d) => d.get(name).copied().ok_or(IOError::NotFound),
        }
    }
}
struct FS {
    inodes: ObjMap,
    root: RamObject,
    next_inode: Inode,
}

impl FS {
    pub const fn new() -> Self {
        Self {
            inodes: RBTree::new_in(ObjectMapSlab),
            root: RamObject::Directory(RBTree::new_in(NameMapSlab)),
            next_inode: 1,
        }
    }

    fn get(&self, node: Inode) -> Result<&RamObject, IOError> {
        if node == 0 {
            Ok(&self.root)
        } else {
            self.inodes.get(&node).ok_or(IOError::NotFound)
        }
    }

    fn get_mut(&mut self, node: Inode) -> Result<&mut RamObject, IOError> {
        if node == 0 {
            Ok(&mut self.root)
        } else {
            self.inodes.get_mut(&node).ok_or(IOError::NotFound)
        }
    }

    fn create(&mut self, parent: Inode, name: Name, kind: CreateRequest) -> Result<Inode, IOError> {
        let inode = self.next_inode;

        let RamObject::Directory(dir) = self.get_mut(parent)? else {
            return Err(IOError::NotADirectory);
        };

        dir.try_insert_vacant(name.clone(), inode)
            .map_err(|e| match e {
                InsertVacantError::AllocError(a) => a.into(),
                InsertVacantError::Entry(_) => IOError::AlreadyUsed,
            })?;

        let object = match kind {
            CreateRequest::EmptyFile => RamObject::Data(Vec::new_in(VMMAlloc::new(&"RamFS->File"))),
            CreateRequest::EmptyDirectory => RamObject::Directory(NameMap::new_in(NameMapSlab)),
            CreateRequest::Interface(io) => RamObject::Interface(io),
        };

        assert!(
            self.inodes
                .try_insert(inode, object)
                .inspect_err(|AllocError| {
                    let RamObject::Directory(dir) = self.get_mut(parent).unwrap() else {
                        unreachable!()
                    };

                    dir.remove(&name);
                })?
                .is_none(),
            "No object should be under that inode"
        );

        self.next_inode += 1;

        Ok(inode)
    }
}

/// A Ram Only filesystem
pub struct RamFS(RwLock<FS>);

impl RamFS {
    #[inline]
    pub const fn new() -> Self {
        Self(RwLock::new(FS::new()))
    }
}

impl FileSystem for RamFS {
    fn create_instance() -> Result<Self, IOError>
    where
        Self: Sized,
    {
        Ok(Self::new())
    }
    fn lookup<'a>(&'a self, work_dir: Path<'a>, subpath: Path<'a>) -> IOResult<'a, Inode> {
        IOResult::new(async move {
            let guard = self.0.read().await;

            let mut current = 0;
            for part in work_dir.parts().chain(subpath.parts()) {
                let obj = guard.get(current)?;
                current = obj.get_child(part)?;
            }

            Ok(current)
        })
    }

    fn create<'a>(
        &'a self,
        node: Inode,
        name: &'a str,
        request: ioapi::driver::CreateRequest,
    ) -> IOResult<'a, Inode> {
        IOResult::new(async move {
            let name = Name::new(name).ok_or(IOError::StringTooLong)?;
            self.0.write().await.create(node, name, request)
        })
    }

    fn read<'a>(
        &'a self,
        offset: SeekOffset,
        inode: Inode,
        buf: &'a mut [u8],
    ) -> IOResult<'a, usize> {
        IOResult::new(async move {
            let guard = self.0.read().await;
            let obj = guard.get(inode)?;
            obj.read(offset, buf).await
        })
    }

    fn write<'a>(&'a self, offset: SeekOffset, inode: Inode, buf: &'a [u8]) -> IOResult<'a, usize> {
        IOResult::new(async move {
            let mut guard = self.0.write().await;
            let obj = guard.get_mut(inode)?;
            obj.write(offset, buf).await
        })
    }
}

ioapi::driver::impl_io!(RamFS);
