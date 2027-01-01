use std::path::Path;

use anyhow::{Context, Result, ensure};
use apksig::{apk::apk_utils::ApkUtils, apk_verifier::Builder, util::data_sources::DataSources};
use serde::Serialize;
use sha2::{Digest, Sha256};

#[derive(Debug, Clone, Serialize)]
pub struct VerifiedApk {
    pub package: String,
    // Preserve the full 64-bit value in JavaScript clients.
    pub version_code: Option<String>,
    pub verified_schemes: Vec<&'static str>,
    pub signer_sha256: Vec<String>,
    /// DER certificate byte length of the primary v2 signer (required by `dynamic_manager`).
    pub v2_cert_size: Option<u32>,
    /// Lowercase hex SHA-256 of the primary v2 signer certificate.
    pub v2_cert_sha256: Option<String>,
    /// True when verified with v2, has a single signer, and cert size is in KernelSU's accepted range.
    pub sig_valid_for_ksu: bool,
}

pub fn verify(path: &Path, sdk: Option<i32>) -> Result<VerifiedApk> {
    let source = DataSources::open(path).context("open APK")?;
    let manifest = ApkUtils::get_android_manifest(&source)?;
    let mut builder = Builder::new(Box::new(source));
    if let Some(api) = sdk {
        ensure!(api >= 24, "expected Android API level >= 24");
        builder = builder
            .set_min_checked_platform_version(api)
            .set_max_checked_platform_version(api);
    }
    let result = builder
        .build()
        .verify()
        .context("APK verification failed")?;
    ensure!(
        result.is_verified(),
        "invalid APK signature: {:?}",
        result.get_all_errors()
    );
    let certs = result.get_signer_certificates();
    ensure!(!certs.is_empty(), "verified APK has no signers");

    let mut signer_sha256: Vec<String> = certs
        .iter()
        .map(|cert| format!("{:x}", Sha256::digest(cert)))
        .collect();
    signer_sha256.sort_unstable();
    signer_sha256.dedup();

    let v2_ok = result.is_verified_using_v2_scheme();
    let (v2_cert_size, v2_cert_sha256) = if v2_ok && certs.len() == 1 {
        let cert = &certs[0];
        let size = u32::try_from(cert.len()).ok();
        let hash = format!("{:x}", Sha256::digest(cert));
        (size, Some(hash))
    } else {
        (None, None)
    };

    let sig_valid_for_ksu =
        v2_ok && certs.len() == 1 && v2_cert_size.is_some_and(|sz| (0x100..=0x1000).contains(&sz));

    let verified_schemes = [
        ("v1", result.is_verified_using_v1_scheme()),
        ("v2", v2_ok),
        ("v3", result.is_verified_using_v3_scheme()),
        ("v3.1", result.is_verified_using_v31_scheme()),
    ]
    .into_iter()
    .filter_map(|(name, used)| used.then_some(name))
    .collect();

    Ok(VerifiedApk {
        package: ApkUtils::get_package_name_from_binary_android_manifest(&manifest)?
            .context("missing package name")?,
        version_code: ApkUtils::get_long_version_code_from_binary_android_manifest(&manifest)
            .ok()
            .map(|v| v.to_string()),
        verified_schemes,
        signer_sha256,
        v2_cert_size,
        v2_cert_sha256,
        sig_valid_for_ksu,
    })
}
