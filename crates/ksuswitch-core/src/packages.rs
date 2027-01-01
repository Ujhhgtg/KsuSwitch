use std::path::PathBuf;

use anyhow::{Context, Result, ensure};
use serde::Serialize;

use crate::apk::{self, VerifiedApk};

const USER_RANGE: u32 = 100_000;

#[derive(Debug, Clone, Serialize)]
pub struct InstalledApp {
    pub package: String,
    pub user_id: u32,
    pub uid: u32,
    pub appid: u32,
    pub version_code: String,
    #[serde(skip)]
    base_apk: PathBuf,
}

impl InstalledApp {
    pub fn base_apk(&self) -> &std::path::Path {
        &self.base_apk
    }

    pub fn verify(&self, sdk: i32) -> Result<VerifiedApk> {
        let verified = apk::verify(&self.base_apk, Some(sdk))?;
        ensure!(
            self.package == verified.package
                && Some(&self.version_code) == verified.version_code.as_ref(),
            "APK identity differs from package manager data, refresh the list"
        );
        Ok(verified)
    }
}

// The randomized install directory can contain '='. The final '=' precedes the package.
fn parse_line(line: &str, user_id: u32) -> Result<Option<InstalledApp>> {
    let mut fields = line
        .strip_prefix("package:")
        .context("missing package prefix")?
        .split_ascii_whitespace();
    let (path, package) = fields
        .next()
        .and_then(|v| v.rsplit_once('='))
        .context("missing APK path")?;
    ensure!(
        path.starts_with('/') && path.ends_with(".apk") && !package.is_empty(),
        "invalid package record"
    );
    let mut uid = None;
    let mut version = None;
    for field in fields {
        if let Some(value) = field.strip_prefix("uid:") {
            uid = Some(value.parse::<u32>()?);
        } else if let Some(value) = field.strip_prefix("versionCode:") {
            version = Some(value.parse::<u64>()?);
        }
    }
    let uid = uid.context("missing uid")?;
    ensure!(
        uid / USER_RANGE == user_id,
        "unexpected Android user in package list"
    );
    let appid = uid % USER_RANGE;
    if !(10_000..=19_999).contains(&appid) {
        return Ok(None);
    }
    Ok(Some(InstalledApp {
        package: package.to_owned(),
        user_id,
        uid,
        appid,
        version_code: version.context("missing versionCode")?.to_string(),
        base_apk: path.into(),
    }))
}

pub fn parse_list(text: &str, user_id: u32) -> Result<Vec<InstalledApp>> {
    let mut apps = Vec::new();
    for (index, line) in text.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        if let Some(app) =
            parse_line(line, user_id).with_context(|| format!("package list line {}", index + 1))?
        {
            apps.push(app);
        }
    }
    apps.sort_unstable_by(|a, b| a.package.cmp(&b.package));
    Ok(apps)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_randomized_paths_and_preserves_shared_uids() {
        let text =
            "package:/data/app/~~a==/x==/base.apk=com.b versionCode:9007199254740993 uid:1010007
package:/data/app/y/base.apk=com.a uid:1010007 versionCode:42
package:/system/app/Foo.apk=com.system uid:1001000 versionCode:17";
        let apps = parse_list(text, 10).unwrap();
        assert_eq!(apps.len(), 2);
        assert_eq!(apps[0].package, "com.a");
        assert_eq!(apps[1].appid, 10007);
        assert_eq!(apps[1].version_code, "9007199254740993");
        assert_eq!(
            apps[1].base_apk.to_str().unwrap(),
            "/data/app/~~a==/x==/base.apk"
        );
        assert!(parse_list(text, 0).is_err());
    }

    #[test]
    fn malformed_rows_are_not_reported_as_empty_lists() {
        assert!(parse_list("Error: user not found", 0).is_err());
        assert!(parse_list("package:/data/app/base.apk=com.x uid:10002", 0).is_err());
    }
}
