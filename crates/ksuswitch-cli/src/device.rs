use crate::{
    backends::{self, ApplyTarget, BackendProbe, DmOwned, LkmStatus},
    command, installed,
};
use anyhow::{Context, Result, bail, ensure};
use ksuswitch_core::{
    apk::VerifiedApk,
    compat::{BackendId, ForkProfile, KernelCaps, match_profile},
    kmi::{self, KmiInfo},
    packages::InstalledApp,
    profile::{PrimaryProfile, parse_profile},
    trial::Selection,
    uapi::{KSU_GET_INFO_FLAG_LATE_LOAD, KSU_INVALID_APPID, KsuDriver, is_ordinary_app_uid},
};
use serde_json::{Value, json};
use std::{collections::BTreeMap, fs, os::unix::fs::MetadataExt, path::Path, str::FromStr};

pub fn sdk() -> Result<i32> {
    Ok(command("/system/bin/getprop", &["ro.build.version.sdk"])?
        .trim()
        .parse()?)
}

pub fn kernel_release() -> Result<String> {
    Ok(fs::read_to_string("/proc/sys/kernel/osrelease")?
        .trim()
        .to_owned())
}

pub fn find_app<'a>(apps: &'a [InstalledApp], package: &str) -> Result<&'a InstalledApp> {
    let app = apps
        .iter()
        .find(|app| app.package == package)
        .context("manager_missing")?;
    ensure!(is_ordinary_app_uid(app.uid), "invalid_uid");
    // Cross-check /data/data (user 0) or /data/user/<user_id> ownership against PackageManager UID.
    let data_dir = if app.user_id == 0 {
        Path::new("/data/data").join(package)
    } else {
        Path::new("/data/user")
            .join(app.user_id.to_string())
            .join(package)
    };
    if let Ok(meta) = fs::metadata(&data_dir) {
        ensure!(meta.uid() == app.uid, "uid_mismatch");
    }
    Ok(app)
}

pub struct Device {
    pub apps: Vec<InstalledApp>,
    pub sdk: i32,
    pub release: String,
    pub kmi: KmiInfo,
    pub caps: Option<KernelCaps>,
    pub backend: Option<BackendId>,
    pub current: Option<String>,
    pub current_appid: Option<u32>,
    pub profile: Value,
    pub probes: Vec<BackendProbe>,
    pub lkm: Option<LkmStatus>,
    driver: Option<KsuDriver>,
}

impl Device {
    #[cfg(test)]
    pub fn test_device() -> Self {
        Self {
            apps: Vec::new(),
            sdk: 35,
            release: String::new(),
            kmi: kmi::parse_release(""),
            caps: None,
            backend: Some(BackendId::ProcProfile),
            current: None,
            current_appid: None,
            profile: Value::Null,
            probes: Vec::new(),
            lkm: None,
            driver: None,
        }
    }

    pub fn load(preferred_backend: Option<BackendId>, dm_owned: Option<&DmOwned>) -> Result<Self> {
        let apps = installed(0)?;
        let sdk = sdk()?;
        let release = kernel_release()?;
        let kmi_info = kmi::parse_release(&release);
        let driver = KsuDriver::open().ok();

        let (probes, parsed_profile, lkm) =
            backends::probe_all(&release, driver.as_ref(), dm_owned);
        let backend = backends::select_backend(&probes, preferred_backend);

        let mut current = parsed_profile.as_ref().map(|p| p.package.clone());
        let profile = match &parsed_profile {
            Some(p) => json!({"status": "available", "primary": p}),
            None => match probes.iter().find(|p| p.id == BackendId::ProcProfile) {
                Some(p) if p.state == backends::ProbeState::Error => {
                    json!({"status": "error", "message": p.detail.as_deref().unwrap_or(p.reason)})
                }
                _ => json!({"status": "absent"}),
            },
        };

        let mut current_appid = None;
        if let Some(drv) = &driver
            && let Ok(appid) = drv.get_manager_appid()
            && appid != KSU_INVALID_APPID
            && (10_000..=19_999).contains(&appid)
        {
            current_appid = Some(appid);
            if current.is_none() {
                let mut matches = apps.iter().filter(|a| a.appid == appid);
                if let Some(app) = matches.next()
                    && matches.next().is_none()
                {
                    current = Some(app.package.clone());
                }
            }
        }

        // If LKM is loaded in multi_sig mode and has an active UID, resolve it too.
        if current.is_none()
            && let Some(st) = &lkm
            && st.loaded
            && st.uid != 0
            && let Some(app) = apps.iter().find(|a| a.uid == st.uid)
        {
            current = Some(app.package.clone());
        }

        let caps = driver.as_ref().and_then(|drv| {
            let (info, has_uapi) = drv.get_info().ok()?;
            Some(KernelCaps {
                ksu_version: info.version,
                uapi_version: has_uapi.then_some(info.uapi_version),
                features_max: info.features,
                flags: info.flags,
                full_version: drv.get_full_version(),
                hook_type: drv.get_hook_type(),
                backend_id: backend,
                lkm_mode: lkm.as_ref().and_then(|s| s.mode),
            })
        });

        Ok(Self {
            apps,
            sdk,
            release,
            kmi: kmi_info,
            caps,
            backend,
            current,
            current_appid,
            profile,
            probes,
            lkm,
            driver,
        })
    }

    pub fn verify_dynamic_manager_owned(&self, dm_owned: Option<&DmOwned>) -> bool {
        let (Some(drv), Some(owned)) = (&self.driver, dm_owned) else {
            return false;
        };
        drv.dynamic_manager_get()
            .is_ok_and(|cur| cur.size == owned.size && cur.hash_str() == Some(owned.hash.as_str()))
    }

    pub fn resolve_target(
        &self,
        package: &str,
        user_id: u32,
        backend_override: Option<BackendId>,
        trusted: &BTreeMap<String, Vec<String>>,
        profiles: &[ForkProfile],
        allow_unknown: bool,
    ) -> Result<(InstalledApp, VerifiedApk, Selection, BackendId)> {
        let backend = match backend_override {
            Some(b) => {
                let probe = self
                    .probes
                    .iter()
                    .find(|p| p.id == b)
                    .context("unknown_backend")?;
                ensure!(probe.state == backends::ProbeState::Ready, probe.reason);
                b
            }
            None => self.backend.context("no_backend")?,
        };

        let other_apps;
        let list = if user_id == 0 {
            &self.apps
        } else {
            other_apps = installed(user_id)?;
            &other_apps
        };

        let app = find_app(list, package)?;
        let apk = app.verify(self.sdk)?;

        let is_known = match_profile(profiles, package, &apk.signer_sha256).is_some();
        let is_local = trusted.get(package) == Some(&apk.signer_sha256);

        if backend == BackendId::ProcProfile && !is_known && !allow_unknown && !is_local {
            bail!("signer_required");
        }
        if !is_known && !is_local && !allow_unknown {
            bail!("registration_required");
        }

        let selection = Selection {
            package: app.package.clone(),
            uid: app.uid,
            user_id: app.user_id,
            signer_sha256: apk.signer_sha256.iter().cloned().collect(),
            backend: backend.as_str().to_owned(),
        };

        Ok((app.clone(), apk, selection, backend))
    }

    pub fn normal_boot_completed(&self) -> Result<bool> {
        let caps = self.caps.as_ref().context("kernel_info_unavailable")?;
        if caps.flags & KSU_GET_INFO_FLAG_LATE_LOAD != 0 {
            return Ok(false);
        }
        let driver = self.driver.as_ref().context("driver_unavailable")?;
        Ok(
            command("/system/bin/getprop", &["sys.boot_completed"])?.trim() == "1"
                && command("/system/bin/getprop", &["persist.sys.safemode"])?.trim() != "1"
                && command("/system/bin/getprop", &["ro.sys.safemode"])?.trim() != "1"
                && !driver.is_safe_mode()?,
        )
    }

    pub fn read_current_package(&self, backend: BackendId) -> Result<Option<String>> {
        match backend {
            BackendId::ProcProfile => {
                let p: PrimaryProfile =
                    parse_profile(&fs::read_to_string(backends::PROC_PROFILE_PATH)?)?;
                Ok(Some(p.package))
            }
            BackendId::DynamicManager => {
                let Some(drv) = &self.driver else {
                    bail!("driver_unavailable");
                };
                if let Ok(appid) = drv.get_manager_appid()
                    && appid != KSU_INVALID_APPID
                    && let Some(app) = self.apps.iter().find(|a| a.appid == appid)
                {
                    return Ok(Some(app.package.clone()));
                }
                Ok(self.current.clone())
            }
            BackendId::DebugParam => {
                let Some(drv) = &self.driver else {
                    bail!("driver_unavailable");
                };
                let appid = drv.get_manager_appid()?;
                if appid == KSU_INVALID_APPID {
                    return Ok(None);
                }
                Ok(self
                    .apps
                    .iter()
                    .find(|a| a.appid == appid)
                    .map(|a| a.package.clone()))
            }
            BackendId::CompanionLkm => {
                if let Some(st) = backends::read_lkm_status(&self.release)
                    && st.loaded
                    && st.uid != 0
                {
                    if let Some(app) = self.apps.iter().find(|a| a.uid == st.uid) {
                        return Ok(Some(app.package.clone()));
                    }
                    let uid_user = st.uid / 100_000;
                    if uid_user != 0
                        && let Ok(user_apps) = installed(uid_user)
                        && let Some(app) = user_apps.iter().find(|a| a.uid == st.uid)
                    {
                        return Ok(Some(app.package.clone()));
                    }
                }
                if let Some(drv) = &self.driver
                    && let Ok(appid) = drv.get_manager_appid()
                    && appid != KSU_INVALID_APPID
                {
                    return Ok(self
                        .apps
                        .iter()
                        .find(|a| a.appid == appid)
                        .map(|a| a.package.clone()));
                }
                Ok(None)
            }
        }
    }

    pub fn apply_selection(
        &self,
        app: &InstalledApp,
        apk: &VerifiedApk,
        backend: BackendId,
        dm_owned: &mut Option<DmOwned>,
    ) -> Result<()> {
        backends::apply_backend(
            backend,
            &ApplyTarget { app, apk },
            &self.release,
            self.driver.as_ref(),
            dm_owned,
        )
    }

    fn installed_selection(&self, selection: &Selection) -> Result<Option<InstalledApp>> {
        let other;
        let apps = if selection.user_id == 0 {
            &self.apps
        } else {
            other = installed(selection.user_id)?;
            &other
        };
        if !apps.iter().any(|a| a.package == selection.package) {
            return Ok(None);
        }
        Ok(Some(find_app(apps, &selection.package)?.clone()))
    }

    fn saved_app(&self, selection: &Selection) -> Result<Option<(InstalledApp, VerifiedApk)>> {
        let Some(app) = self.installed_selection(selection)? else {
            return Ok(None);
        };
        let apk = match app.verify(self.sdk) {
            Ok(apk) => apk,
            Err(e) if e.is::<std::io::Error>() => return Err(e),
            Err(_) => return Ok(None),
        };
        if !selection.signer_sha256.iter().eq(apk.signer_sha256.iter()) {
            return Ok(None);
        }
        Ok(Some((app, apk)))
    }

    pub fn previous_target(
        &self,
        prev: &Selection,
    ) -> Result<Option<(InstalledApp, VerifiedApk, BackendId)>> {
        let backend = BackendId::from_str(&prev.backend)?;
        let probe = self
            .probes
            .iter()
            .find(|p| p.id == backend)
            .context("unknown_backend")?;
        match probe.state {
            backends::ProbeState::Error => bail!(probe.reason),
            backends::ProbeState::Conflict | backends::ProbeState::Unsupported => return Ok(None),
            backends::ProbeState::Ready => {}
        }
        let Some((app, apk)) = self.saved_app(prev)? else {
            return Ok(None);
        };
        if app.uid != prev.uid
            || (backend == BackendId::DynamicManager && !apk.sig_valid_for_ksu)
            || (backend == BackendId::ProcProfile && backends::profile_request(&app).is_err())
        {
            return Ok(None);
        }
        Ok(Some((app, apk, backend)))
    }

    pub fn baseline_app(&self, baseline: &Selection) -> Result<Option<InstalledApp>> {
        let Some(app) = self.installed_selection(baseline)? else {
            return Ok(None);
        };
        let apk = app.verify(self.sdk)?;
        ensure!(
            baseline.signer_sha256.iter().eq(apk.signer_sha256.iter()),
            "identity_changed"
        );
        Ok(Some(app))
    }

    pub fn restore_default(
        &self,
        backend: BackendId,
        baseline: Option<&Selection>,
        dm_owned: &mut Option<DmOwned>,
    ) -> Result<backends::RestoreOutcome> {
        let baseline_app = if let Some(sel) = baseline
            && backends::needs_baseline_lookup(backend)?
        {
            self.baseline_app(sel)?
        } else {
            None
        };
        backends::restore_backend_default(
            backend,
            baseline_app.as_ref(),
            self.driver.as_ref(),
            dm_owned,
        )
    }
}
