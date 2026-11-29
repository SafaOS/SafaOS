use std::{
    fs::{self, File},
    io,
    path::{Path, PathBuf},
    process::Command,
    sync::LazyLock,
};

use thiserror::Error;
use utils::ArchTarget;

use crate::{initrd::RAMDISK_INCLUDE_DIR, symbols::create_symbol_file};

pub static ROOT_REPO_PATH: LazyLock<PathBuf> = LazyLock::new(|| {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("CARGO_MANIFEST_DIR should be set")
        .to_path_buf()
});

// The [path] stuff are necessary for the tests to pass
#[path = "builder/cargo.rs"]
mod cargo;

#[path = "builder/rustc.rs"]
pub mod rustc;

#[path = "builder/initrd.rs"]
pub mod initrd;

#[path = "builder/utils.rs"]
pub mod utils;

#[path = "builder/symbols.rs"]
pub mod symbols;

#[derive(Debug, Error)]
pub enum Error {
    #[error("elf parsing error: {0}")]
    ElfParse(#[from] elf::ParseError),
    #[error("elf object building error: {0}")]
    Object(#[from] object::build::Error),
    #[error("{0}")]
    Io(#[from] io::Error),
}

pub type Result<T> = std::result::Result<T, Error>;

/// Will only remove a directory if it is found
fn remove_dir_all_found<P: AsRef<Path>>(path: P) -> io::Result<()> {
    std::fs::remove_dir_all(path).or_else(|e| {
        if e.kind() == io::ErrorKind::NotFound {
            Ok(())
        } else {
            Err(e)
        }
    })?;
    Ok(())
}
const KERNEL_PATH: &'static str = "safa-core";
const AKERNEL_PATH: &'static str = "safa-acore";
const AMODS_PATH: &'static str = "safa-mods";
/// A bunch of binary crates which built results are included in the ramdisk in `sys:/bin/`
const USERSPACE_CRATES_PATH: &'static str = "safa-userspace";

/// Removes all environment variables that could break the build process
///
/// we don't use environment variables anywhere currently so this is perfectly safe
fn clear_env() {
    for (key, _) in std::env::vars() {
        if key.contains("RUSTUP") {
            unsafe {
                std::env::remove_var(key);
            }
        }
    }
}

/// A builder that builds SafaOS's images
pub struct Builder<'a> {
    root_repo_path: &'a Path,
    build_root_path: PathBuf,
    out_path: PathBuf,
    ramdisk: Vec<(PathBuf, PathBuf)>,
    is_tests: bool,
    verbose: bool,
    trace_syscall: bool,
    arch: ArchTarget,
}

#[macro_export]
macro_rules! log_verbose {
    ($builder:expr, $($args:tt)*) => {
        if $builder.verbose {
            eprintln!("[VERBOSE]: {}", format_args!($($args)*));
        }
    };
}

#[macro_export]
// TODO: make logging more pretty
macro_rules! log {
    ($($args:tt)*) => {
        eprintln!("[LOG]: {}", format_args!($($args)*));
    };
}

/// Returns the path to the userspace crates directory from the given root.
pub fn userspace_crates_path(root_repo_path: &Path) -> PathBuf {
    let userspace_crates_path = root_repo_path.join(USERSPACE_CRATES_PATH);
    userspace_crates_path
}

/// Returns an iterator over the crates in the given path.
pub fn path_crates(path: &Path) -> impl Iterator<Item = PathBuf> {
    let crates_dir = fs::read_dir(path).expect("failed to read the crates-user dir");

    crates_dir
        .filter_map(|i| i.ok())
        .filter(|i| i.file_name().to_str().is_none_or(|n| n != "target"))
        .filter(|i| i.file_type().is_ok_and(|t| t.is_dir()))
        .map(|i| i.path())
}

impl<'a> Builder<'a> {
    /// Constructs a new builder with the default settings
    pub fn create_advanced(root_repo_path: &'a Path, iso_name: &str, arch: ArchTarget) -> Self {
        Self {
            is_tests: false,
            verbose: false,
            trace_syscall: false,
            root_repo_path,
            build_root_path: root_repo_path.join("out/iso_root"),
            out_path: root_repo_path.join(iso_name),
            ramdisk: Vec::new(),
            arch,
        }
    }

    /// Create a SafaOS ISO builder
    /// this functions uses env!("CARGO_MANIFEST_DIR") as the root repo path
    /// and includes the ramdisk-include directory contents in the ramdisk
    pub fn create(iso_name: &str, arch: ArchTarget) -> Self {
        let root_repo_path = &*ROOT_REPO_PATH;

        let ramdisk_include_dir = root_repo_path
            .join(RAMDISK_INCLUDE_DIR)
            .read_dir()
            .expect("failed to open ramdisk include");

        let ramdisk_include = ramdisk_include_dir
            .filter_map(|s| s.ok())
            .map(|entry| (entry.path(), PathBuf::from(entry.file_name())));

        Builder::create_advanced(root_repo_path, iso_name, arch).include_paths(ramdisk_include)
    }

    /// Builds an ISO that has tests either enabled or disabled for running tests.depends onv value
    pub fn set_testing(mut self, value: bool) -> Self {
        self.is_tests = value;
        self
    }

    pub fn set_verbose(mut self, value: bool) -> Self {
        self.verbose = value;
        self
    }

    pub fn set_trace_syscall(mut self, value: bool) -> Self {
        self.trace_syscall = value;
        self
    }

    /// Includes paths to ramdisk
    /// the paths layout are (real file path, relative path in ramdisk)
    pub fn include_paths(mut self, paths: impl Iterator<Item = (PathBuf, PathBuf)>) -> Self {
        self.ramdisk.extend(paths);
        self
    }

    /// Builds all the binary crates in [`USERSPACE_CRATES_PATH`] subdirecotry of self.root_repo_path
    /// returns a Vec of (the built executable path, the path in the ramdisk)
    fn build_userspace(&self) -> Vec<(PathBuf, PathBuf)> {
        // Skip userspace if it is not Buildable on the current arch
        if !self.arch.has_rustc_target() {
            log!(
                "arch {} doesn't currently have a rust target, skipping the userspace...",
                self.arch.as_str()
            );
            return Vec::new();
        }

        let userspace_crates_path = userspace_crates_path(&self.root_repo_path);

        // TODO: unified target dir?
        // unsafe { std::env::set_var("CARGO_TARGET_DIR", userspace_crates_path.join("target")) };
        let crates: Vec<PathBuf> = path_crates(&userspace_crates_path).collect();
        let mut results = Vec::with_capacity(crates.len());
        for cr in crates {
            let binaries = cargo::build_safaos(&cr, self.arch, &["--release", "--workspace"]);
            for (path, name) in binaries {
                results.push((path, format!("bin/{}", name).into()));
            }
        }

        // unsafe {
        //     std::env::remove_var("CARGO_TARGET_DIR");
        // }

        results
    }

    /// Builds and packages the ramdisk tar to the iso root
    fn package_ramdisk(&self, boot_build_path: &Path) -> io::Result<()> {
        let userspace_binaries = self.build_userspace();
        let userspace_binaries = userspace_binaries.iter();

        let ramdisk = self.ramdisk.iter();
        let ramdisk = ramdisk.chain(userspace_binaries);

        fs::create_dir_all(&boot_build_path)?;

        let ramdisk_tar_path = boot_build_path.join("ramdisk.tar");

        log!("copying the ramdisk...");
        let ramdisk_build_path = self.build_root_path.join("ramdisk");
        for (real_path, ramdisk_path) in ramdisk {
            assert!(real_path.exists());
            let ramdisk_path = ramdisk_build_path.join(ramdisk_path);
            log_verbose!(
                self,
                "copying ramdisk: {} => {}",
                real_path.display(),
                ramdisk_path.display()
            );

            fs::create_dir_all(ramdisk_path.parent().unwrap())?;
            utils::recursive_copy(real_path, &ramdisk_path)?;
        }

        log!("building the ramdisk...");
        let ramdisk_tar = File::create(ramdisk_tar_path).expect("failed to create ramdisk.tar");
        // building the ramdisk archive
        let mut ramdisk_builder = tar::Builder::new(ramdisk_tar);
        for entry in ramdisk_build_path.read_dir()? {
            let entry = entry?;

            let name = entry.file_name();
            let name = Path::new(&name);
            let path = &entry.path();
            log_verbose!(self, "building ramdisk: {}", name.display());

            if entry.file_type().is_ok_and(|k| k.is_dir()) {
                ramdisk_builder.append_dir_all(name, path)?;
            } else {
                ramdisk_builder.append_path_with_name(path, name)?;
            }
        }

        ramdisk_builder
            .finish()
            .expect("failed to finish building the ramdisk.tar");
        log!("finished building ramdisk");
        fs::remove_dir_all(ramdisk_build_path).expect("Failed to clean-up ramdisk");
        Ok(())
    }

    /// Builds the kernel to the iso root
    fn package_kernel(
        &self,
        boot_build_path: &Path,
        build_function: impl FnOnce(
            &Path,
            ArchTarget,
            &'static [&'static str],
        ) -> Vec<(PathBuf, String)>,
        kernel_subpath: &str,
        output_kernel_subpath: &str,
    ) -> PathBuf {
        fs::create_dir_all(boot_build_path).expect("failed to create boot build dir");

        let kernel_crate_path = self.root_repo_path.join(kernel_subpath);
        let mut kernel_elf = build_function(
            &kernel_crate_path,
            self.arch,
            if self.trace_syscall {
                &["--features", "trace_syscall"]
            } else {
                &[]
            },
        )
        .into_iter();
        assert_eq!(
            kernel_elf.len(),
            1,
            "failed building the kernel: no kernel elf built or multiple kernel elfs built, repo path: {}",
            kernel_crate_path.display()
        );

        let (kernel_elf, _) = kernel_elf.next().unwrap();

        let kernel_build_path = boot_build_path.join(output_kernel_subpath);

        log_verbose!(
            self,
            "copying kernel: {} => {}",
            kernel_elf.display(),
            kernel_build_path.display()
        );

        fs::copy(kernel_elf, &kernel_build_path)
            .expect("failed to copy the kernel elf to iso build dir");

        kernel_build_path
    }

    /// Builds the safa-acore mods to the iso root
    fn package_mods(
        &self,
        boot_build_path: &Path,
        build_function: impl FnOnce(&Path, ArchTarget) -> Vec<(PathBuf, String)>,
        mods_subpath: &str,
    ) {
        fs::create_dir_all(boot_build_path).expect("failed to create boot build dir");

        let mods_crate_path = self.root_repo_path.join(mods_subpath);
        let mods_elves = build_function(&mods_crate_path, self.arch).into_iter();

        let output_folder = boot_build_path.join("amodules");
        fs::create_dir_all(&output_folder).expect("failed to create output build dir");

        for (mod_elf_path, mod_name) in mods_elves {
            let mut output_path = output_folder.join(mod_name);
            output_path.add_extension("amod");

            log_verbose!(
                self,
                "copying amod: {} => {}",
                mod_elf_path.display(),
                output_path.display()
            );

            fs::copy(mod_elf_path, &output_path)
                .expect("failed to copy the module elf to iso build dir");
        }
    }

    const fn boot_efi_files(&self) -> &'static [&'static str] {
        match self.arch {
            ArchTarget::X86_64 => &["BOOTX64.EFI", "BOOTIA32.EFI"],
            ArchTarget::Arm64 => &["BOOTAA64.EFI"],
        }
    }

    const fn limine_bios_files(&self) -> &'static [&'static str] {
        match self.arch {
            ArchTarget::X86_64 => &[
                "limine-bios.sys",
                "limine-bios-cd.bin",
                "limine-uefi-cd.bin",
            ],
            ArchTarget::Arm64 => &["limine-uefi-cd.bin"],
        }
    }

    /// Builds and copies limine to the iso_root
    fn package_limine(&self, boot_build_path: &Path) -> io::Result<()> {
        log!("building limine...");
        let limine_path = self.root_repo_path.join("limine");
        let limine_build_path = boot_build_path.join("limine");
        let efi_boot_build_path = self.build_root_path.join("EFI/BOOT");

        fs::create_dir_all(&limine_build_path)?;
        fs::create_dir_all(&efi_boot_build_path)?;

        let limine_bios_files = self.limine_bios_files();
        let limine_bios_files = limine_bios_files.iter().map(|f| limine_path.join(f));
        let limine_files = limine_bios_files.chain([self.root_repo_path.join("limine.conf")]);

        for src in limine_files {
            log_verbose!(
                self,
                "building limine cp: {} => {}",
                src.display(),
                limine_build_path.display()
            );
            fs::copy(&src, limine_build_path.join(src.file_name().unwrap()))?;
        }

        for src in self.boot_efi_files() {
            let full_path = limine_path.join(src);
            log_verbose!(
                self,
                "building limine cp: {} => {}",
                full_path.display(),
                efi_boot_build_path.display()
            );

            fs::copy(full_path, efi_boot_build_path.join(src))?;
        }

        log!("successfully built limine");
        Ok(())
    }

    fn package_final_iso(self) -> PathBuf {
        log!("packaging iso");
        let mut cmd = Command::new("xorriso");
        cmd.arg("-as").arg("mkisofs").arg("-R").arg("-r").arg("-J");
        // add bios options to limine
        if self.arch == ArchTarget::X86_64 {
            cmd.arg("-b")
                .arg("boot/limine/limine-bios-cd.bin")
                .arg("-no-emul-boot")
                .arg("-boot-load-size")
                .arg("4")
                .arg("-boot-info-table");
        }

        cmd.arg("-hfsplus").arg("-apm-block-size").arg("2048");

        let status = cmd
            .arg("--efi-boot")
            .arg("boot/limine/limine-uefi-cd.bin")
            .arg("-efi-boot-part")
            .arg("--efi-boot-image")
            .arg("--protective-msdos-label")
            .arg(self.build_root_path)
            .arg("-o")
            .arg(&self.out_path)
            .spawn()
            .expect("failed to spawn xorriso")
            .wait()
            .expect("failed to wait for xorriso");
        if !status.success() {
            panic!("failed to build iso {}", status);
        }
        log!("ISO built successfully");

        self.out_path
    }

    /// Builds the iso, returning the path to the iso file.
    pub fn build(self) -> Result<PathBuf> {
        clear_env();
        remove_dir_all_found(&self.build_root_path)?;
        // the iso is structured like this:
        // /boot/kernel: the kernel elf
        // /boot/ramdisk.tar: the ramdisk
        // /boot/limine/: limine binaries and conf
        // /EFI/BOOT: efi boot files
        let boot_build_path = self.build_root_path.join("boot");

        let freestanding_build_function = if self.is_tests {
            cargo::build_tests_freestanding
        } else {
            cargo::build_freestanding
        };

        // the kernel
        self.package_kernel(
            &boot_build_path,
            freestanding_build_function,
            KERNEL_PATH,
            "kernel",
        );
        // New WIP kernel
        let akernel_path = self.package_kernel(
            &boot_build_path,
            freestanding_build_function,
            AKERNEL_PATH,
            "akernel",
        );

        create_symbol_file(&akernel_path, boot_build_path.join("akernel.sym"))?;

        self.package_mods(
            &boot_build_path,
            |p, a| cargo::build_amod(p, a, &["--release"]),
            AMODS_PATH,
        );

        // the ramdisk
        self.package_ramdisk(&boot_build_path)?;
        // the bootloader
        self.package_limine(&boot_build_path)?;

        Ok(self.package_final_iso())
    }
}
