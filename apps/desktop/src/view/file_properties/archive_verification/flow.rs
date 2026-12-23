//! Pure request identity and two-step approval state.
use pira_core::zip_inventory::{Member, Verification};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Expected {
    pub index: usize,
    pub name: String,
    pub method: u16,
    pub compressed: u64,
    pub uncompressed: u64,
}
impl Expected {
    pub fn from_member(member: &Member) -> Option<Self> {
        Some(Self {
            index: member.index,
            name: member.name.clone()?,
            method: member.compression_method,
            compressed: member.declared_compressed_bytes,
            uncompressed: member.declared_uncompressed_bytes,
        })
    }
    fn matches(&self, report: &Verification) -> bool {
        self.index == report.member_index
            && self.name == report.name
            && self.method == report.compression_method
            && self.compressed == report.declared_compressed_bytes
            && self.uncompressed == report.declared_uncompressed_bytes
            && report.local_headers_checked
            && !report.archive_integrity_verified
            && !report.extraction_authorized
    }
}

#[derive(Default)]
pub(super) enum Stage {
    #[default]
    Idle,
    Running {
        expected: Expected,
        token: Arc<AtomicBool>,
        approval: Option<String>,
    },
    Reviewed {
        expected: Expected,
        report: Verification,
    },
    Finished {
        expected: Expected,
        result: Result<Verification, &'static str>,
    },
}
impl Stage {
    pub fn expected(&self) -> Option<&Expected> {
        match self {
            Self::Idle => None,
            Self::Running { expected, .. }
            | Self::Reviewed { expected, .. }
            | Self::Finished { expected, .. } => Some(expected),
        }
    }
    pub fn begin(&mut self, expected: Expected) -> Option<Arc<AtomicBool>> {
        if !matches!(self, Self::Idle) {
            return None;
        }
        let token = Arc::new(AtomicBool::new(false));
        *self = Self::Running {
            expected,
            token: token.clone(),
            approval: None,
        };
        Some(token)
    }
    pub fn approve(&mut self) -> Option<(usize, String, Arc<AtomicBool>)> {
        let Self::Reviewed { expected, report } = self else {
            return None;
        };
        let (index, approval) = (expected.index, report.approval.clone());
        let token = Arc::new(AtomicBool::new(false));
        *self = Self::Running {
            expected: expected.clone(),
            token: token.clone(),
            approval: Some(approval.clone()),
        };
        Some((index, approval, token))
    }
    pub fn finish(&mut self, token: &Arc<AtomicBool>, result: Result<Verification, &'static str>) {
        let Self::Running {
            expected,
            token: active,
            approval,
        } = self
        else {
            return;
        };
        if !Arc::ptr_eq(active, token) || token.load(Ordering::Relaxed) {
            return;
        }
        let expected = expected.clone();
        *self = match result {
            Ok(report)
                if expected.matches(&report)
                    && approval.is_none()
                    && report.mode == "zip32_single_member_review"
                    && !report.payload_read
                    && report.member_verified.is_none()
                    && report.actual_crc32.is_none()
                    && report.actual_uncompressed_bytes.is_none()
                    && report.approval.len() == 64 =>
            {
                Self::Reviewed { expected, report }
            }
            Ok(report)
                if expected.matches(&report)
                    && approval.as_ref() == Some(&report.approval)
                    && report.mode == "zip32_single_member_crc32"
                    && report.member_verified.is_some()
                    && report.actual_crc32.is_some()
                    && report.actual_uncompressed_bytes.is_some() =>
            {
                Self::Finished {
                    expected,
                    result: Ok(report),
                }
            }
            Ok(_) => Self::Finished {
                expected,
                result: Err(
                    "Returned member metadata did not match the reviewed scope. No result is shown.",
                ),
            },
            Err(message) => Self::Finished {
                expected,
                result: Err(message),
            },
        };
    }
    pub fn cancel(&mut self) {
        if let Self::Running { token, .. } = self {
            token.store(true, Ordering::Relaxed);
        }
        *self = Self::Idle;
    }
}
impl Drop for Stage {
    fn drop(&mut self) {
        if let Self::Running { token, .. } = self {
            token.store(true, Ordering::Relaxed);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn expected(index: usize) -> Expected {
        Expected {
            index,
            name: "sample".into(),
            method: 0,
            compressed: 3,
            uncompressed: 3,
        }
    }
    fn report(index: usize, verified: Option<bool>) -> Verification {
        Verification {
            mode: if verified.is_some() {
                "zip32_single_member_crc32"
            } else {
                "zip32_single_member_review"
            },
            member_index: index,
            name: "sample".into(),
            compression_method: 0,
            declared_compressed_bytes: 3,
            declared_uncompressed_bytes: 3,
            declared_crc32: "352441c2".into(),
            approval: "a".repeat(64),
            local_headers_checked: true,
            payload_read: verified.is_some(),
            actual_uncompressed_bytes: verified.map(|_| 3),
            actual_crc32: verified.map(|_| "352441c2".into()),
            member_verified: verified,
            archive_integrity_verified: false,
            extraction_authorized: false,
        }
    }
    #[test]
    fn exact_review_approval_and_cancel_late_completion() {
        let mut state = Stage::Idle;
        assert!(state.approve().is_none());
        let old = state.begin(expected(0)).unwrap();
        state.cancel();
        assert!(old.load(Ordering::Relaxed));
        let token = state.begin(expected(1)).unwrap();
        state.finish(&old, Ok(report(0, None)));
        assert!(matches!(state, Stage::Running { .. }));
        state.finish(&token, Ok(report(1, None)));
        let (index, approval, token) = state.approve().unwrap();
        assert_eq!(index, 1);
        assert_eq!(approval, "a".repeat(64));
        state.finish(&token, Ok(report(1, Some(false))));
        assert!(
            matches!(state,Stage::Finished {result:Ok(ref value),..} if value.member_verified==Some(false))
        );
        state.cancel();
        assert!(matches!(state, Stage::Idle));
        let token = state.begin(expected(0)).unwrap();
        state.finish(&token, Ok(report(1, None)));
        assert!(matches!(state, Stage::Finished { result: Err(_), .. }));
    }
}
