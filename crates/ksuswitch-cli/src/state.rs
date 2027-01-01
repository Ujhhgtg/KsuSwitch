use crate::{
    backends::{self, DmOwned},
    device::Device,
};
use anyhow::{Context, Result, bail, ensure};
use ksuswitch_core::{
    compat::{BackendId, ForkProfile, merge_profiles},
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
    let tmp = dir.join(format!("{filename}.tmp"));
    let mut file = OpenOptions::new()
        .create(true)
        .truncate(true)
        .write(true)
        .mode(0o600)
        .open(&tmp)?;
    file.write_all(&serde_json::to_vec_pretty(value)?)?;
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

        if let Some(cur_pkg) = device.read_current_package(backend)?
            && cur_pkg == package
            && self
                .state
                .confirmed
                .as_ref()
                .is_some_and(|c| c.package == package && c.backend == backend.as_str())
        {
            bail!("already_active");
        }

        // Record baseline before our first switch so restore always knows where to return.
        if self.state.baseline.is_none()
            && let Some(cur_pkg) = device
                .read_current_package(backend)
                .ok()
                .flatten()
                .or_else(|| device.current.clone())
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

        // If switching across backends, cleanly undo the previous backend first.
        if let Some(old_backend) = self.state.active_backend
            && old_backend != backend
        {
            let _ = device.restore_default(
                old_backend,
                self.state.baseline.as_ref(),
                &mut self.state.dm_owned,
            );
        }

        let trial_secs = if no_trial { 0 } else { DEFAULT_TRIAL_SECS };

        if trial_secs == 0 {
            device.apply_selection(&app, &apk, backend, &mut self.state.dm_owned)?;
            self.state.confirmed = Some(target);
            self.state.active_backend = Some(backend);
            self.state.failures = 0;
            self.save_state()?;
            self.log(&format!(
                "apply(direct): pkg={package} uid={} backend={backend}",
                app.uid
            ));
            let _ = ensure_monitor_running();
            return Ok(());
        }

        let id = proc_value("uuid")?;
        let trial = Trial::start(
            id.clone(),
            proc_value("boot_id")?,
            now_ms()?,
            trial_secs * 1000,
            self.state.confirmed.clone(),
            target.clone(),
        )?;
        self.state.trial = Some(trial);
        self.state.active_backend = Some(backend);
        self.save_state()?;

        if let Err(error) = spawn_timer(&id)
            .and_then(|_| device.apply_selection(&app, &apk, backend, &mut self.state.dm_owned))
        {
            self.log(&format!("apply failed ({error:#}), rolling back"));
            let _ = self.rollback(device, false);
            return Err(error);
        }

        self.save_state()?;
        self.log(&format!(
            "apply(trial={trial_secs}s): pkg={package} uid={} backend={backend} id={id}",
            app.uid
        ));
        Ok(())
    }

    pub fn confirm(&mut self, device: &Device, id: &str) -> Result<()> {
        let trial = self.state.trial.as_ref().context("no_trial")?;
        ensure!(trial.id() == id, "stale_trial");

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

        let boot_id = proc_value("boot_id")?;
        let now = now_ms()?;
        let decision = trial.confirm(id, &boot_id, now, &observed, PreviousStatus::Unknown)?;
        let choice = match decision {
            Decision::Confirm(c) => c,
            // If the user is actively confirming inside the working target manager during the
            // same boot right as the timer reached 0 (before rollback executed), honor it.
            _ if observed == *trial.target() && trial.remaining_ms(&boot_id, 0) > 0 => {
                trial.target().clone()
            }
            _ => {
                self.rollback(device, false)?;
                bail!("trial_expired");
            }
        };

        if self.state.baseline.as_ref() == Some(&choice) {
            let _ = device.restore_default(
                backend,
                self.state.baseline.as_ref(),
                &mut self.state.dm_owned,
            );
            self.state.clear_selection();
            self.save_state()?;
            stop_monitor(&self.dir);
            self.log("confirm: target matched baseline, restored default");
            return Ok(());
        }

        self.state.confirmed = Some(choice.clone());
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

        let active_backend = self
            .state
            .active_backend
            .or_else(|| {
                self.state
                    .trial
                    .as_ref()
                    .and_then(|t| BackendId::from_str(&t.target().backend).ok())
            })
            .or_else(|| {
                self.state
                    .confirmed
                    .as_ref()
                    .and_then(|c| BackendId::from_str(&c.backend).ok())
            })
            .or(device.backend);

        // Even if state.json was empty, if companion LKM is loaded, still allow emergency restore!
        let Some(backend) = active_backend else {
            if backends::read_lkm_status(&device.release).is_some_and(|s| s.loaded) {
                let outcome = device.restore_default(
                    BackendId::CompanionLkm,
                    self.state.baseline.as_ref(),
                    &mut self.state.dm_owned,
                )?;
                self.state.clear_selection();
                self.save_state()?;
                self.log("restore: unloaded orphan companion_lkm");
                return Ok(outcome);
            }
            self.state.clear_selection();
            self.save_state()?;
            return Ok(backends::RestoreOutcome {
                cleared: true,
                lkm_unloaded: None,
            });
        };

        let mut target_prev: Option<Selection> = None;
        if restore_mode == Recovery::Previous
            && let Some(old) = &self.state.confirmed
        {
            let exists = if old.user_id == 0 {
                device
                    .apps
                    .iter()
                    .any(|a| a.package == old.package && a.uid == old.uid)
            } else {
                crate::installed(old.user_id).ok().is_some_and(|list| {
                    list.iter()
                        .any(|a| a.package == old.package && a.uid == old.uid)
                })
            };
            if exists {
                target_prev = Some(old.clone());
            }
        }

        self.state.recovery = Some(if target_prev.is_some() {
            Recovery::Previous
        } else {
            Recovery::Default
        });
        self.save_state()?;

        if let Some(prev) = target_prev {
            let prev_backend = BackendId::from_str(&prev.backend).unwrap_or(backend);
            if prev_backend != backend {
                let _ = device.restore_default(
                    backend,
                    self.state.baseline.as_ref(),
                    &mut self.state.dm_owned,
                );
            }
            let (app, apk, _, _) = device.resolve_target(
                &prev.package,
                prev.user_id,
                Some(prev_backend),
                &self.trusted,
                &self.profiles,
                true,
            )?;
            device.apply_selection(&app, &apk, prev_backend, &mut self.state.dm_owned)?;
            self.state.active_backend = Some(prev_backend);
            self.state.trial = None;
            self.state.recovery = None;
            self.save_state()?;
            self.log(&format!(
                "rollback(previous): pkg={} backend={prev_backend}",
                prev.package
            ));
            return Ok(backends::RestoreOutcome {
                cleared: false,
                lkm_unloaded: None,
            });
        }

        let outcome = device.restore_default(
            backend,
            self.state.baseline.as_ref(),
            &mut self.state.dm_owned,
        )?;
        self.state.clear_selection();
        self.save_state()?;
        stop_monitor(&self.dir);
        self.log(&format!(
            "restore(default): backend={backend} unloaded={:?}",
            outcome.lkm_unloaded
        ));
        Ok(outcome)
    }

    pub fn resume(&mut self, completed: bool) -> Result<()> {
        if self.state.confirmed.is_none()
            && self.state.trial.is_none()
            && self.state.recovery.is_none()
        {
            return Ok(());
        }

        let device = Device::load(self.config.preferred_backend, self.state.dm_owned.as_ref())?;

        // Any unfinished trial or recovery takes priority over boot replay.
        if self.state.trial.is_some() || self.state.recovery.is_some() {
            self.rollback(&device, false)?;
            return Ok(());
        }

        let active = self.state.confirmed.clone().context("state_invalid")?;
        let boot = proc_value("boot_id")?;
        let limit = self.config.boot_fail_limit.max(1);

        if self.state.last_boot != boot {
            if self.state.failures >= limit {
                self.log(&format!(
                    "bootloop protection triggered (failures={}), restoring default",
                    self.state.failures
                ));
                self.rollback(&device, true)?;
                return Ok(());
            }
            self.state.last_boot = boot;
            self.state.failures += 1;
            self.save_state()?;
        }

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
            self.rollback(&device, true)?;
            return Ok(());
        };

        if current_sel.signer_sha256 != active.signer_sha256 {
            self.log("resume: active manager signer changed, restoring default");
            self.rollback(&device, true)?;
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
    writeln!(watch_lock, "{}", std::process::id())?;
    let _ = watch_lock.sync_all();

    let boot = proc_value("boot_id")?;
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
    if let Ok(pid) = text.trim().parse::<libc::pid_t>()
        && pid > 1
        && pid != std::process::id() as libc::pid_t
    {
        // SAFETY: sending SIGTERM to the PID recorded in our root-owned 0600 monitor.lock.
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
    writeln!(lock, "{}", std::process::id())?;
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
