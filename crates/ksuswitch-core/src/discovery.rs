use anyhow::Result;
use apksig::{
    apk::apk_utils_lite::find_zip_sections, internal::zip::zip_utils::parse_zip_central_directory,
    util::FileDataSource,
};
use serde::Serialize;
use std::{collections::BTreeMap, fs, path::Path};

use crate::{
    compat::{
        self, BackendId, CompatInput, CompatLevel, ForkProfile, KernelCaps,
        known_family_by_package, match_profile,
    },
    packages::InstalledApp,
};

fn contains_daemon(path: &Path) -> Result<bool> {
    let apk = FileDataSource::open(path)?;
    let sections = find_zip_sections(&apk)?;
    anyhow::ensure!(
        sections.zip_central_directory_size_bytes() <= 16 * 1024 * 1024,
        "oversized directory"
    );
    let entries = parse_zip_central_directory(&apk, &sections)?;
    Ok(entries.iter().any(|entry| {
        let path = entry.name();
        path.starts_with("lib/") && path.ends_with("/libksud.so") && path.matches('/').count() == 2
    }))
}

pub fn has_daemon(path: &Path) -> Result<bool> {
    if contains_daemon(path)? {
        return Ok(true);
    }
    if path.ends_with("base.apk")
        && let Some(parent) = path.parent()
    {
        for item in fs::read_dir(parent)? {
            let item = item?;
            let name = item.file_name();
            let name = name.to_string_lossy();
            if name.starts_with("split_")
                && name.ends_with(".apk")
                && contains_daemon(&item.path())?
            {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

#[derive(Debug, Serialize)]
pub struct Candidate<'a> {
    #[serde(flatten)]
    pub app: &'a InstalledApp,
    pub current: bool,
    pub family: Option<String>,
    pub evidence: Vec<&'static str>,
    pub signature: &'static str,
    pub compat: CompatLevel,
    pub compat_warnings: Vec<&'static str>,
    pub sig_valid_for_ksu: bool,
    pub shared_uid: bool,
}

fn hints(
    profiles: &[ForkProfile],
    package: &str,
    current: bool,
    daemon: bool,
    local: bool,
) -> Vec<&'static str> {
    let mut hints = Vec::new();
    if current {
        hints.push("current");
    }
    if local {
        hints.push("registered");
    }
    if known_family_by_package(profiles, package).is_some() {
        hints.push("package_match");
    } else if package.to_ascii_lowercase().split('.').any(|part| {
        matches!(
            part,
            "kernelsu"
                | "ksunext"
                | "kernelsunext"
                | "bakasu"
                | "finasu"
                | "sukisu"
                | "resukisu"
                | "mksu"
                | "wildksu"
                | "apatch"
        )
    }) {
        hints.push("package_hint");
    }
    if daemon {
        hints.push("bundled_daemon");
    }
    hints
}

pub fn discover<'a>(
    apps: &'a [InstalledApp],
    current: Option<&str>,
    sdk: i32,
    trusted: &BTreeMap<String, Vec<String>>,
    profiles: &[ForkProfile],
    backend: Option<BackendId>,
    caps: Option<&KernelCaps>,
) -> (Vec<Candidate<'a>>, usize) {
    let mut candidates = Vec::new();
    let mut unreadable = 0;
    for app in apps {
        let is_current = Some(app.package.as_str()) == current;
        let daemon = has_daemon(app.base_apk()).unwrap_or_else(|_| {
            unreadable += 1;
            false
        });
        let local = trusted.get(&app.package);
        let evidence = hints(profiles, &app.package, is_current, daemon, local.is_some());
        if evidence.is_empty() {
            continue;
        }
        let shared_uid = apps
            .iter()
            .any(|a| a.uid == app.uid && a.package != app.package);

        let verified = app.verify(sdk);
        let (signature, matched_profile, verified_ok, sig_valid_for_ksu, locally_registered) =
            match &verified {
                Ok(apk) => {
                    let prof = match_profile(profiles, &app.package, &apk.signer_sha256);
                    let is_local = local == Some(&apk.signer_sha256);
                    let sig_tag = if prof.is_some() {
                        "known"
                    } else if is_local {
                        "local"
                    } else if local.is_some()
                        || known_family_by_package(profiles, &app.package).is_some()
                    {
                        "mismatch"
                    } else {
                        "unknown"
                    };
                    (sig_tag, prof, true, apk.sig_valid_for_ksu, is_local)
                }
                Err(_) => ("failed", None, false, false, false),
            };

        let (compat_level, compat_warnings) = compat::analyze(&CompatInput {
            current: is_current,
            backend,
            caps,
            matched_profile,
            locally_registered,
            verified_ok,
            sig_valid_for_ksu,
            has_daemon: daemon,
            shared_uid,
        });

        let family = matched_profile
            .map(|p| p.name.clone())
            .or_else(|| known_family_by_package(profiles, &app.package).map(str::to_owned));

        candidates.push(Candidate {
            app,
            current: is_current,
            family,
            evidence,
            signature,
            compat: compat_level,
            compat_warnings,
            sig_valid_for_ksu,
            shared_uid,
        });
    }
    candidates.sort_by_key(|c| {
        (
            !c.current,
            !matches!(c.signature, "known" | "local"),
            c.family.is_none(),
        )
    });
    (candidates, unreadable)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::compat::builtin_profiles;

    #[test]
    fn distinguishes_managers_from_related_utilities() {
        let profiles = builtin_profiles();
        assert!(hints(&profiles, "com.example.gallery", false, false, false).is_empty());
        assert!(hints(&profiles, "com.example.kernelsuhelper", false, false, false).is_empty());
        assert!(!hints(&profiles, "com.example.repack", false, true, false).is_empty());
        assert!(!hints(&profiles, "com.example.unknown", true, false, false).is_empty());
        assert!(!hints(&profiles, "com.example.kernelsu", false, false, false).is_empty());
        assert!(!hints(&profiles, "org.example.local", false, false, true).is_empty());
    }
}
