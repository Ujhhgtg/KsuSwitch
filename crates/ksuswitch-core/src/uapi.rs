//! KernelSU UAPI bindings (upstream tiann/KernelSU + BakaSU / FinaSU extensions).

use anyhow::{Context, Result, bail};
use std::ffi::{CStr, CString};
use std::fs;
use std::io;
use std::mem::size_of;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};

pub const KSU_INSTALL_MAGIC1: u32 = 0xDEAD_BEEF;
pub const KSU_INSTALL_MAGIC2: u32 = 0xCAFE_BABE;

pub const PER_USER_RANGE: u32 = 100_000;
pub const FIRST_APPLICATION_UID: u32 = 10_000;
pub const LAST_APPLICATION_UID: u32 = 19_999;
pub const KSU_INVALID_APPID: u32 = u32::MAX;

pub const KSU_GET_INFO_FLAG_LKM: u32 = 1 << 0;
pub const KSU_GET_INFO_FLAG_MANAGER: u32 = 1 << 1;
pub const KSU_GET_INFO_FLAG_LATE_LOAD: u32 = 1 << 2;
pub const KSU_GET_INFO_FLAG_PR_BUILD: u32 = 1 << 3;
pub const KSU_GET_INFO_FLAG_BUNDLED: u32 = 1 << 4;
pub const KSU_GET_INFO_FLAG_PREINIT: u32 = 1 << 5;

pub const KSU_MARK_GET: u32 = 1;
pub const KSU_MARK_MARK: u32 = 2;
pub const KSU_MARK_UNMARK: u32 = 3;
pub const KSU_MARK_REFRESH: u32 = 4;

pub const DYNAMIC_MANAGER_OP_SET: u8 = 0;
pub const DYNAMIC_MANAGER_OP_GET: u8 = 1;
pub const DYNAMIC_MANAGER_OP_WIPE: u8 = 2;
pub const DYNAMIC_MANAGER_OP_SET_SYNCHRONOUS: u8 = 3;

const IOC_WRITE: u32 = 1;
const IOC_READ: u32 = 2;

pub const fn ioc(dir: u32, ty: u8, nr: u8, size: usize) -> u32 {
    (dir << 30) | ((size as u32) << 16) | ((ty as u32) << 8) | (nr as u32)
}

pub const KSU_IOCTL_GET_INFO: u32 = ioc(IOC_READ, b'K', 2, size_of::<KsuGetInfoCmd>());
pub const KSU_IOCTL_GET_INFO_LEGACY: u32 = ioc(IOC_READ, b'K', 2, 0);
pub const KSU_IOCTL_CHECK_SAFEMODE: u32 = ioc(IOC_READ, b'K', 5, 0);
pub const KSU_IOCTL_GET_MANAGER_APPID: u32 = ioc(IOC_READ, b'K', 10, 0);
pub const KSU_IOCTL_MANAGE_MARK: u32 = ioc(IOC_READ | IOC_WRITE, b'K', 16, 0);
pub const KSU_IOCTL_LOOKUP_SYMBOLS: u32 =
    ioc(IOC_WRITE, b'K', 22, size_of::<KsuLookupSymbolsCmd>());

// Downstream / fork ioctls (BakaSU / SukiSU / FinaSU)
pub const KSU_IOCTL_GET_FULL_VERSION: u32 = ioc(IOC_READ, b'K', 100, 0);
pub const KSU_IOCTL_HOOK_TYPE: u32 = ioc(IOC_READ, b'K', 101, 0);
pub const KSU_IOCTL_DYNAMIC_MANAGER: u32 = ioc(IOC_READ | IOC_WRITE, b'K', 103, 0);
pub const KSU_IOCTL_GET_MANAGERS: u32 = ioc(IOC_READ | IOC_WRITE, b'K', 105, 0);
pub const KSU_IOCTL_FINA_GET_DYNAMIC_MANAGERS: u32 = ioc(
    IOC_READ | IOC_WRITE,
    b'K',
    23,
    size_of::<KsuFinaGetDynamicManagersCmd>(),
);

#[repr(C)]
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct KsuGetInfoCmd {
    pub version: u32,
    pub flags: u32,
    pub features: u32,
    pub uapi_version: u32,
}

#[repr(C)]
#[derive(Debug, Default, Clone, Copy)]
pub struct KsuGetManagerAppidCmd {
    pub appid: u32,
}

#[repr(C)]
#[derive(Debug, Default, Clone, Copy)]
pub struct KsuManageMarkCmd {
    pub operation: u32,
    pub pid: i32,
    pub result: u32,
}

#[repr(C)]
#[derive(Debug, Default, Clone, Copy)]
pub struct KsuLookupSymbolsCmd {
    pub names: u64,
    pub addrs: u64,
    pub count: u32,
    pub flags: u32,
}

#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct KsuFullVersionCmd {
    pub version_full: [u8; 255],
}

impl Default for KsuFullVersionCmd {
    fn default() -> Self {
        Self {
            version_full: [0; 255],
        }
    }
}

#[repr(C)]
#[derive(Debug, Default, Clone, Copy)]
pub struct KsuHookTypeCmd {
    pub hook_type: [u8; 32],
}

/// BakaSU `struct ksu_dynamic_manager_cmd` (natural C alignment = 72 bytes).
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KsuDynamicManagerCmd {
    pub operation: u8,
    pub size: u32,
    pub hash: [u8; 64],
}

impl Default for KsuDynamicManagerCmd {
    fn default() -> Self {
        Self {
            operation: 0,
            size: 0,
            hash: [0; 64],
        }
    }
}

impl KsuDynamicManagerCmd {
    pub fn hash_str(&self) -> Option<&str> {
        let len = self
            .hash
            .iter()
            .position(|&b| b == 0)
            .unwrap_or(self.hash.len());
        if len == 0 {
            return None;
        }
        std::str::from_utf8(&self.hash[..len]).ok()
    }

    pub fn set_hash_hex(&mut self, hex: &str) -> Result<()> {
        let bytes = hex.as_bytes();
        anyhow::ensure!(
            bytes.len() == 64 && bytes.iter().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')),
            "dynamic_manager hash must be 64 lowercase hex chars"
        );
        self.hash.copy_from_slice(bytes);
        Ok(())
    }
}

#[repr(C)]
#[derive(Debug, Default, Clone, Copy)]
pub struct KsuFinaGetDynamicManagersCmd {
    pub count: u32,
    pub total_count: u32,
    pub apps: u64,
}

pub const fn is_ordinary_app_uid(uid: u32) -> bool {
    let appid = uid % PER_USER_RANGE;
    appid >= FIRST_APPLICATION_UID && appid <= LAST_APPLICATION_UID
}

pub fn read_cstr(buf: &[u8]) -> Option<String> {
    let text = CStr::from_bytes_until_nul(buf)
        .ok()
        .and_then(|c| c.to_str().ok())
        .or_else(|| std::str::from_utf8(buf).ok())?
        .trim_end_matches('\0')
        .trim();
    (!text.is_empty()).then(|| text.to_owned())
}

const DRIVER_FD_NAME: &str = "anon_inode:[ksu_driver]";

fn scan_driver_fd() -> io::Result<Option<RawFd>> {
    for entry in fs::read_dir("/proc/self/fd")?.flatten() {
        let Ok(fd_num) = entry.file_name().to_string_lossy().parse::<i32>() else {
            continue;
        };
        let link_path = format!("/proc/self/fd/{fd_num}");
        if let Ok(target) = fs::read_link(&link_path)
            && target.to_string_lossy() == DRIVER_FD_NAME
        {
            return Ok(Some(fd_num));
        }
    }
    Ok(None)
}

#[cfg(target_os = "android")]
fn request_driver_fd_via_reboot() -> Result<OwnedFd> {
    let mut fd: libc::c_int = -1;
    // SAFETY: SYS_reboot with KSU magic installs a new CLOEXEC fd into `fd`.
    unsafe {
        libc::syscall(
            libc::SYS_reboot,
            KSU_INSTALL_MAGIC1 as libc::c_ulong,
            KSU_INSTALL_MAGIC2 as libc::c_ulong,
            0 as libc::c_ulong,
            &mut fd as *mut libc::c_int,
        );
    }
    if fd < 0 {
        bail!("driver_unavailable");
    }
    // SAFETY: kernel installed a fresh owned fd.
    Ok(unsafe { OwnedFd::from_raw_fd(fd) })
}

#[cfg(not(target_os = "android"))]
fn request_driver_fd_via_reboot() -> Result<OwnedFd> {
    bail!("driver_unavailable")
}

pub struct KsuDriver {
    fd: OwnedFd,
}

impl KsuDriver {
    pub fn open() -> Result<Self> {
        if let Ok(Some(existing)) = scan_driver_fd() {
            let dup = unsafe { libc::fcntl(existing, libc::F_DUPFD_CLOEXEC, 0) };
            if dup >= 0 {
                return Ok(Self {
                    fd: unsafe { OwnedFd::from_raw_fd(dup) },
                });
            }
        }
        Ok(Self {
            fd: request_driver_fd_via_reboot()?,
        })
    }

    fn ioctl_raw<T>(&self, cmd: u32, arg: *mut T) -> io::Result<i32> {
        #[cfg(target_env = "musl")]
        let req = cmd as libc::c_int;
        #[cfg(not(target_env = "musl"))]
        let req = cmd as libc::c_ulong;
        let ret = unsafe { libc::ioctl(self.fd.as_raw_fd(), req as _, arg) };
        if ret < 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(ret)
        }
    }

    pub fn get_info(&self) -> Result<(KsuGetInfoCmd, bool)> {
        let mut cmd = KsuGetInfoCmd::default();
        if self.ioctl_raw(KSU_IOCTL_GET_INFO, &mut cmd).is_ok() {
            return Ok((cmd, true));
        }
        self.ioctl_raw(KSU_IOCTL_GET_INFO_LEGACY, &mut cmd)
            .context("KSU_IOCTL_GET_INFO_LEGACY")?;
        cmd.uapi_version = 0;
        Ok((cmd, false))
    }

    pub fn is_safe_mode(&self) -> Result<bool> {
        let mut in_safe_mode = 0u8;
        self.ioctl_raw(KSU_IOCTL_CHECK_SAFEMODE, &mut in_safe_mode)
            .context("KSU_IOCTL_CHECK_SAFEMODE")?;
        Ok(in_safe_mode != 0)
    }

    pub fn get_manager_appid(&self) -> Result<u32> {
        let mut cmd = KsuGetManagerAppidCmd {
            appid: KSU_INVALID_APPID,
        };
        self.ioctl_raw(KSU_IOCTL_GET_MANAGER_APPID, &mut cmd)
            .context("KSU_IOCTL_GET_MANAGER_APPID")?;
        Ok(cmd.appid)
    }

    pub fn get_full_version(&self) -> Option<String> {
        let mut cmd = KsuFullVersionCmd::default();
        self.ioctl_raw(KSU_IOCTL_GET_FULL_VERSION, &mut cmd).ok()?;
        read_cstr(&cmd.version_full)
    }

    pub fn get_hook_type(&self) -> Option<String> {
        let mut cmd = KsuHookTypeCmd::default();
        self.ioctl_raw(KSU_IOCTL_HOOK_TYPE, &mut cmd).ok()?;
        read_cstr(&cmd.hook_type)
    }

    pub fn lookup_symbol(&self, name: &str) -> Result<Option<u64>> {
        let c_name = CString::new(name)?;
        let ptr = c_name.as_ptr() as u64;
        let mut addr: u64 = 0;
        let mut cmd = KsuLookupSymbolsCmd {
            names: (&ptr as *const u64) as u64,
            addrs: (&mut addr as *mut u64) as u64,
            count: 1,
            flags: 0,
        };
        self.ioctl_raw(KSU_IOCTL_LOOKUP_SYMBOLS, &mut cmd)
            .context("KSU_IOCTL_LOOKUP_SYMBOLS")?;
        Ok((addr != 0).then_some(addr))
    }

    pub fn refresh_mark(&self) -> io::Result<()> {
        let mut cmd = KsuManageMarkCmd {
            operation: KSU_MARK_REFRESH,
            pid: 0,
            result: 0,
        };
        self.ioctl_raw(KSU_IOCTL_MANAGE_MARK, &mut cmd).map(|_| ())
    }

    pub fn dynamic_manager_get(&self) -> io::Result<KsuDynamicManagerCmd> {
        let mut cmd = KsuDynamicManagerCmd {
            operation: DYNAMIC_MANAGER_OP_GET,
            ..Default::default()
        };
        self.ioctl_raw(KSU_IOCTL_DYNAMIC_MANAGER, &mut cmd)?;
        Ok(cmd)
    }

    pub fn dynamic_manager_set(&self, size: u32, hash_hex: &str, sync: bool) -> Result<()> {
        let mut cmd = KsuDynamicManagerCmd {
            operation: if sync {
                DYNAMIC_MANAGER_OP_SET_SYNCHRONOUS
            } else {
                DYNAMIC_MANAGER_OP_SET
            },
            size,
            hash: [0; 64],
        };
        cmd.set_hash_hex(hash_hex)?;
        self.ioctl_raw(KSU_IOCTL_DYNAMIC_MANAGER, &mut cmd)
            .context("KSU_IOCTL_DYNAMIC_MANAGER(SET)")?;
        Ok(())
    }

    pub fn dynamic_manager_wipe(&self) -> Result<()> {
        let mut cmd = KsuDynamicManagerCmd {
            operation: DYNAMIC_MANAGER_OP_WIPE,
            ..Default::default()
        };
        self.ioctl_raw(KSU_IOCTL_DYNAMIC_MANAGER, &mut cmd)
            .context("KSU_IOCTL_DYNAMIC_MANAGER(WIPE)")?;
        Ok(())
    }

    pub fn has_finasu_dynamic_manager(&self) -> bool {
        let mut cmd = KsuFinaGetDynamicManagersCmd {
            count: 0,
            total_count: 0,
            apps: 0,
        };
        self.ioctl_raw(KSU_IOCTL_FINA_GET_DYNAMIC_MANAGERS, &mut cmd)
            .is_ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::mem::{align_of, offset_of};

    #[test]
    fn structs_and_ioctls_match_kernel_abi() {
        assert_eq!(size_of::<KsuGetInfoCmd>(), 16);
        assert_eq!(size_of::<KsuLookupSymbolsCmd>(), 24);
        assert_eq!(size_of::<KsuDynamicManagerCmd>(), 72);
        assert_eq!(align_of::<KsuDynamicManagerCmd>(), 4);
        assert_eq!(offset_of!(KsuDynamicManagerCmd, operation), 0);
        assert_eq!(offset_of!(KsuDynamicManagerCmd, size), 4);
        assert_eq!(offset_of!(KsuDynamicManagerCmd, hash), 8);
        assert_eq!(size_of::<KsuFinaGetDynamicManagersCmd>(), 16);

        assert_eq!(KSU_IOCTL_GET_INFO, 0x8010_4b02);
        assert_eq!(KSU_IOCTL_GET_INFO_LEGACY, 0x8000_4b02);
        assert_eq!(KSU_IOCTL_CHECK_SAFEMODE, 0x8000_4b05);
        assert_eq!(KSU_IOCTL_GET_MANAGER_APPID, 0x8000_4b0a);
        assert_eq!(KSU_IOCTL_MANAGE_MARK, 0xc000_4b10);
        assert_eq!(KSU_IOCTL_LOOKUP_SYMBOLS, 0x4018_4b16);
        assert_eq!(KSU_IOCTL_GET_FULL_VERSION, 0x8000_4b64);
        assert_eq!(KSU_IOCTL_HOOK_TYPE, 0x8000_4b65);
        assert_eq!(KSU_IOCTL_DYNAMIC_MANAGER, 0xc000_4b67);
        assert_eq!(KSU_IOCTL_GET_MANAGERS, 0xc000_4b69);
    }

    #[test]
    fn dynamic_manager_hash_validation() {
        let mut cmd = KsuDynamicManagerCmd::default();
        let valid = "a".repeat(64);
        cmd.set_hash_hex(&valid).unwrap();
        assert_eq!(cmd.hash_str(), Some(valid.as_str()));
        assert!(cmd.set_hash_hex(&"A".repeat(64)).is_err());
        assert!(cmd.set_hash_hex("short").is_err());
    }
}
