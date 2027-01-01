//! GKI KMI extraction from `uname -r` and matching prebuilt `ksu_mgr_switch-<kmi>.ko`.

use serde::Serialize;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct KmiInfo {
    pub release: String,
    pub kmi: Option<String>,
    pub candidates: Vec<String>,
}

/// Parse an Android GKI `uname -r` string into candidate KMI tags ordered from most specific
/// (e.g. `android17-6.18-kg5`) to base KMI (`android17-6.18`).
pub fn parse_release(release: &str) -> KmiInfo {
    let trimmed = release.trim();
    let mut parts = trimmed.split('-');
    let Some(ver) = parts.next() else {
        return KmiInfo {
            release: trimmed.to_owned(),
            kmi: None,
            candidates: Vec::new(),
        };
    };

    let mut ver_nums = ver.split('.');
    let major_minor = match (ver_nums.next(), ver_nums.next()) {
        (Some(maj), Some(min))
            if !maj.is_empty()
                && !min.is_empty()
                && maj.chars().all(|c| c.is_ascii_digit())
                && min.chars().all(|c| c.is_ascii_digit()) =>
        {
            format!("{maj}.{min}")
        }
        _ => {
            return KmiInfo {
                release: trimmed.to_owned(),
                kmi: None,
                candidates: Vec::new(),
            };
        }
    };

    let android = parts.next().filter(|s| {
        s.starts_with("android") && s[7..].chars().all(|c| c.is_ascii_digit()) && s.len() > 7
    });

    let Some(android) = android else {
        return KmiInfo {
            release: trimmed.to_owned(),
            kmi: None,
            candidates: Vec::new(),
        };
    };

    let base_kmi = format!("{android}-{major_minor}");
    let mut candidates = Vec::new();

    // Generation-split KMIs (e.g. 6.18.2-android17-5-... -> android17-6.18-kg5)
    if let Some(gen_part) = parts.next()
        && !gen_part.is_empty()
        && gen_part.chars().all(|c| c.is_ascii_digit())
    {
        candidates.push(format!("{base_kmi}-kg{gen_part}"));
    }

    candidates.push(base_kmi.clone());

    KmiInfo {
        release: trimmed.to_owned(),
        kmi: Some(base_kmi),
        candidates,
    }
}

/// Find the best matching companion LKM `.ko` in `ko_dir`.
/// Search order:
/// 1. `ksu_mgr_switch-<exact-release>.ko`
/// 2. `ksu_mgr_switch-<kmi-candidate>.ko` (most specific first, e.g. `-kg6`, then base KMI)
/// 3. `ksu_mgr_switch.ko` (custom single-device build)
pub fn find_matching_ko(ko_dir: &Path, release: &str) -> Option<(PathBuf, String)> {
    let info = parse_release(release);
    let exact = ko_dir.join(format!("ksu_mgr_switch-{}.ko", info.release));
    if exact.is_file() {
        return Some((exact, info.release));
    }
    for cand in &info.candidates {
        let path = ko_dir.join(format!("ksu_mgr_switch-{cand}.ko"));
        if path.is_file() {
            return Some((path, cand.clone()));
        }
    }
    let generic = ko_dir.join("ksu_mgr_switch.ko");
    if generic.is_file() {
        return Some((generic, "custom".to_owned()));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_standard_and_generation_split_gki_releases() {
        let r1 = parse_release("6.6.56-android15-8-g123456789abc-ab12345");
        assert_eq!(r1.kmi.as_deref(), Some("android15-6.6"));
        assert_eq!(r1.candidates, vec!["android15-6.6-kg8", "android15-6.6"]);

        let r2 = parse_release("5.10.209-android12-9-00001-gdeadbeef");
        assert_eq!(r2.kmi.as_deref(), Some("android12-5.10"));
        assert_eq!(r2.candidates, vec!["android12-5.10-kg9", "android12-5.10"]);

        let r3 = parse_release("6.18.0-android17-5-gabcdef");
        assert_eq!(r3.kmi.as_deref(), Some("android17-6.18"));
        assert_eq!(r3.candidates, vec!["android17-6.18-kg5", "android17-6.18"]);

        let r4 = parse_release("6.12.20-android16-0-maybe-dirty");
        assert_eq!(r4.kmi.as_deref(), Some("android16-6.12"));
        assert_eq!(r4.candidates, vec!["android16-6.12-kg0", "android16-6.12"]);

        let non_gki = parse_release("5.4.147-lineageos-g1234567");
        assert_eq!(non_gki.kmi, None);
        assert!(non_gki.candidates.is_empty());
    }
}
