//! Unified SwitchBackend abstraction and all four backend implementations:
//! 1. ProcProfileBackend    (/proc/kernelsu_manager)
//! 2. DynamicManagerBackend (BakaSU KSU_IOCTL_DYNAMIC_MANAGER)
//! 3. DebugParamBackend     (/sys/module/kernelsu/parameters/ksu_debug_manager_appid)
//! 4. CompanionLkmBackend   (ko/ksu_mgr_switch-<kmi>.ko + sysfs control plane)

use anyhow::{Context, Result, bail, ensure};
use ksuswitch_core::{
    apk::VerifiedApk,
    compat::{BackendId, LkmMode},
    kmi,
    packages::InstalledApp,
    profile::{PrimaryProfile, parse_profile},
    uapi::{KSU_INVALID_APPID, KsuDriver, is_ordinary_app_uid},
};
use serde::{Deserialize, Serialize};
#[cfg(target_os = "android")]
use std::{
    ffi::CString,
    fs::OpenOptions,
    io::{Read, Seek, SeekFrom},
    os::unix::fs::OpenOptionsExt,
};
use std::{
    fs::{self, File},
    io::{self, BufRead, BufReader, Write},
    path::{Path, PathBuf},
    process::Command,
};

pub const PROC_PROFILE_PATH: &str = "/proc/kernelsu_manager";
pub const DEBUG_PARAM_PATH: &str = "/sys/module/kernelsu/parameters/ksu_debug_manager_appid";
pub const KSUD_PATH: &str = "/data/adb/ksud";
pub const LKM_SYSFS_DIR: &str = "/sys/module/ksu_mgr_switch/parameters";
pub const LKM_NAME: &str = "ksu_mgr_switch";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DmOwned {
    pub size: u32,
    pub hash: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct LkmStatus {
    pub loaded: bool,
    pub uid: u32,
    pub mode: Option<LkmMode>,
    pub reg: bool,
    pub unreg: bool,
    pub set_appid: bool,
    pub rp: bool,
    pub mark: bool,
    pub track: bool,
    pub restore_count: i32,
    pub lock_on_rescan: bool,
    pub matched_ko: Option<String>,
    pub matched_kmi: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ProbeState {
    Ready,
    Conflict,
    Unsupported,
    Error,
}

#[derive(Debug, Clone, Serialize)]
pub struct BackendProbe {
    pub id: BackendId,
    pub state: ProbeState,
    pub reason: &'static str,
    pub supports_multi_user: bool,
    pub persists_across_rescan: bool,
    pub detail: Option<String>,
}

#[derive(Debug, Clone)]
pub struct ApplyTarget<'a> {
    pub app: &'a InstalledApp,
    pub apk: &'a VerifiedApk,
}

#[derive(Debug, Clone, Default)]
pub struct RestoreOutcome {
    pub cleared: bool,
    pub lkm_unloaded: Option<bool>,
}

pub fn ko_search_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Ok(exe) = std::env::current_exe()
        && let Some(bin_dir) = exe.parent()
        && let Some(mod_dir) = bin_dir.parent()
    {
        dirs.push(mod_dir.join("ko"));
    }
    let default_dir = PathBuf::from("/data/adb/modules/ksuswitch/ko");
    if !dirs.contains(&default_dir) {
        dirs.push(default_dir);
    }
    dirs
}

pub fn find_ko_for_release(release: &str) -> Option<(PathBuf, String)> {
    for dir in ko_search_dirs() {
        if let Some(found) = kmi::find_matching_ko(&dir, release) {
            return Some(found);
        }
    }
    None
}

pub fn parse_lkm_status_line(line: &str) -> Option<LkmStatus> {
    let mut uid = 0u32;
    let mut mode = None;
    let mut reg = false;
    let mut unreg = false;
    let mut set_appid = false;
    let mut rp = false;
    let mut mark = false;
    let mut track = false;
    let mut seen_mode = false;

    for token in line.split_whitespace() {
        let Some((k, v)) = token.split_once('=') else {
            continue;
        };
        match k {
            "uid" => uid = v.parse().ok()?,
            "mode" => {
                seen_mode = true;
                mode = match v {
                    "multi_sig" => Some(LkmMode::MultiSig),
                    "single_appid" => Some(LkmMode::SingleAppId),
                    _ => None,
                };
            }
            "reg" => reg = v == "1",
            "unreg" => unreg = v == "1",
            "set_appid" => set_appid = v == "1",
            "rp" => rp = v == "1",
            "mark" => mark = v == "1",
            "track" => track = v == "1",
            _ => {}
        }
    }

    if !seen_mode {
        return None;
    }

    Some(LkmStatus {
        loaded: true,
        uid,
        mode,
        reg,
        unreg,
        set_appid,
        rp,
        mark,
        track,
        restore_count: 0,
        lock_on_rescan: true,
        matched_ko: None,
        matched_kmi: None,
    })
}

pub fn read_lkm_status(release: &str) -> Option<LkmStatus> {
    let status_path = Path::new(LKM_SYSFS_DIR).join("status");
    let matched = find_ko_for_release(release);
    let (matched_ko, matched_kmi) = match matched {
        Some((p, k)) => (Some(p.to_string_lossy().into_owned()), Some(k)),
        None => (None, None),
    };

    let Ok(raw) = fs::read_to_string(&status_path) else {
        return matched_ko.map(|ko| LkmStatus {
            loaded: false,
            uid: 0,
            mode: None,
            reg: false,
            unreg: false,
            set_appid: false,
            rp: false,
            mark: false,
            track: false,
            restore_count: 0,
            lock_on_rescan: true,
            matched_ko: Some(ko),
            matched_kmi,
        });
    };

    let mut parsed = parse_lkm_status_line(&raw)?;
    parsed.restore_count = fs::read_to_string(Path::new(LKM_SYSFS_DIR).join("restore_count"))
        .ok()
        .and_then(|s| s.trim().parse().ok())
        .unwrap_or(0);
    parsed.lock_on_rescan = fs::read_to_string(Path::new(LKM_SYSFS_DIR).join("lock_on_rescan"))
        .ok()
        .map(|s| s.trim() == "1")
        .unwrap_or(true);
    parsed.matched_ko = matched_ko;
    parsed.matched_kmi = matched_kmi;
    Some(parsed)
}

pub fn set_lkm_lock_on_rescan(enabled: bool) -> Result<()> {
    let path = Path::new(LKM_SYSFS_DIR).join("lock_on_rescan");
    ensure!(path.is_file(), "lkm_absent");
    fs::write(&path, if enabled { "1\n" } else { "0\n" }).context("write lock_on_rescan")?;
    Ok(())
}

/// RAII guard that restores `/proc/sys/kernel/kptr_restrict` on drop.
struct KptrRestrictGuard {
    original: Option<String>,
}

impl KptrRestrictGuard {
    fn relax() -> Self {
        const PATH: &str = "/proc/sys/kernel/kptr_restrict";
        let Ok(orig) = fs::read_to_string(PATH) else {
            return Self { original: None };
        };
        let trimmed = orig.trim().to_owned();
        if trimmed == "0" {
            return Self { original: None };
        }
        if fs::write(PATH, "0\n").is_ok() {
            Self {
                original: Some(trimmed),
            }
        } else {
            Self { original: None }
        }
    }
}

impl Drop for KptrRestrictGuard {
    fn drop(&mut self) {
        if let Some(orig) = &self.original {
            let _ = fs::write("/proc/sys/kernel/kptr_restrict", format!("{orig}\n"));
        }
    }
}

fn lookup_kallsyms_proc(symbol: &str) -> Option<u64> {
    let _guard = KptrRestrictGuard::relax();
    let file = File::open("/proc/kallsyms").ok()?;
    let reader = BufReader::new(file);
    for line in reader.lines().map_while(Result::ok) {
        let mut parts = line.split_whitespace();
        let (Some(addr_str), Some(_kind), Some(name)) = (parts.next(), parts.next(), parts.next())
        else {
            continue;
        };
        if name == symbol {
            let addr = u64::from_str_radix(addr_str, 16).ok()?;
            if addr != 0 {
                return Some(addr);
            }
        }
    }
    None
}

fn resolve_kallsyms_lookup_name_addr(driver: Option<&KsuDriver>) -> u64 {
    if let Some(drv) = driver
        && let Ok(Some(addr)) = drv.lookup_symbol("kallsyms_lookup_name")
        && addr != 0
    {
        return addr;
    }
    if let Some(addr) = lookup_kallsyms_proc("kallsyms_lookup_name") {
        return addr;
    }
    // 0 tells ksu_mgr_switch.ko to use its built-in kprobe bootstrap fallback.
    0
}

#[cfg(target_os = "android")]
fn open_kmsg_at_end() -> Option<File> {
    for path in ["/dev/kmsg", "/kmsg"] {
        if let Ok(mut file) = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(path)
            && file.seek(SeekFrom::End(0)).is_ok()
        {
            return Some(file);
        }
    }
    None
}

#[cfg(target_os = "android")]
fn read_new_kmsg(file: &mut File) -> String {
    let mut output = Vec::new();
    let mut record = [0u8; 8192];
    loop {
        match file.read(&mut record) {
            Ok(0) => break,
            Ok(n) => {
                output.extend_from_slice(&record[..n]);
                output.push(b'\n');
            }
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
            Err(_) => break,
        }
    }
    String::from_utf8_lossy(&output).into_owned()
}

#[cfg(target_os = "android")]
fn init_module_bytes(image: &[u8], params: &str) -> io::Result<()> {
    let c_params = CString::new(params).map_err(|_| io::Error::from_raw_os_error(libc::EINVAL))?;
    // SAFETY: SYS_init_module takes (module_image, len, param_values).
    let ret = unsafe {
        libc::syscall(
            libc::SYS_init_module,
            image.as_ptr(),
            image.len(),
            c_params.as_ptr(),
        )
    };
    if ret < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

#[cfg(target_os = "android")]
fn load_module_with_vermagic_retry(path: &Path, params: &str) -> Result<()> {
    let mut buffer = fs::read(path).context("read companion .ko")?;
    let mut kmsg = open_kmsg_at_end();

    match init_module_bytes(&buffer, params) {
        Ok(()) => Ok(()),
        Err(e) if e.raw_os_error() == Some(libc::EEXIST) => Ok(()),
        Err(first_err) => {
            if let Some(ref mut kmsg_file) = kmsg {
                let logs = read_new_kmsg(kmsg_file);
                if let Some(required) = crate::elf_mod::extract_required_vermagic(&logs) {
                    crate::elf_mod::replace_module_vermagic(&mut buffer, &required)
                        .context("patch .modinfo vermagic")?;
                    match init_module_bytes(&buffer, params) {
                        Ok(()) => return Ok(()),
                        Err(e) if e.raw_os_error() == Some(libc::EEXIST) => return Ok(()),
                        Err(retry_err) => {
                            bail!("lkm_load_failed: after vermagic patch: {retry_err}");
                        }
                    }
                }
            }
            bail!("lkm_load_failed: {first_err}")
        }
    }
}

#[cfg(not(target_os = "android"))]
fn load_module_with_vermagic_retry(_path: &Path, _params: &str) -> Result<()> {
    bail!("lkm_load_failed: Android required")
}

#[cfg(target_os = "android")]
fn delete_module_by_name(name: &str) -> io::Result<()> {
    let c_name = CString::new(name).map_err(|_| io::Error::from_raw_os_error(libc::EINVAL))?;
    // SAFETY: SYS_delete_module takes (name, flags).
    let ret = unsafe { libc::syscall(libc::SYS_delete_module, c_name.as_ptr(), libc::O_NONBLOCK) };
    if ret < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

#[cfg(not(target_os = "android"))]
fn delete_module_by_name(_name: &str) -> io::Result<()> {
    Err(io::Error::from_raw_os_error(libc::ENOSYS))
}

fn load_companion_lkm(ko_path: &Path, driver: Option<&KsuDriver>) -> Result<()> {
    if Path::new(LKM_SYSFS_DIR).join("status").is_file() {
        return Ok(());
    }
    let addr = resolve_kallsyms_lookup_name_addr(driver);
    let param = if addr != 0 {
        format!("kallsyms_lookup_name_fn=0x{addr:x}")
    } else {
        String::new()
    };

    load_module_with_vermagic_retry(ko_path, &param)?;

    ensure!(
        Path::new(LKM_SYSFS_DIR).join("status").is_file(),
        "lkm_status_missing"
    );
    Ok(())
}

fn unload_companion_lkm() -> Result<()> {
    let dir = Path::new(LKM_SYSFS_DIR);
    if !dir.try_exists()? || delete_module_by_name(LKM_NAME).is_ok() {
        return Ok(());
    }
    if let Ok(out) = Command::new("/system/bin/rmmod").arg(LKM_NAME).output()
        && out.status.success()
    {
        return Ok(());
    }
    ensure!(!dir.try_exists()?, "lkm_unload_failed");
    Ok(())
}

pub fn probe_all(
    release: &str,
    driver: Option<&KsuDriver>,
    dm_owned: Option<&DmOwned>,
) -> (Vec<BackendProbe>, Option<PrimaryProfile>, Option<LkmStatus>) {
    let mut probes = Vec::with_capacity(4);
    let mut parsed_profile = None;

    // 1. proc_profile (/proc/kernelsu_manager)
    let proc_probe = match fs::read_to_string(PROC_PROFILE_PATH) {
        Ok(text) => match parse_profile(&text) {
            Ok(p) => {
                parsed_profile = Some(p);
                BackendProbe {
                    id: BackendId::ProcProfile,
                    state: ProbeState::Ready,
                    reason: "profile_ready",
                    supports_multi_user: true,
                    persists_across_rescan: true,
                    detail: None,
                }
            }
            Err(err) => BackendProbe {
                id: BackendId::ProcProfile,
                state: ProbeState::Error,
                reason: "profile_invalid",
                supports_multi_user: true,
                persists_across_rescan: true,
                detail: Some(err.to_string()),
            },
        },
        Err(e) if e.kind() == io::ErrorKind::NotFound => BackendProbe {
            id: BackendId::ProcProfile,
            state: ProbeState::Unsupported,
            reason: "profile_absent",
            supports_multi_user: true,
            persists_across_rescan: true,
            detail: None,
        },
        Err(e) => BackendProbe {
            id: BackendId::ProcProfile,
            state: ProbeState::Error,
            reason: "profile_invalid",
            supports_multi_user: true,
            persists_across_rescan: true,
            detail: Some(e.to_string()),
        },
    };
    probes.push(proc_probe);

    // 2. dynamic_manager (BakaSU KSU_IOCTL_DYNAMIC_MANAGER)
    let dm_probe = if let Some(drv) = driver {
        if drv.has_finasu_dynamic_manager() {
            BackendProbe {
                id: BackendId::DynamicManager,
                state: ProbeState::Unsupported,
                reason: "dynamic_finasu_list",
                supports_multi_user: true,
                persists_across_rescan: true,
                detail: Some("FinaSU list-based dynamic manager detected".into()),
            }
        } else {
            match drv.dynamic_manager_get() {
                Ok(cmd) => {
                    let has_existing = cmd.size != 0 && cmd.hash_str().is_some();
                    let owned_matches = match (dm_owned, cmd.hash_str()) {
                        (Some(owned), Some(cur_hash)) => {
                            owned.size == cmd.size && owned.hash == cur_hash
                        }
                        _ => false,
                    };
                    if has_existing && !owned_matches {
                        BackendProbe {
                            id: BackendId::DynamicManager,
                            state: ProbeState::Conflict,
                            reason: "dynamic_conflict",
                            supports_multi_user: true,
                            persists_across_rescan: true,
                            detail: cmd.hash_str().map(str::to_owned),
                        }
                    } else {
                        BackendProbe {
                            id: BackendId::DynamicManager,
                            state: ProbeState::Ready,
                            reason: "dynamic_ready",
                            supports_multi_user: true,
                            persists_across_rescan: true,
                            detail: None,
                        }
                    }
                }
                Err(err) => {
                    let absent = matches!(
                        err.raw_os_error(),
                        Some(libc::ENOTTY | libc::EINVAL | libc::EOPNOTSUPP | libc::ENOENT)
                    );
                    BackendProbe {
                        id: BackendId::DynamicManager,
                        state: if absent {
                            ProbeState::Unsupported
                        } else {
                            ProbeState::Error
                        },
                        reason: if absent {
                            "dynamic_absent"
                        } else {
                            "dynamic_unknown"
                        },
                        supports_multi_user: true,
                        persists_across_rescan: true,
                        detail: Some(err.to_string()),
                    }
                }
            }
        }
    } else {
        BackendProbe {
            id: BackendId::DynamicManager,
            state: ProbeState::Unsupported,
            reason: "driver_unavailable",
            supports_multi_user: true,
            persists_across_rescan: true,
            detail: None,
        }
    };
    probes.push(dm_probe);

    // 3. debug_param (/sys/module/kernelsu/parameters/ksu_debug_manager_appid)
    let debug_probe = match fs::read_to_string(DEBUG_PARAM_PATH) {
        Ok(val) => BackendProbe {
            id: BackendId::DebugParam,
            state: ProbeState::Ready,
            reason: "debug_ready",
            supports_multi_user: false,
            persists_across_rescan: false,
            detail: Some(val.trim().to_owned()),
        },
        Err(e) if e.kind() == io::ErrorKind::NotFound => BackendProbe {
            id: BackendId::DebugParam,
            state: ProbeState::Unsupported,
            reason: "debug_absent",
            supports_multi_user: false,
            persists_across_rescan: false,
            detail: None,
        },
        Err(e) => BackendProbe {
            id: BackendId::DebugParam,
            state: ProbeState::Error,
            reason: "debug_unreadable",
            supports_multi_user: false,
            persists_across_rescan: false,
            detail: Some(e.to_string()),
        },
    };
    probes.push(debug_probe);

    // 4. companion_lkm (ksu_mgr_switch.ko)
    let lkm_status = read_lkm_status(release);
    let lkm_probe = match &lkm_status {
        Some(st) if st.loaded => BackendProbe {
            id: BackendId::CompanionLkm,
            state: ProbeState::Ready,
            reason: "lkm_loaded",
            supports_multi_user: st.mode == Some(LkmMode::MultiSig),
            persists_across_rescan: st.rp,
            detail: st.mode.map(|m| format!("{m:?}").to_ascii_lowercase()),
        },
        Some(st) => BackendProbe {
            id: BackendId::CompanionLkm,
            state: ProbeState::Ready,
            reason: "lkm_ready",
            supports_multi_user: false,
            persists_across_rescan: true,
            detail: st.matched_kmi.clone(),
        },
        None => {
            let kmi_info = kmi::parse_release(release);
            BackendProbe {
                id: BackendId::CompanionLkm,
                state: ProbeState::Unsupported,
                reason: "lkm_ko_missing",
                supports_multi_user: false,
                persists_across_rescan: true,
                detail: kmi_info.kmi.or(Some(kmi_info.release)),
            }
        }
    };
    probes.push(lkm_probe);

    (probes, parsed_profile, lkm_status)
}

pub fn select_backend(probes: &[BackendProbe], preferred: Option<BackendId>) -> Option<BackendId> {
    if let Some(pref) = preferred {
        return probes
            .iter()
            .find(|p| p.id == pref && p.state == ProbeState::Ready)
            .map(|p| p.id);
    }
    for probe in probes {
        if probe.state == ProbeState::Ready {
            return Some(probe.id);
        }
    }
    None
}

pub fn profile_request(app: &InstalledApp) -> Result<String> {
    let path = app.base_apk().to_str().context("apk_path_invalid")?;
    ensure!(
        path.starts_with("/data/app/")
            && path.ends_with("/base.apk")
            && !path.contains(char::is_whitespace),
        "apk_path_invalid"
    );
    Ok(format!("{} {} {}", app.package, app.uid, path))
}

fn write_profile(app: &InstalledApp) -> Result<()> {
    let request = profile_request(app)?;
    let mut node = fs::OpenOptions::new()
        .write(true)
        .open(PROC_PROFILE_PATH)
        .context("open /proc/kernelsu_manager")?;
    ensure!(
        node.write(request.as_bytes())? == request.len(),
        "short_write"
    );
    let verified = parse_profile(&fs::read_to_string(PROC_PROFILE_PATH)?)?;
    ensure!(verified.package == app.package, "readback_mismatch");
    Ok(())
}

pub fn apply_backend(
    backend: BackendId,
    target: &ApplyTarget<'_>,
    release: &str,
    driver: Option<&KsuDriver>,
    dm_owned_out: &mut Option<DmOwned>,
) -> Result<()> {
    ensure!(is_ordinary_app_uid(target.app.uid), "invalid_uid");

    match backend {
        BackendId::ProcProfile => write_profile(target.app),
        BackendId::DynamicManager => {
            let drv = driver.context("driver_unavailable")?;
            let size = target.apk.v2_cert_size.context("v2_sig_required")?;
            let hash = target
                .apk
                .v2_cert_sha256
                .as_deref()
                .context("v2_sig_required")?;
            ensure!((0x100..=0x1000).contains(&size), "v2_cert_size_invalid");

            // Try synchronous SET first (op=3), fallback to async SET (op=0).
            if drv.dynamic_manager_set(size, hash, true).is_err() {
                drv.dynamic_manager_set(size, hash, false)?;
            }

            // A failed GET after a successful SET still needs rollback. The
            // restore path rechecks ownership before touching the live value.
            *dm_owned_out = Some(DmOwned {
                size,
                hash: hash.to_owned(),
            });
            let readback = drv
                .dynamic_manager_get()
                .context("dynamic_manager readback failed")?;
            ensure!(
                readback.size == size && readback.hash_str() == Some(hash),
                "readback_mismatch"
            );
            let _ = drv.refresh_mark();
            Ok(())
        }
        BackendId::DebugParam => {
            let write_res = fs::write(DEBUG_PARAM_PATH, format!("{}\n", target.app.appid));
            if write_res.is_err() {
                // Fallback to ksud debug set-manager if direct sysfs write failed.
                let out = Command::new(KSUD_PATH)
                    .args(["debug", "set-manager", &target.app.package])
                    .output()
                    .context("ksud_missing")?;
                ensure!(out.status.success(), "debug_apply_failed");
            }
            if let Some(drv) = driver {
                let _ = drv.refresh_mark();
                if let Ok(appid) = drv.get_manager_appid() {
                    ensure!(appid == target.app.appid, "readback_mismatch");
                }
            }
            Ok(())
        }
        BackendId::CompanionLkm => {
            if !Path::new(LKM_SYSFS_DIR).join("status").is_file() {
                let (ko_path, _kmi) = find_ko_for_release(release).context("lkm_ko_missing")?;
                load_companion_lkm(&ko_path, driver)?;
            }
            let uid_path = Path::new(LKM_SYSFS_DIR).join("uid");
            fs::write(&uid_path, format!("{}\n", target.app.uid)).context("lkm_write_uid")?;
            let readback_uid: u32 = fs::read_to_string(&uid_path)?
                .trim()
                .parse()
                .context("lkm_readback_invalid")?;
            ensure!(readback_uid == target.app.uid, "readback_mismatch");

            // In single_appid mode, also verify KernelSU driver reports the new appid.
            if let Some(st) = read_lkm_status(release)
                && st.mode == Some(LkmMode::SingleAppId)
                && let Some(drv) = driver
                && let Ok(appid) = drv.get_manager_appid()
                && appid != KSU_INVALID_APPID
            {
                ensure!(appid == target.app.appid, "readback_mismatch");
            }
            Ok(())
        }
    }
}

pub fn needs_baseline_lookup(backend: BackendId) -> io::Result<bool> {
    match backend {
        BackendId::ProcProfile => Path::new(PROC_PROFILE_PATH).try_exists(),
        BackendId::DebugParam => Path::new(DEBUG_PARAM_PATH).try_exists(),
        _ => Ok(false),
    }
}

fn restore_debug_param(
    path: &Path,
    app: Option<&InstalledApp>,
    driver: Option<&KsuDriver>,
) -> Result<()> {
    if !path.try_exists()? {
        return Ok(());
    }
    // The parameter is unsigned. Invalidate a missing manager using KernelSU's
    // sentinel so an app ID of zero is never installed as the replacement.
    let expected = app.map_or(KSU_INVALID_APPID, |app| app.appid);
    if let Err(err) = fs::write(path, format!("{expected}\n")) {
        let Some(app) = app else {
            return Err(err).context("debug_restore_failed");
        };
        let out = Command::new(KSUD_PATH)
            .args(["debug", "set-manager", &app.package])
            .output()
            .context("ksud_missing")?;
        ensure!(out.status.success(), "debug_restore_failed");
    }
    if let Some(drv) = driver {
        if let Ok(appid) = drv.get_manager_appid() {
            ensure!(appid == expected, "readback_mismatch");
        }
        let _ = drv.refresh_mark();
    }
    Ok(())
}

pub fn restore_backend_default(
    backend: BackendId,
    baseline_app: Option<&InstalledApp>,
    driver: Option<&KsuDriver>,
    dm_owned: &mut Option<DmOwned>,
) -> Result<RestoreOutcome> {
    match backend {
        BackendId::ProcProfile => {
            if Path::new(PROC_PROFILE_PATH).try_exists()? {
                write_profile(baseline_app.context("baseline_missing")?)?;
            }
            Ok(RestoreOutcome {
                cleared: true,
                lkm_unloaded: None,
            })
        }
        BackendId::DynamicManager => {
            let Some(owned) = dm_owned.as_ref() else {
                return Ok(RestoreOutcome {
                    cleared: true,
                    lkm_unloaded: None,
                });
            };
            let drv = driver.context("driver_unavailable")?;
            match drv.dynamic_manager_get() {
                Ok(cur) => {
                    if cur.size == 0 {
                        *dm_owned = None;
                        return Ok(RestoreOutcome {
                            cleared: true,
                            lkm_unloaded: None,
                        });
                    }
                    if cur.size != owned.size || cur.hash_str() != Some(owned.hash.as_str()) {
                        bail!("external_change");
                    }
                }
                Err(err)
                    if matches!(
                        err.raw_os_error(),
                        Some(libc::ENOTTY | libc::EINVAL | libc::EOPNOTSUPP | libc::ENOENT)
                    ) =>
                {
                    // New kernel no longer exposes dynamic_manager ioctl; treat as cleared.
                    *dm_owned = None;
                    return Ok(RestoreOutcome {
                        cleared: true,
                        lkm_unloaded: None,
                    });
                }
                Err(err) => return Err(err.into()),
            }
            drv.dynamic_manager_wipe()?;
            ensure!(drv.dynamic_manager_get()?.size == 0, "readback_mismatch");
            *dm_owned = None;
            let _ = drv.refresh_mark();
            Ok(RestoreOutcome {
                cleared: true,
                lkm_unloaded: None,
            })
        }
        BackendId::DebugParam => {
            restore_debug_param(Path::new(DEBUG_PARAM_PATH), baseline_app, driver)?;
            Ok(RestoreOutcome {
                cleared: true,
                lkm_unloaded: None,
            })
        }
        BackendId::CompanionLkm => {
            let uid_path = Path::new(LKM_SYSFS_DIR).join("uid");
            if uid_path.try_exists()? {
                fs::write(&uid_path, "0\n").context("lkm_clear_uid")?;
            }
            unload_companion_lkm()?;
            if let Some(drv) = driver {
                let _ = drv.refresh_mark();
            }
            Ok(RestoreOutcome {
                cleared: true,
                lkm_unloaded: Some(true),
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debug_restore_handles_removed_node_and_missing_manager() {
        let path = std::env::temp_dir().join(format!("ksuswitch-debug-{}", std::process::id()));
        restore_debug_param(&path, None, None).unwrap();
        assert!(!path.exists());
        fs::write(&path, "10123\n").unwrap();
        restore_debug_param(&path, None, None).unwrap();
        assert_eq!(
            fs::read_to_string(&path).unwrap().trim(),
            KSU_INVALID_APPID.to_string()
        );
        fs::remove_file(&path).unwrap();
        fs::create_dir(&path).unwrap();
        assert!(restore_debug_param(&path, None, None).is_err());
        fs::remove_dir(&path).unwrap();
    }

    #[test]
    fn parses_lkm_status_output() {
        let st = parse_lkm_status_line(
            "uid=10234 mode=single_appid reg=0 unreg=0 set_appid=1 rp=1 mark=1 track=1\n",
        )
        .unwrap();
        assert_eq!(st.uid, 10234);
        assert_eq!(st.mode, Some(LkmMode::SingleAppId));
        assert!(st.set_appid);
        assert!(st.rp);
        assert!(st.mark);
        assert!(st.track);
        assert!(!st.reg);

        let st2 = parse_lkm_status_line(
            "uid=1010234 mode=multi_sig reg=1 unreg=1 set_appid=0 rp=1 mark=1 track=1\n",
        )
        .unwrap();
        assert_eq!(st2.uid, 1010234);
        assert_eq!(st2.mode, Some(LkmMode::MultiSig));
        assert!(st2.reg && st2.unreg);
    }
}
