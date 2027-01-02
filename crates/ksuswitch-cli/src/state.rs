use crate::{
    backends::{self, DmOwned},
    device::Device,
};
use anyhow::{Context, Result, bail, ensure};
use ksuswitch_core::{
    compat::{BackendId, ForkProfile, builtin_profiles, merge_profiles},
    trial::{DEFAULT_TRIAL_SECS, Decision, PreviousStatus, Selection, Trial},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fs::{self, File, OpenOptions},
    io::{BufRead, BufReader, Write},
    os::unix::{
        fs::{OpenOptionsExt, PermissionsExt},
        process::CommandExt,
    },
    path::{Path, PathBuf},
    process::{Command, Stdio},
    str::FromStr,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

pub const DIR: &str = "/data/adb/ksuswitch";
const MAX_LOG_BYTES: u64 = 128 * 1024;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub preferred_backend: Option<BackendId>,
    pub boot_fail_limit: u32,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            preferred_backend: None,
            boot_fail_limit: 3,
        }
    }
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub struct State {
    /// Legacy field kept for seamless migration to trusted.json.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub trusted: BTreeMap<String, Vec<String>>,
    pub baseline: Option<Selection>,
    pub confirmed: Option<Selection>,
    pub trial: Option<Trial>,
    pub recovery: Option<Recovery>,
    pub dm_owned: Option<DmOwned>,
    pub active_backend: Option<BackendId>,
    pub last_boot: String,
    // last_boot is also set during early service replay, before ksud's completed stage.
    pub completed_boot: String,
    pub failures: u32,
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Recovery {
    Previous,
    Default,
}

pub struct Store {
    dir: PathBuf,
    _lock: File,
    pub config: Config,
    pub state: State,
    pub trusted: BTreeMap<String, Vec<String>>,
    pub profiles: Vec<ForkProfile>,
}

fn proc_value(name: &str) -> Result<String> {
    let value = fs::read_to_string(format!("/proc/sys/kernel/random/{name}"))?;
    Ok(value.trim().to_owned())
}

fn now_ms() -> Result<u64> {
    let uptime = fs::read_to_string("/proc/uptime")?;
    let seconds = uptime
        .split_whitespace()
        .next()
        .context("missing uptime")?
        .parse::<f64>()?;
    Ok((seconds * 1000.0) as u64)
}

fn read_json_or_default<T: for<'de> Deserialize<'de> + Default>(path: &Path) -> Result<T> {
    match fs::read(path) {
        Ok(data) => Ok(serde_json::from_slice(&data).context("state_invalid")?),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(T::default()),
        Err(e) => Err(e.into()),
    }
}

fn write_json_atomic<T: Serialize>(dir: &Path, filename: &str, value: &T) -> Result<()> {
    write_atomic(dir, filename, &serde_json::to_vec_pretty(value)?)
}

fn write_atomic(dir: &Path, filename: &str, data: &[u8]) -> Result<()> {
    let tmp = dir.join(format!("{filename}.tmp"));
    let mut file = OpenOptions::new()
        .create(true)
        .truncate(true)
        .write(true)
        .mode(0o600)
        .open(&tmp)?;
    file.write_all(data)?;
    file.write_all(b"\n")?;
    file.sync_all()?;
    fs::rename(&tmp, dir.join(filename))?;
    File::open(dir)?.sync_all()?;
    Ok(())
}

pub type TrustedMap = BTreeMap<String, Vec<String>>;

pub struct Snapshot {
    pub config: Config,
    pub state: State,
    pub trusted: TrustedMap,
    pub profiles: Vec<ForkProfile>,
}

pub fn load_snapshot() -> Result<Snapshot> {
    let dir = Path::new(DIR);
    let config: Config = read_json_or_default(&dir.join("config.json"))?;
    let mut state: State = read_json_or_default(&dir.join("state.json"))?;
    let mut trusted: TrustedMap = read_json_or_default(&dir.join("trusted.json"))?;
    for (k, v) in std::mem::take(&mut state.trusted) {
        trusted.entry(k).or_insert(v);
    }
    let external_profiles: Vec<ForkProfile> =
        read_json_or_default(&dir.join("profiles.json")).unwrap_or_default();
    let profiles = merge_profiles(&external_profiles);
    Ok(Snapshot {
        config,
        state,
        trusted,
        profiles,
    })
}

pub fn append_log(dir: &Path, msg: &str) {
    let path = dir.join("switch.log");
    if let Ok(meta) = fs::metadata(&path)
        && meta.len() > MAX_LOG_BYTES
        && let Ok(existing) = fs::read_to_string(&path)
    {
        let tail: String = existing
            .lines()
            .rev()
            .take(200)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect::<Vec<_>>()
            .join("\n");
        let _ = fs::write(&path, format!("{tail}\n"));
    }
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    if let Ok(mut f) = OpenOptions::new()
        .create(true)
        .append(true)
        .mode(0o600)
        .open(&path)
    {
        let _ = writeln!(f, "[{ts}] {msg}");
    }
}

pub fn read_logs(max_lines: usize) -> Vec<String> {
    let path = Path::new(DIR).join("switch.log");
    let Ok(text) = fs::read_to_string(path) else {
        return Vec::new();
    };
    let mut lines: Vec<String> = text
        .lines()
        .rev()
        .take(max_lines)
        .map(str::to_owned)
        .collect();
    lines.reverse();
    lines
}

impl State {
    fn target(&self) -> Option<&Selection> {
        self.trial
            .as_ref()
            .map(Trial::target)
            .or(self.confirmed.as_ref())
    }

    fn needs_bakasu_boot_id(&self) -> bool {
        if self.completed_boot.is_empty() || self.completed_boot != self.last_boot {
            return false;
        }
        let Some(target) = self.target() else {
            return false;
        };
        builtin_profiles().iter().any(|profile| {
            profile.id == "bakasu"
                && target.package == profile.package
                && target.signer_sha256.len() == 1
                && target.signer_sha256.contains(&profile.signer_sha256)
        })
    }

    fn recorded_backend(&self) -> Result<Option<BackendId>> {
        if let Some(backend) = self.active_backend {
            return Ok(Some(backend));
        }
        if let Some(selection) = self.target() {
            return Ok(Some(BackendId::from_str(&selection.backend)?));
        }
        Ok(self.dm_owned.as_ref().map(|_| BackendId::DynamicManager))
    }

    pub fn view(&self) -> Result<Value> {
        let trial = if let Some(t) = &self.trial {
            json!({
                "id": t.id(),
                "package": t.target().package,
                "uid": t.target().uid,
                "backend": t.target().backend,
                "remaining_ms": t.remaining_ms(&proc_value("boot_id")?, now_ms()?),
            })
        } else {
            Value::Null
        };
        Ok(json!({
            "trial": trial,
            "confirmed": self.confirmed.as_ref().map(|c| json!({
                "package": c.package,
                "uid": c.uid,
                "user_id": c.user_id,
                "backend": c.backend,
            })),
            "baseline": self.baseline.as_ref().map(|c| &c.package),
            "active_backend": self.active_backend,
            "recovering": self.recovery.is_some(),
            "failures": self.failures,
        }))
    }

    fn clear_selection(&mut self) {
        self.trial = None;
        self.recovery = None;
        self.baseline = None;
        self.confirmed = None;
        self.active_backend = None;
        self.failures = 0;
    }
}

impl Store {
    pub fn open(dir: &Path) -> Result<Self> {
        fs::create_dir_all(dir)?;
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?;
        let lock = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .mode(0o600)
            .open(dir.join("lock"))?;
        lock.lock()?;

        let config: Config = read_json_or_default(&dir.join("config.json"))?;
        let mut state: State = read_json_or_default(&dir.join("state.json"))?;
        let mut trusted: BTreeMap<String, Vec<String>> =
            read_json_or_default(&dir.join("trusted.json"))?;
        if !state.trusted.is_empty() {
            for (k, v) in std::mem::take(&mut state.trusted) {
                trusted.entry(k).or_insert(v);
            }
            // Persist the destination first. A partial migration can be retried
            // without overwriting entries already present in trusted.json.
            write_json_atomic(dir, "trusted.json", &trusted)?;
            write_json_atomic(dir, "state.json", &state)?;
        }
        let external_profiles: Vec<ForkProfile> =
            read_json_or_default(&dir.join("profiles.json")).unwrap_or_default();
        let profiles = merge_profiles(&external_profiles);

        Ok(Self {
            dir: dir.to_owned(),
            _lock: lock,
            config,
            state,
            trusted,
            profiles,
        })
    }

    pub fn save_state(&self) -> Result<()> {
        write_json_atomic(&self.dir, "state.json", &self.state)
    }

    pub fn save_config(&self) -> Result<()> {
        write_json_atomic(&self.dir, "config.json", &self.config)
    }

    pub fn save_trusted(&self) -> Result<()> {
        write_json_atomic(&self.dir, "trusted.json", &self.trusted)
    }

    pub fn log(&self, msg: &str) {
        append_log(&self.dir, msg);
    }

    fn sync_bakasu_boot_id(&self, device: &Device) {
        if !self.state.needs_bakasu_boot_id() {
            return;
        }
        let result = device.normal_boot_completed().and_then(|normal| {
            if normal {
                write_bakasu_boot_id(Path::new("/data/adb/ksu"), &self.state.completed_boot)?;
            }
            Ok(())
        });
        if let Err(err) = result {
            self.log(&format!("BakaSU boot ID sync failed: {err:#}"));
        }
    }

    pub fn prepare(&mut self) -> Result<()> {
        if self.state.trial.is_some() && self.state.recovery.is_none() {
            self.state.recovery = Some(Recovery::Previous);
            self.save_state()?;
            self.log("prepare: marked pending trial for rollback");
        }
        Ok(())
    }

    pub fn start(
        &mut self,
        device: &Device,
        package: &str,
        user_id: u32,
        backend_override: Option<BackendId>,
        no_trial: bool,
        allow_unknown: bool,
    ) -> Result<()> {
        ensure!(
            self.state.trial.is_none() && self.state.recovery.is_none(),
            "trial_busy"
        );

        let (app, apk, target, backend) = device.resolve_target(
            package,
            user_id,
            backend_override,
            &self.trusted,
            &self.profiles,
            allow_unknown,
        )?;

        // The proc profile was parsed when Device::load probed this backend.
        let current = if backend == BackendId::ProcProfile {
            device.current.clone()
        } else {
            device.read_current_package(backend)?
        };
        if current.as_deref() == Some(package)
            && self
                .state
                .confirmed
                .as_ref()
                .is_some_and(|c| c.package == package && c.backend == backend.as_str())
        {
            bail!("already_active");
        }

        let old_backend = self.state.recorded_backend()?;
        // Record baseline before our first switch so restore always knows where to return.
        if self.state.baseline.is_none()
            && old_backend.is_none()
            && let Some(cur_pkg) = current.or_else(|| device.current.clone())
            && let Some(cur_app) = device.apps.iter().find(|a| a.package == cur_pkg)
            && let Ok(cur_apk) = cur_app.verify(device.sdk)
        {
            self.state.baseline = Some(Selection {
                package: cur_app.package.clone(),
                uid: cur_app.uid,
                user_id: cur_app.user_id,
                signer_sha256: cur_apk.signer_sha256.into_iter().collect(),
                backend: backend.as_str().to_owned(),
            });
        }

        if backend == BackendId::ProcProfile {
            let baseline = self.state.baseline.as_ref().context("baseline_missing")?;
            let app_before = device.baseline_app(baseline)?.context("baseline_missing")?;
            backends::profile_request(&app_before)?;
            backends::profile_request(&app)?;
        }
        let boot = proc_value("boot_id")?;
        if !no_trial {
            self.state.trial = Some(Trial::start(
                proc_value("uuid")?,
                boot.clone(),
                now_ms()?,
                DEFAULT_TRIAL_SECS * 1000,
                self.state.confirmed.clone(),
                target.clone(),
            )?);
        }

        if let Some(old) = old_backend
            && old != backend
        {
            device.restore_default(old, self.state.baseline.as_ref(), &mut self.state.dm_owned)?;
        }

        self.state.last_boot = boot;
        self.state.active_backend = Some(backend);
        if no_trial {
            self.state.recovery = Some(Recovery::Previous);
        }
        self.save_state()?;

        let timer = self
            .state
            .trial
            .as_ref()
            .map(|t| spawn_timer(t.id()))
            .transpose();
        if let Err(error) = timer
            .and_then(|_| device.apply_selection(&app, &apk, backend, &mut self.state.dm_owned))
        {
            self.log(&format!("apply failed ({error:#}), rolling back"));
            self.rollback(device, false)
                .context("apply rollback failed")?;
            return Err(error);
        }

        if no_trial {
            self.state.confirmed = Some(target);
            self.state.recovery = None;
            self.state.failures = 0;
        }
        self.save_state()?;
        self.sync_bakasu_boot_id(device);
        let mode = self.state.trial.as_ref().map_or("direct", Trial::id);
        self.log(&format!(
            "apply({mode}): pkg={package} uid={} backend={backend}",
            app.uid
        ));
        if no_trial {
            let _ = ensure_monitor_running();
        }
        Ok(())
    }

    pub fn confirm(&mut self, device: &Device, id: &str) -> Result<()> {
        let trial = self.state.trial.as_ref().context("no_trial")?;
        ensure!(trial.id() == id, "stale_trial");
        ensure!(self.state.recovery.is_none(), "trial_busy");
        let boot_id = proc_value("boot_id")?;
        if trial.remaining_ms(&boot_id, now_ms()?) == 0 {
            self.rollback(device, false)?;
            bail!("trial_expired");
        }

        let backend = BackendId::from_str(&trial.target().backend)?;
        let observed = if backend == BackendId::DynamicManager {
            ensure!(
                device.verify_dynamic_manager_owned(self.state.dm_owned.as_ref()),
                "readback_mismatch"
            );
            let (_, _, sel, _) = device.resolve_target(
                &trial.target().package,
                trial.target().user_id,
                Some(backend),
                &self.trusted,
                &self.profiles,
                true,
            )?;
            sel
        } else {
            let observed_pkg = device
                .read_current_package(backend)?
                .context("manager_missing")?;
            let (_, _, sel, _) = device.resolve_target(
                &observed_pkg,
                trial.target().user_id,
                Some(backend),
                &self.trusted,
                &self.profiles,
                true,
            )?;
            sel
        };

        let now = now_ms()?;
        let decision = trial.confirm(id, &boot_id, now, &observed, PreviousStatus::Unknown)?;
        let choice = match decision {
            Decision::Confirm(c) => c,
            _ => {
                let expired = trial.remaining_ms(&boot_id, now) == 0;
                self.rollback(device, false)?;
                if expired {
                    bail!("trial_expired");
                }
                bail!("readback_mismatch");
            }
        };

        if self.state.baseline.as_ref() == Some(&choice) {
            self.rollback(device, true)?;
            self.log("confirm: target matched baseline, restored default");
            return Ok(());
        }

        self.state.confirmed = Some(choice.clone());
        self.state.last_boot = boot_id;
        self.state.active_backend = Some(backend);
        self.state.trial = None;
        self.state.recovery = None;
        self.state.failures = 0;
        self.save_state()?;
        self.log(&format!(
            "confirm: pkg={} uid={} backend={backend}",
            choice.package, choice.uid
        ));
        let _ = ensure_monitor_running();
        Ok(())
    }

    // Explicit restore and uninstall can run before Android's package service.
    pub fn restore(&mut self) -> Result<backends::RestoreOutcome> {
        let backend = match self.state.recorded_backend()? {
            Some(backend) => backend,
            None if Path::new(backends::LKM_SYSFS_DIR).try_exists()? => BackendId::CompanionLkm,
            None => return self.finish_restore(None),
        };

        // proc/debug selections live only in the kernel that applied them.
        // A soft reboot preserves both boot_id and the live override.
        if matches!(backend, BackendId::ProcProfile | BackendId::DebugParam)
            && !self.state.last_boot.is_empty()
            && self.state.last_boot != proc_value("boot_id")?
        {
            return self.finish_restore(None);
        }

        if self.state.baseline.is_some() && backends::needs_baseline_lookup(backend)? {
            let device = Device::load(self.config.preferred_backend, self.state.dm_owned.as_ref())?;
            return self.rollback(&device, true);
        }
        self.state.recovery = Some(Recovery::Default);
        self.save_state()?;
        let driver = ksuswitch_core::uapi::KsuDriver::open().ok();
        let outcome = backends::restore_backend_default(
            backend,
            None,
            driver.as_ref(),
            &mut self.state.dm_owned,
        )?;
        self.finish_restore(Some(outcome))
    }

    fn finish_restore(
        &mut self,
        outcome: Option<backends::RestoreOutcome>,
    ) -> Result<backends::RestoreOutcome> {
        let outcome = outcome.unwrap_or(backends::RestoreOutcome {
            cleared: true,
            lkm_unloaded: None,
        });
        self.state.clear_selection();
        self.save_state()?;
        stop_monitor(&self.dir);
        self.log(&format!(
            "restore(default): unloaded={:?}",
            outcome.lkm_unloaded
        ));
        Ok(outcome)
    }

    pub fn rollback(
        &mut self,
        device: &Device,
        force_default: bool,
    ) -> Result<backends::RestoreOutcome> {
        let restore_mode = if force_default || self.state.recovery == Some(Recovery::Default) {
            Recovery::Default
        } else {
            Recovery::Previous
        };

        let backend = self.state.recorded_backend()?.or_else(|| {
            device
                .lkm
                .as_ref()
                .filter(|st| st.loaded)
                .map(|_| BackendId::CompanionLkm)
        });
        let Some(backend) = backend else {
            // A probe describes what could be used, not what we have changed.
            // Also repair empty states left in recovery by older versions.
            return self.finish_restore(None);
        };

        self.state.recovery = Some(restore_mode);
        self.save_state()?;

        if restore_mode == Recovery::Previous
            && let Some(prev) = self.state.confirmed.as_ref()
            && let Some((app, apk, prev_backend)) = device.previous_target(prev)?
        {
            if prev_backend != backend {
                device.restore_default(
                    backend,
                    self.state.baseline.as_ref(),
                    &mut self.state.dm_owned,
                )?;
                self.state.active_backend = Some(prev_backend);
                self.save_state()?;
            }
            device.apply_selection(&app, &apk, prev_backend, &mut self.state.dm_owned)?;
            self.state.active_backend = Some(prev_backend);
            self.state.trial = None;
            self.state.recovery = None;
            self.save_state()?;
            self.log(&format!(
                "rollback(previous): pkg={} backend={prev_backend}",
                app.package
            ));
            let _ = ensure_monitor_running();
            return Ok(backends::RestoreOutcome {
                cleared: false,
                lkm_unloaded: None,
            });
        }

        if restore_mode == Recovery::Previous {
            self.state.recovery = Some(Recovery::Default);
            self.save_state()?;
        }
        let outcome = device.restore_default(
            backend,
            self.state.baseline.as_ref(),
            &mut self.state.dm_owned,
        )?;
        self.finish_restore(Some(outcome))
    }

    fn native_manager_active(&self, device: &Device, new_boot: bool) -> Result<bool> {
        let active = self.state.confirmed.as_ref().context("state_invalid")?;
        if device.current.as_deref() != Some(&active.package) {
            return Ok(false);
        }
        // A soft reboot keeps the proc/debug override alive. Only a recorded
        // change of boot ID proves that those volatile values have been reset.
        Ok(match BackendId::from_str(&active.backend)? {
            BackendId::CompanionLkm => !device.lkm.as_ref().is_some_and(|s| s.loaded),
            BackendId::DebugParam | BackendId::ProcProfile => new_boot,
            BackendId::DynamicManager => false,
        })
    }

    pub fn resume(&mut self, completed: bool) -> Result<()> {
        let boot = proc_value("boot_id")?;
        // Remember the completed callback even if the first switch happens later.
        if completed && self.state.completed_boot != boot {
            self.state.completed_boot.clone_from(&boot);
            self.save_state()?;
        }
        if self.state.confirmed.is_none()
            && self.state.trial.is_none()
            && self.state.recovery.is_none()
        {
            return Ok(());
        }

        let device = Device::load(self.config.preferred_backend, self.state.dm_owned.as_ref())?;

        self.resume_device(&device, completed, boot)?;
        if completed {
            self.sync_bakasu_boot_id(&device);
        }
        Ok(())
    }

    fn resume_device(&mut self, device: &Device, completed: bool, boot: String) -> Result<()> {
        let new_boot = !self.state.last_boot.is_empty() && self.state.last_boot != boot;
        let recovering = self.state.trial.is_some() || self.state.recovery.is_some();
        if !recovering && self.native_manager_active(device, new_boot)? {
            self.state.clear_selection();
            self.save_state()?;
            stop_monitor(&self.dir);
            self.log("resume: cleared redundant override for native manager");
            return Ok(());
        }

        if self.state.last_boot != boot {
            if self.state.failures >= self.config.boot_fail_limit.max(1) {
                self.log("bootloop protection triggered, restoring default");
                self.rollback(device, true)?;
                return Ok(());
            }
            self.state.last_boot = boot;
            self.state.failures += 1;
            self.save_state()?;
        }

        if recovering {
            self.rollback(device, false)?;
            if completed && self.state.failures != 0 {
                self.state.failures = 0;
                self.save_state()?;
            }
            return Ok(());
        }

        let active = self.state.confirmed.clone().context("state_invalid")?;
        let backend = BackendId::from_str(&active.backend)?;
        let resolved = device.resolve_target(
            &active.package,
            active.user_id,
            Some(backend),
            &self.trusted,
            &self.profiles,
            true,
        );
        let Ok((app, apk, current_sel, _)) = resolved else {
            self.log("resume: active manager missing or invalid, restoring default");
            self.rollback(device, true)?;
            return Ok(());
        };

        if current_sel.signer_sha256 != active.signer_sha256 {
            self.log("resume: active manager signer changed, restoring default");
            self.rollback(device, true)?;
            return Ok(());
        }

        device.apply_selection(&app, &apk, backend, &mut self.state.dm_owned)?;
        if current_sel.uid != active.uid {
            self.log(&format!(
                "resume: updated reinstalled uid {} -> {} for {}",
                active.uid, current_sel.uid, active.package
            ));
            self.state.confirmed = Some(current_sel);
        }
        if completed {
            self.state.failures = 0;
        }
        self.save_state()?;
        self.log(&format!(
            "resume(completed={completed}): pkg={} uid={} backend={backend}",
            active.package, app.uid
        ));
        let _ = ensure_monitor_running();
        Ok(())
    }
}

fn write_bakasu_boot_id(dir: &Path, boot: &str) -> Result<()> {
    const MARKER: &str = ".last_success_boot_id";
    match fs::read_to_string(dir.join(MARKER)) {
        Ok(current) if current.trim() == boot => return Ok(()),
        Ok(_) => {}
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        Err(err) => return Err(err.into()),
    }
    write_atomic(dir, MARKER, boot.as_bytes())
}

fn spawn_timer(id: &str) -> Result<()> {
    let mut cmd = Command::new(std::env::current_exe()?);
    cmd.args(["watch", id])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    // SAFETY: setsid is async-signal-safe and touches no Rust-managed state.
    unsafe {
        cmd.pre_exec(|| {
            if libc::setsid() < 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let mut child = cmd.spawn()?;
    let mut ready = String::new();
    BufReader::new(child.stdout.take().context("timer_failed")?).read_line(&mut ready)?;
    ensure!(ready.trim() == "ready", "timer_failed");
    Ok(())
}

fn detach_watch_process() {
    // Ignore SIGHUP/SIGPIPE so closing the WebUI shell or stdout pipe never terminates watch.
    unsafe {
        libc::signal(libc::SIGHUP, libc::SIG_IGN);
        libc::signal(libc::SIGPIPE, libc::SIG_IGN);
    }
    // Escape the calling manager app's Android Freezer cgroup into the root cgroup so switching
    // away from the old manager app cannot freeze or kill the rollback watchdog.
    let pid = format!("{}\n", std::process::id());
    for cgroup_procs in [
        "/sys/fs/cgroup/cgroup.procs",
        "/sys/fs/cgroup/uid_0/cgroup.procs",
        "/dev/cg2_bpf/cgroup.procs",
        "/dev/freezer/cgroup.procs",
    ] {
        let _ = fs::write(cgroup_procs, &pid);
    }
}

fn redirect_stdout_to_devnull() {
    use std::os::fd::AsRawFd;
    if let Ok(devnull) = OpenOptions::new().write(true).open("/dev/null") {
        // SAFETY: dup2 onto STDOUT_FILENO detaches the parent readiness pipe cleanly.
        unsafe {
            libc::dup2(devnull.as_raw_fd(), libc::STDOUT_FILENO);
        }
    }
}

fn watch_rollback_expired(dir: &Path, id: &str) -> Result<()> {
    let mut store = Store::open(dir)?;
    if !store.state.trial.as_ref().is_some_and(|t| t.id() == id) || store.state.recovery.is_some() {
        return Ok(());
    }

    // Fast binder-free path: when rolling back a first switch on companion_lkm, restore directly
    // via sysfs + delete_module so rollback never depends on `cmd package` or Android Binder.
    let active_backend = store.state.active_backend.or_else(|| {
        store
            .state
            .trial
            .as_ref()
            .and_then(|t| BackendId::from_str(&t.target().backend).ok())
    });
    if store.state.confirmed.is_none() && active_backend == Some(BackendId::CompanionLkm) {
        let driver = ksuswitch_core::uapi::KsuDriver::open().ok();
        let outcome = backends::restore_backend_default(
            BackendId::CompanionLkm,
            None,
            driver.as_ref(),
            &mut store.state.dm_owned,
        )?;
        store.state.clear_selection();
        store.save_state()?;
        store.log(&format!(
            "watch rollback(lkm-direct): cleared={} unloaded={:?}",
            outcome.cleared, outcome.lkm_unloaded
        ));
        return Ok(());
    }

    let device = match Device::load(
        store.config.preferred_backend,
        store.state.dm_owned.as_ref(),
    ) {
        Ok(d) => d,
        Err(err) => {
            store.log(&format!(
                "watch Device::load failed ({err:#}), attempting direct LKM fallback"
            ));
            if active_backend == Some(BackendId::CompanionLkm) {
                let driver = ksuswitch_core::uapi::KsuDriver::open().ok();
                let outcome = backends::restore_backend_default(
                    BackendId::CompanionLkm,
                    None,
                    driver.as_ref(),
                    &mut store.state.dm_owned,
                )?;
                store.state.clear_selection();
                store.save_state()?;
                store.log(&format!(
                    "watch fallback rollback(lkm): unloaded={:?}",
                    outcome.lkm_unloaded
                ));
                return Ok(());
            }
            return Err(err);
        }
    };

    store.prepare()?;
    store.rollback(&device, false)?;
    Ok(())
}

pub fn watch(id: &str) -> Result<()> {
    detach_watch_process();

    let dir = Path::new(DIR);
    fs::create_dir_all(dir)?;
    let _ = fs::set_permissions(dir, fs::Permissions::from_mode(0o700));
    let watch_lock_path = dir.join("watch.lock");
    let mut watch_lock = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .mode(0o600)
        .open(&watch_lock_path)?;
    watch_lock.lock()?;
    watch_lock.set_len(0)?;
    let boot = proc_value("boot_id")?;
    writeln!(watch_lock, "{}\n{boot}", std::process::id())?;
    let _ = watch_lock.sync_all();

    append_log(
        dir,
        &format!("watch started: id={id} pid={}", std::process::id()),
    );
    println!("ready");
    std::io::stdout().flush()?;
    redirect_stdout_to_devnull();

    loop {
        let snap = load_snapshot()?;
        let Some(t) = snap.state.trial.filter(|t| t.id() == id) else {
            drop(watch_lock);
            let _ = fs::remove_file(&watch_lock_path);
            return Ok(());
        };
        if snap.state.recovery.is_some() {
            drop(watch_lock);
            let _ = fs::remove_file(&watch_lock_path);
            return Ok(());
        }
        let left = t.remaining_ms(&boot, now_ms()?);
        if left == 0 {
            break;
        }
        std::thread::sleep(Duration::from_millis(left.min(500)));
    }

    append_log(dir, &format!("watch expired: rolling back id={id}"));
    if let Err(err) = watch_rollback_expired(dir, id) {
        append_log(dir, &format!("watch rollback error: {err:#}"));
    }

    drop(watch_lock);
    let _ = fs::remove_file(&watch_lock_path);
    Ok(())
}

/// Ensure a single detached `ksuswitch monitor` daemon is running when a confirmed selection
/// exists. Uses `monitor.lock` non-blocking flock probe to avoid duplicates.
pub fn ensure_monitor_running() -> Result<()> {
    let dir = Path::new(DIR);
    fs::create_dir_all(dir)?;
    let lock_path = dir.join("monitor.lock");
    if let Ok(file) = OpenOptions::new().write(true).open(&lock_path)
        && file.try_lock().is_err()
    {
        // Already running and holding exclusive lock.
        return Ok(());
    }

    let mut cmd = Command::new(std::env::current_exe()?);
    cmd.arg("monitor")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    // SAFETY: setsid is async-signal-safe and touches no Rust-managed state.
    unsafe {
        cmd.pre_exec(|| {
            if libc::setsid() < 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let _ = cmd.spawn()?;
    Ok(())
}

/// Parse `/data/system/packages.list` and return the appId (`uid % 100000`) for `package`, if installed.
pub fn packages_list_appid(content: &str, package: &str) -> Option<u32> {
    for line in content.lines() {
        let mut parts = line.split_whitespace();
        let (Some(pkg), Some(uid_str)) = (parts.next(), parts.next()) else {
            continue;
        };
        if pkg == package {
            return uid_str.parse::<u32>().ok();
        }
    }
    None
}

fn stop_monitor(dir: &Path) {
    let lock_path = dir.join("monitor.lock");
    let Ok(text) = fs::read_to_string(&lock_path) else {
        return;
    };
    let mut lines = text.lines();
    if let Some(pid) = lines.next().and_then(|s| s.parse::<libc::pid_t>().ok())
        && pid > 1
        && pid != std::process::id() as libc::pid_t
        && lines
            .next()
            .is_none_or(|boot| proc_value("boot_id").as_deref().ok() == Some(boot))
        && let Ok(exe) = std::env::current_exe()
        && let Ok(cmdline) = fs::read(format!("/proc/{pid}/cmdline"))
        && cmdline.strip_prefix(exe.as_os_str().as_encoded_bytes()) == Some(b"\0monitor\0")
    {
        // SAFETY: pid is positive and identifies the monitor for this module.
        unsafe {
            libc::kill(pid, libc::SIGTERM);
        }
    }
}

#[cfg_attr(not(target_os = "android"), allow(dead_code))]
fn restore_default_from_monitor(dir: &Path, backend: BackendId, reason: &str) -> Result<()> {
    let mut store = Store::open(dir)?;
    if store.state.trial.is_some() || store.state.recovery.is_some() {
        return Ok(());
    }
    if backend == BackendId::CompanionLkm {
        let driver = ksuswitch_core::uapi::KsuDriver::open().ok();
        let outcome = backends::restore_backend_default(
            BackendId::CompanionLkm,
            None,
            driver.as_ref(),
            &mut store.state.dm_owned,
        )?;
        store.state.clear_selection();
        store.save_state()?;
        store.log(&format!(
            "monitor: {reason}, restored default (lkm unloaded={:?})",
            outcome.lkm_unloaded
        ));
        return Ok(());
    }
    let device = Device::load(
        store.config.preferred_backend,
        store.state.dm_owned.as_ref(),
    )?;
    store.rollback(&device, true)?;
    store.log(&format!("monitor: {reason}, restored default"));
    Ok(())
}

#[cfg_attr(not(target_os = "android"), allow(dead_code))]
fn handle_packages_change(dir: &Path) -> Result<bool> {
    let snap = load_snapshot()?;
    let Some(active) = snap.state.confirmed else {
        // No confirmed switch anymore — exit monitor cleanly.
        return Ok(false);
    };
    if snap.state.trial.is_some() || snap.state.recovery.is_some() {
        // Trial or explicit recovery is in progress; don't interfere.
        return Ok(true);
    }

    let Ok(pkg_list) = fs::read_to_string("/data/system/packages.list") else {
        return Ok(true);
    };
    let observed_appid = packages_list_appid(&pkg_list, &active.package);
    let expected_appid = active.uid % 100_000;
    let backend = BackendId::from_str(&active.backend)?;

    match observed_appid {
        None => {
            restore_default_from_monitor(dir, backend, &format!("{} uninstalled", active.package))?;
            return Ok(false);
        }
        Some(appid) if appid != expected_appid => {
            // Same package now has a different UID (e.g. atomic reinstall/restore).
            // Re-verify signer; update UID if verified, otherwise restore default.
            let mut updated = false;
            for attempt in 0..5 {
                if attempt > 0 {
                    std::thread::sleep(Duration::from_millis(300));
                }
                let mut store = Store::open(dir)?;
                let Some(cur_active) = store.state.confirmed.clone() else {
                    return Ok(false);
                };
                if store.state.trial.is_some() || store.state.recovery.is_some() {
                    return Ok(true);
                }
                let Ok(device) = Device::load(
                    store.config.preferred_backend,
                    store.state.dm_owned.as_ref(),
                ) else {
                    continue;
                };
                let Ok((app, apk, new_sel, _)) = device.resolve_target(
                    &cur_active.package,
                    cur_active.user_id,
                    Some(backend),
                    &store.trusted,
                    &store.profiles,
                    true,
                ) else {
                    continue;
                };
                if new_sel.signer_sha256 != cur_active.signer_sha256 {
                    drop(store);
                    restore_default_from_monitor(
                        dir,
                        backend,
                        &format!("{} signer changed", cur_active.package),
                    )?;
                    return Ok(false);
                }
                if device
                    .apply_selection(&app, &apk, backend, &mut store.state.dm_owned)
                    .is_ok()
                {
                    let old_uid = cur_active.uid;
                    store.state.confirmed = Some(new_sel);
                    store.save_state()?;
                    store.log(&format!(
                        "monitor: {} uid changed ({} -> {}), verified and updated",
                        cur_active.package, old_uid, app.uid
                    ));
                    updated = true;
                    break;
                }
            }
            if !updated {
                restore_default_from_monitor(
                    dir,
                    backend,
                    &format!("{} uid changed and verification failed", active.package),
                )?;
                return Ok(false);
            }
        }
        Some(_) => {
            // Same package & same appid still installed; nothing to do.
        }
    }

    Ok(true)
}

#[cfg(target_os = "android")]
fn run_packages_inotify_loop(dir: &Path) -> Result<()> {
    use std::ffi::{CStr, CString};
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};

    let raw_fd = unsafe { libc::inotify_init1(libc::IN_CLOEXEC) };
    ensure!(raw_fd >= 0, "inotify_init1 failed");
    let fd = unsafe { OwnedFd::from_raw_fd(raw_fd) };

    let watch_dir = CString::new("/data/system")?;
    let wd = unsafe {
        libc::inotify_add_watch(
            fd.as_raw_fd(),
            watch_dir.as_ptr(),
            libc::IN_MOVED_TO | libc::IN_CLOSE_WRITE | libc::IN_CREATE,
        )
    };
    ensure!(wd >= 0, "inotify_add_watch(/data/system) failed");

    // Perform an initial sync immediately in case a change happened just before startup.
    if !handle_packages_change(dir)? {
        return Ok(());
    }

    let mut buf = [0u8; 4096];
    let hdr_size = std::mem::size_of::<libc::inotify_event>();
    loop {
        let n = unsafe { libc::read(fd.as_raw_fd(), buf.as_mut_ptr().cast(), buf.len()) };
        if n < 0 {
            let err = std::io::Error::last_os_error();
            if err.kind() == std::io::ErrorKind::Interrupted {
                continue;
            }
            return Err(err.into());
        }
        let n = n as usize;
        let mut offset = 0usize;
        let mut packages_changed = false;
        while offset + hdr_size <= n {
            // SAFETY: buf is aligned enough for unaligned read of inotify_event.
            let ev: libc::inotify_event =
                unsafe { std::ptr::read_unaligned(buf.as_ptr().add(offset).cast()) };
            let name_len = ev.len as usize;
            let name_start = offset + hdr_size;
            let next = name_start.saturating_add(name_len);
            if name_len > 0 && next <= n {
                let name_bytes = &buf[name_start..next];
                if let Ok(cstr) = CStr::from_bytes_until_nul(name_bytes)
                    && cstr.to_bytes() == b"packages.list"
                {
                    packages_changed = true;
                }
            }
            offset = next.max(offset + hdr_size);
        }

        if packages_changed {
            // Brief coalesce so rapid rename + pm commit settles before checking.
            std::thread::sleep(Duration::from_millis(150));
            if !handle_packages_change(dir)? {
                return Ok(());
            }
        }
    }
}

#[cfg(not(target_os = "android"))]
fn run_packages_inotify_loop(_dir: &Path) -> Result<()> {
    bail!("monitor requires Android")
}

pub fn monitor() -> Result<()> {
    detach_watch_process();

    let dir = Path::new(DIR);
    fs::create_dir_all(dir)?;
    let _ = fs::set_permissions(dir, fs::Permissions::from_mode(0o700));
    let lock_path = dir.join("monitor.lock");
    let mut lock = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .mode(0o600)
        .open(&lock_path)?;
    if lock.try_lock().is_err() {
        // Another monitor instance is already active.
        return Ok(());
    }
    lock.set_len(0)?;
    writeln!(lock, "{}\n{}", std::process::id(), proc_value("boot_id")?)?;
    let _ = lock.sync_all();

    append_log(dir, &format!("monitor started: pid={}", std::process::id()));
    let res = run_packages_inotify_loop(dir);
    if let Err(ref err) = res {
        append_log(dir, &format!("monitor error: {err:#}"));
    }
    append_log(dir, "monitor stopped");

    drop(lock);
    let _ = fs::remove_file(&lock_path);
    res
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with_store(test: impl FnOnce(&mut Store)) {
        let dir = std::env::temp_dir().join(format!("ksuswitch-{}", proc_value("uuid").unwrap()));
        let mut store = Store::open(&dir).unwrap();
        test(&mut store);
        drop(store);
        fs::remove_dir_all(dir).unwrap();
    }

    fn selection(backend: BackendId) -> Selection {
        Selection {
            package: "org.example.manager".into(),
            uid: 10123,
            user_id: 0,
            signer_sha256: ["a".repeat(64)].into(),
            backend: backend.as_str().into(),
        }
    }

    #[test]
    fn bakasu_boot_id_depends_on_completed_boot_and_target_only() {
        let manager = |id: &str| {
            let profile = builtin_profiles().into_iter().find(|p| p.id == id).unwrap();
            Selection {
                package: profile.package,
                signer_sha256: [profile.signer_sha256].into(),
                ..selection(BackendId::CompanionLkm)
            }
        };
        with_store(|store| {
            store.resume(false).unwrap();
            assert!(store.state.completed_boot.is_empty());
            store.resume(true).unwrap();
            let mut state: State = read_json_or_default(&store.dir.join("state.json")).unwrap();
            state.last_boot = proc_value("boot_id").unwrap();
            assert!(!state.needs_bakasu_boot_id());
            state.confirmed = Some(manager("bakasu"));
            for baseline in [
                None,
                Some(manager("kernelsu")),
                Some(manager("kernelsu_next")),
                Some(selection(BackendId::DynamicManager)),
            ] {
                state.baseline = baseline;
                assert!(state.needs_bakasu_boot_id());
            }

            for (previous, target) in [("bakasu", "kernelsu"), ("kernelsu_next", "bakasu")] {
                state.confirmed = Some(manager(previous));
                state.trial = Some(
                    Trial::start(
                        "trial".into(),
                        state.last_boot.clone(),
                        0,
                        1000,
                        state.confirmed.clone(),
                        manager(target),
                    )
                    .unwrap(),
                );
                assert_eq!(state.needs_bakasu_boot_id(), target == "bakasu");
            }
            state.trial = None;

            state.confirmed = Some(manager("bakasu"));
            state.confirmed.as_mut().unwrap().signer_sha256 = ["unknown".into()].into();
            assert!(!state.needs_bakasu_boot_id());
            state.confirmed = Some(manager("bakasu"));
            state.last_boot = "new-boot".into();
            assert!(!state.needs_bakasu_boot_id());
        });
    }

    #[test]
    fn bakasu_marker_is_plain_text_and_only_replaced_for_a_new_boot() {
        use std::os::unix::fs::MetadataExt;
        with_store(|store| {
            let marker = store.dir.join(".last_success_boot_id");
            write_bakasu_boot_id(&store.dir, "first").unwrap();
            assert_eq!(fs::read_to_string(&marker).unwrap(), "first\n");
            let original = marker.metadata().unwrap();
            assert_eq!(original.mode() & 0o777, 0o600);
            write_bakasu_boot_id(&store.dir, "first").unwrap();
            assert_eq!(marker.metadata().unwrap().ino(), original.ino());
            write_bakasu_boot_id(&store.dir, "second").unwrap();
            assert_eq!(fs::read_to_string(&marker).unwrap(), "second\n");
        });
    }

    #[test]
    fn proc_trial_requires_a_restorable_baseline_before_persistence() {
        with_store(|store| {
            let mut device = Device::test_device();
            let apk = concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../ksuswitch-core/tests/fixtures/v2-v3.apk"
            );
            device.apps = ksuswitch_core::packages::parse_list(
                &format!("package:{apk}=org.example.manager uid:10123 versionCode:1"),
                0,
            )
            .unwrap();
            device.current = Some("org.example.uninstalled".into());
            let err = store
                .start(&device, "org.example.manager", 0, None, false, true)
                .unwrap_err();
            assert_eq!(err.to_string(), "baseline_missing");
            assert!(store.state.trial.is_none());
            assert!(!store.dir.join("state.json").exists());
        });
    }

    #[cfg(not(target_os = "android"))]
    #[test]
    fn uninstall_without_package_manager_handles_empty_and_kernel_only_state() {
        for backend in [
            None,
            Some(BackendId::CompanionLkm),
            Some(BackendId::DynamicManager),
            Some(BackendId::DebugParam),
            Some(BackendId::ProcProfile),
        ] {
            let dir =
                std::env::temp_dir().join(format!("ksuswitch-{}", proc_value("uuid").unwrap()));
            let mut store = Store::open(&dir).unwrap();
            store.state.last_boot = "prior-boot".into();
            store.state.active_backend = backend;
            store.state.baseline = backend.map(selection);
            store.save_state().unwrap();
            drop(store);
            assert_eq!(crate::uninstall(&dir).unwrap()["uninstalled"], true);
            assert!(!dir.exists());
        }
    }

    #[cfg(not(target_os = "android"))]
    #[test]
    fn uninstall_without_driver_keeps_dynamic_manager_ownership() {
        let dir = std::env::temp_dir().join(format!("ksuswitch-{}", proc_value("uuid").unwrap()));
        let mut store = Store::open(&dir).unwrap();
        store.state.dm_owned = Some(DmOwned {
            size: 765,
            hash: "a".repeat(64),
        });
        store.save_state().unwrap();
        drop(store);
        let err = crate::uninstall(&dir).unwrap_err();
        assert_eq!(err.to_string(), "driver_unavailable");
        let state: State = read_json_or_default(&dir.join("state.json")).unwrap();
        assert!(state.dm_owned.is_some());
        assert!(state.recovery == Some(Recovery::Default));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn empty_restore_ignores_preferred_backend_and_repairs_stale_recovery() {
        with_store(|store| {
            let device = Device::test_device();
            store.state.recovery = Some(Recovery::Default);
            for _ in 0..2 {
                assert!(store.rollback(&device, true).unwrap().cleared);
                assert!(store.state.recovery.is_none());
                assert!(store.state.active_backend.is_none());
            }
        });
    }

    #[test]
    fn only_a_known_boot_change_can_discard_a_volatile_selection() {
        with_store(|store| {
            let mut device = Device::test_device();
            for backend in [BackendId::ProcProfile, BackendId::DebugParam] {
                let active = selection(backend);
                device.current = Some(active.package.clone());
                store.state.confirmed = Some(active);
                assert!(!store.native_manager_active(&device, false).unwrap());
                store.state.last_boot = "old".into();
                store.resume_device(&device, false, "new".into()).unwrap();
                assert!(store.state.confirmed.is_none());
            }
        });
    }

    #[test]
    fn expired_trial_is_rolled_back_before_readback() {
        with_store(|store| {
            store.state.trial = Some(
                Trial::start(
                    "trial".into(),
                    proc_value("boot_id").unwrap(),
                    0,
                    1,
                    None,
                    selection(BackendId::DynamicManager),
                )
                .unwrap(),
            );
            let err = store.confirm(&Device::test_device(), "trial").unwrap_err();
            assert_eq!(err.to_string(), "trial_expired");
            assert!(store.state.trial.is_none());
            assert!(store.state.confirmed.is_none());
        });
    }

    #[test]
    fn recovery_falls_back_on_unsupported_backend_and_limits_transient_failures() {
        use backends::{BackendProbe, ProbeState};
        with_store(|store| {
            let mut device = Device::test_device();
            device.probes.push(BackendProbe {
                id: BackendId::CompanionLkm,
                state: ProbeState::Error,
                reason: "probe_failed",
                supports_multi_user: false,
                persists_across_rescan: false,
                detail: None,
            });
            store.config.boot_fail_limit = 1;
            store.state.confirmed = Some(selection(BackendId::CompanionLkm));
            store.state.active_backend = Some(BackendId::DynamicManager);
            store.state.recovery = Some(Recovery::Previous);
            assert!(store.resume_device(&device, false, "first".into()).is_err());
            assert!(store.resume_device(&device, true, "first".into()).is_err());
            assert_eq!(store.state.failures, 1);
            store.resume_device(&device, false, "next".into()).unwrap();
            assert!(store.state.recovery.is_none());
            assert!(store.state.confirmed.is_none());

            device.probes[0].state = ProbeState::Unsupported;
            store.state.confirmed = Some(selection(BackendId::CompanionLkm));
            store.state.active_backend = Some(BackendId::DynamicManager);
            store.state.recovery = Some(Recovery::Previous);
            store.resume_device(&device, false, "next".into()).unwrap();
            assert!(store.state.recovery.is_none());
            assert!(store.state.confirmed.is_none());
        });
    }

    #[test]
    fn failed_restore_keeps_ownership_and_recovery_on_disk() {
        with_store(|store| {
            store.state.dm_owned = Some(DmOwned {
                size: 765,
                hash: "a".repeat(64),
            });
            store.state.confirmed = Some(selection(BackendId::DynamicManager));
            assert!(store.rollback(&Device::test_device(), true).is_err());
            let state: State = read_json_or_default(&store.dir.join("state.json")).unwrap();
            assert!(state.recovery == Some(Recovery::Default));
            assert_eq!(state.dm_owned, store.state.dm_owned);
            assert_eq!(state.confirmed, store.state.confirmed);
        });
    }

    #[test]
    fn legacy_trust_migration_preserves_newer_entries_on_reopen() {
        let dir = std::env::temp_dir().join(format!("ksuswitch-{}", proc_value("uuid").unwrap()));
        fs::create_dir(&dir).unwrap();
        write_json_atomic(
            &dir,
            "state.json",
            &json!({"trusted": {"a":["old"], "b":["keep"]}}),
        )
        .unwrap();
        write_json_atomic(&dir, "trusted.json", &json!({"a":["new"]})).unwrap();
        Store::open(&dir).unwrap().prepare().unwrap();
        let store = Store::open(&dir).unwrap();
        assert_eq!(store.trusted["a"], ["new"]);
        assert_eq!(store.trusted["b"], ["keep"]);
        let state: State = read_json_or_default(&dir.join("state.json")).unwrap();
        assert!(state.trusted.is_empty());
        drop(store);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn parses_packages_list_appid() {
        let sample = "me.weishu.kernelsu 10037 0 /data/user/0/me.weishu.kernelsu default:targetSdkVersion=35 none 0 32767\n\
com.resukisu.resukisu 10239 0 /data/user/0/com.resukisu.resukisu default:targetSdkVersion=35 none 0 35341\n";
        assert_eq!(
            packages_list_appid(sample, "me.weishu.kernelsu"),
            Some(10037)
        );
        assert_eq!(
            packages_list_appid(sample, "com.resukisu.resukisu"),
            Some(10239)
        );
        assert_eq!(packages_list_appid(sample, "com.rifsxd.ksunext"), None);
    }
}
