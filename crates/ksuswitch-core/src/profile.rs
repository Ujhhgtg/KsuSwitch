use anyhow::{Result, ensure};
use serde::Serialize;

#[derive(Debug, Serialize)]
pub struct PrimaryProfile {
    pub package: String,
    pub profile: String,
    pub version_code: u32,
    pub feature_max: u32,
}

pub fn parse_profile(text: &str) -> Result<PrimaryProfile> {
    let fields: Vec<_> = text.split_ascii_whitespace().collect();
    ensure!(
        fields.len() >= 4 && text.trim().lines().count() == 1,
        "unrecognized primary profile"
    );
    let end = fields.len();
    Ok(PrimaryProfile {
        package: fields[0].into(),
        profile: fields[1..end - 2].join(" "),
        version_code: fields[end - 2].parse()?,
        feature_max: fields[end - 1].parse()?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_only_the_known_layout() {
        let profile = parse_profile("org.example.app standard 1200 9\n").unwrap();
        assert_eq!(profile.feature_max, 9);
        assert!(parse_profile("org.example.app standard 7").is_err());
        assert!(parse_profile("org.example.app standard unknown 1").is_err());
    }
}
