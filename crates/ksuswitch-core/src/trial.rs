//! Trial policy only. The caller owns the clock, persistence, and backend readback.

use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

pub const DEFAULT_TRIAL_SECS: u64 = 30;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Selection {
    pub package: String,
    pub uid: u32,
    pub user_id: u32,
    pub signer_sha256: BTreeSet<String>,
    pub backend: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Trial {
    id: String,
    boot_id: String,
    deadline_ms: u64,
    previous: Option<Selection>,
    target: Selection,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Decision {
    Pending,
    Confirm(Selection),
    RestorePrevious(Selection),
    RestoreDefault,
    RecoveryRequired,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PreviousStatus {
    Valid,
    Invalid,
    Unknown,
}

impl Trial {
    pub fn id(&self) -> &str {
        &self.id
    }

    pub fn target(&self) -> &Selection {
        &self.target
    }

    pub fn previous(&self) -> Option<&Selection> {
        self.previous.as_ref()
    }

    pub fn remaining_ms(&self, boot_id: &str, now_ms: u64) -> u64 {
        if self.boot_id == boot_id {
            self.deadline_ms.saturating_sub(now_ms)
        } else {
            0
        }
    }

    pub fn start(
        id: String,
        boot_id: String,
        now_ms: u64,
        duration_ms: u64,
        previous: Option<Selection>,
        target: Selection,
    ) -> Result<Self> {
        ensure!(
            !id.is_empty() && !boot_id.is_empty(),
            "missing trial or boot ID"
        );
        ensure!(!target.signer_sha256.is_empty(), "missing target identity");
        ensure!(duration_ms > 0, "invalid trial duration");
        let deadline_ms = now_ms
            .checked_add(duration_ms)
            .ok_or_else(|| anyhow::anyhow!("invalid trial time"))?;
        Ok(Self {
            id,
            boot_id,
            deadline_ms,
            previous,
            target,
        })
    }

    pub fn check(&self, boot_id: &str, now_ms: u64, previous: PreviousStatus) -> Decision {
        if boot_id == self.boot_id && now_ms < self.deadline_ms {
            Decision::Pending
        } else {
            self.rollback(previous)
        }
    }

    pub fn rollback(&self, previous: PreviousStatus) -> Decision {
        match (&self.previous, previous) {
            (None, _) | (_, PreviousStatus::Invalid) => Decision::RestoreDefault,
            (Some(old), PreviousStatus::Valid) => Decision::RestorePrevious(old.clone()),
            (Some(_), PreviousStatus::Unknown) => Decision::RecoveryRequired,
        }
    }

    pub fn confirm(
        &self,
        id: &str,
        boot_id: &str,
        now_ms: u64,
        observed: &Selection,
        previous: PreviousStatus,
    ) -> Result<Decision> {
        ensure!(id == self.id, "stale trial ID");
        let decision = self.check(boot_id, now_ms, previous);
        if decision != Decision::Pending {
            return Ok(decision);
        }
        if *observed != self.target {
            return Ok(self.rollback(previous));
        }
        Ok(Decision::Confirm(self.target.clone()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn selection(package: &str) -> Selection {
        Selection {
            package: package.into(),
            uid: 10123,
            user_id: 0,
            signer_sha256: ["a".repeat(64)].into(),
            backend: "companion_lkm".into(),
        }
    }

    fn trial(old: Option<Selection>) -> Trial {
        Trial::start(
            "trial".into(),
            "boot".into(),
            1000,
            DEFAULT_TRIAL_SECS * 1000,
            old,
            selection("b"),
        )
        .unwrap()
    }

    #[test]
    fn timeout_and_reboot_restore_the_last_valid_choice() {
        let pending = trial(Some(selection("a")));
        assert_eq!(
            pending.check("boot", 30999, PreviousStatus::Valid),
            Decision::Pending
        );
        for (boot, now) in [("boot", 31000), ("next", 5)] {
            assert_eq!(
                pending.check(boot, now, PreviousStatus::Valid),
                Decision::RestorePrevious(selection("a"))
            );
            assert_eq!(
                pending.check(boot, now, PreviousStatus::Invalid),
                Decision::RestoreDefault
            );
            assert_eq!(
                pending.check(boot, now, PreviousStatus::Unknown),
                Decision::RecoveryRequired
            );
        }
        assert_eq!(
            trial(None).check("boot", 32000, PreviousStatus::Unknown),
            Decision::RestoreDefault
        );
    }

    #[test]
    fn confirmation_requires_current_trial_and_exact_identity() {
        let pending = trial(None);
        let confirm = |id, now, app: &Selection| {
            pending.confirm(id, "boot", now, app, PreviousStatus::Invalid)
        };
        let mut observed = selection("b");
        assert!(confirm("old", 2000, &observed).is_err());
        assert_eq!(
            confirm("trial", 2000, &observed).unwrap(),
            Decision::Confirm(observed.clone())
        );
        assert_eq!(
            confirm("trial", 31000, &observed).unwrap(),
            Decision::RestoreDefault
        );
        observed.signer_sha256.insert("b".repeat(64));
        assert_eq!(
            confirm("trial", 2000, &observed).unwrap(),
            Decision::RestoreDefault
        );
    }
}
