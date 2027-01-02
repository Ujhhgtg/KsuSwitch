//! Fork profile database and kernel/manager compatibility analysis.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fmt;
use std::str::FromStr;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BackendId {
    ProcProfile,
    DynamicManager,
    DebugParam,
    CompanionLkm,
}

impl BackendId {
    pub const ALL: [BackendId; 4] = [
        BackendId::ProcProfile,
        BackendId::DynamicManager,
        BackendId::DebugParam,
        BackendId::CompanionLkm,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            BackendId::ProcProfile => "proc_profile",
            BackendId::DynamicManager => "dynamic_manager",
            BackendId::DebugParam => "debug_param",
            BackendId::CompanionLkm => "companion_lkm",
        }
    }
}

impl fmt::Display for BackendId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for BackendId {
    type Err = anyhow::Error;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "proc_profile" => Ok(BackendId::ProcProfile),
            "dynamic_manager" => Ok(BackendId::DynamicManager),
            "debug_param" => Ok(BackendId::DebugParam),
            "companion_lkm" => Ok(BackendId::CompanionLkm),
            _ => anyhow::bail!("unknown_backend"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LkmMode {
    MultiSig,
    SingleAppId,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct KernelCaps {
    pub ksu_version: u32,
    pub uapi_version: Option<u32>,
    pub features_max: u32,
    pub flags: u32,
    pub full_version: Option<String>,
    pub hook_type: Option<String>,
    pub backend_id: Option<BackendId>,
    pub lkm_mode: Option<LkmMode>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CompatLevel {
    Native,
    Compatible,
    VersionMismatch,
    Risky,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ForkProfile {
    pub id: String,
    pub name: String,
    pub package: String,
    pub signer_sha256: String,
    #[serde(default)]
    pub min_ksu_version: Option<u32>,
    #[serde(default)]
    pub min_uapi_version: Option<u32>,
}

pub fn builtin_profiles() -> Vec<ForkProfile> {
    vec![
        ForkProfile {
            id: "kernelsu".into(),
            name: "KernelSU".into(),
            package: "me.weishu.kernelsu".into(),
            signer_sha256: "c371061b19d8c7d7d6133c6a9bafe198fa944e50c1b31c9d8daa8d7f1fc2d2d6"
                .into(),
            min_ksu_version: Some(11000),
            min_uapi_version: None,
        },
        ForkProfile {
            id: "kernelsu_next".into(),
            name: "KernelSU-Next".into(),
            package: "com.rifsxd.ksunext".into(),
            signer_sha256: "79e590113c4c4c0c222978e413a5faa801666957b1212a328e46c00c69821bf7"
                .into(),
            min_ksu_version: Some(12000),
            min_uapi_version: None,
        },
        ForkProfile {
            id: "bakasu".into(),
            name: "BakaSU / ReSukiSU".into(),
            package: "com.resukisu.resukisu".into(),
            signer_sha256: "d3469712b6214462764a1d8d3e5cbe1d6819a0b629791b9f4101867821f1df64"
                .into(),
            min_ksu_version: Some(12000),
            min_uapi_version: None,
        },
        ForkProfile {
            id: "sukisu".into(),
            name: "SukiSU Nova".into(),
            package: "com.sukisu.nova".into(),
            signer_sha256: "947ae944f3de4ed4c21a7e4f7953ecf351bfa2b36239da37a34111ad29993eef"
                .into(),
            min_ksu_version: Some(12000),
            min_uapi_version: None,
        },
        ForkProfile {
            id: "finasu".into(),
            name: "FinaSU".into(),
            package: "me.yuki.fina".into(),
            signer_sha256: "2d89b50aaf1db013c2b6738f973f48b62ea21a3a8d7216bfec3521065d448458"
                .into(),
            min_ksu_version: Some(12000),
            min_uapi_version: Some(5),
        },
        ForkProfile {
            id: "mksu".into(),
            name: "MKSU".into(),
            package: "io.github.a13e300.mksu".into(),
            signer_sha256: "7e0c6d7278a3bb8e364e0fcba95afaf3666cf5ff3c245a3b63c8833bd0445cc4"
                .into(),
            min_ksu_version: Some(11000),
            min_uapi_version: None,
        },
    ]
}

/// Merge built-in profiles with optional external `profiles.json` hints (external entries can add
/// compatibility metadata, never remove built-ins).
pub fn merge_profiles(external: &[ForkProfile]) -> Vec<ForkProfile> {
    let mut map: BTreeMap<(String, String), ForkProfile> = BTreeMap::new();
    for p in builtin_profiles() {
        map.insert((p.package.clone(), p.signer_sha256.clone()), p);
    }
    for p in external {
        map.entry((p.package.clone(), p.signer_sha256.clone()))
            .or_insert_with(|| p.clone());
    }
    map.into_values().collect()
}

pub fn match_profile<'a>(
    profiles: &'a [ForkProfile],
    package: &str,
    signers: &[String],
) -> Option<&'a ForkProfile> {
    if signers.len() != 1 {
        return None;
    }
    let cert = &signers[0];
    profiles
        .iter()
        .find(|p| p.package == package && p.signer_sha256 == *cert)
}

pub fn known_family_by_package<'a>(profiles: &'a [ForkProfile], package: &str) -> Option<&'a str> {
    profiles
        .iter()
        .find(|p| p.package == package)
        .map(|p| p.name.as_str())
}

pub struct CompatInput<'a> {
    pub current: bool,
    pub backend: Option<BackendId>,
    pub caps: Option<&'a KernelCaps>,
    pub matched_profile: Option<&'a ForkProfile>,
    pub locally_registered: bool,
    pub verified_ok: bool,
    pub sig_valid_for_ksu: bool,
    pub has_daemon: bool,
    pub shared_uid: bool,
}

/// Returns `(CompatLevel, warning_codes)`. All warnings are stable i18n keys.
pub fn analyze(input: &CompatInput<'_>) -> (CompatLevel, Vec<&'static str>) {
    let mut warnings = Vec::new();

    if input.shared_uid {
        warnings.push("warn_shared_uid");
    }
    if !input.verified_ok {
        warnings.push("warn_sig_unverified");
        return (CompatLevel::Risky, warnings);
    }
    if !input.sig_valid_for_ksu && input.backend == Some(BackendId::DynamicManager) {
        warnings.push("warn_v2_required");
    }
    if !input.has_daemon && input.matched_profile.is_none() && !input.current {
        warnings.push("warn_no_daemon");
    }

    if let (Some(profile), Some(caps)) = (input.matched_profile, input.caps) {
        if let Some(min_v) = profile.min_ksu_version
            && caps.ksu_version > 0
            && caps.ksu_version < min_v
        {
            warnings.push("warn_version_mismatch");
            return (CompatLevel::VersionMismatch, warnings);
        }
        if let (Some(min_u), Some(actual_u)) = (profile.min_uapi_version, caps.uapi_version)
            && actual_u < min_u
        {
            warnings.push("warn_uapi_mismatch");
            return (CompatLevel::VersionMismatch, warnings);
        }
    }

    if input.matched_profile.is_none() && !input.locally_registered && !input.current {
        warnings.push("warn_unknown_signer");
        return (CompatLevel::Risky, warnings);
    }

    if input.current
        || (input.backend == Some(BackendId::ProcProfile) && input.matched_profile.is_some())
    {
        return (CompatLevel::Native, warnings);
    }

    if input.matched_profile.is_some() || input.locally_registered {
        return (CompatLevel::Compatible, warnings);
    }

    (CompatLevel::Risky, warnings)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn analyzes_native_compatible_mismatch_and_risky() {
        let profiles = builtin_profiles();
        let finasu = profiles.iter().find(|p| p.id == "finasu").unwrap();
        let caps = KernelCaps {
            ksu_version: 12500,
            uapi_version: Some(4),
            features_max: 2,
            flags: 1,
            full_version: None,
            hook_type: None,
            backend_id: Some(BackendId::CompanionLkm),
            lkm_mode: Some(LkmMode::SingleAppId),
        };

        let (lvl, warns) = analyze(&CompatInput {
            current: false,
            backend: Some(BackendId::CompanionLkm),
            caps: Some(&caps),
            matched_profile: Some(finasu),
            locally_registered: false,
            verified_ok: true,
            sig_valid_for_ksu: true,
            has_daemon: true,
            shared_uid: false,
        });
        assert_eq!(lvl, CompatLevel::VersionMismatch);
        assert!(warns.contains(&"warn_uapi_mismatch"));

        let (lvl2, warns2) = analyze(&CompatInput {
            current: false,
            backend: Some(BackendId::CompanionLkm),
            caps: Some(&caps),
            matched_profile: None,
            locally_registered: false,
            verified_ok: true,
            sig_valid_for_ksu: true,
            has_daemon: true,
            shared_uid: false,
        });
        assert_eq!(lvl2, CompatLevel::Risky);
        assert!(warns2.contains(&"warn_unknown_signer"));
    }
}
