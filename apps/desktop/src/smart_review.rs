//! Explicit, one-device SMART review. The desktop never probes on entry or edit.
use crate::workspace::{Page, Workspace};
use gpui::{AppContext, Context};
use pira_core::smart::{self, DeviceKind, Facts, ProbeError};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

const LIVE_INTERVAL: Duration = Duration::from_secs(60);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LiveState {
    #[default]
    Off,
    Starting,
    Running,
    Paused,
}

impl LiveState {
    pub fn active(self) -> bool {
        matches!(self, Self::Starting | Self::Running)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Device {
    pub path: PathBuf,
    pub kind: DeviceKind,
}

#[derive(Debug)]
struct ReadRequest {
    revision: u64,
    device: Device,
    allow_wake: bool,
}

#[derive(Default)]
pub struct Review {
    draft: String,
    revision: u64,
    reading: Option<u64>,
    pub system_pending: bool,
    pub live: LiveState,
    live_epoch: u64,
    #[cfg(target_os = "linux")]
    status_publisher: Option<pira_core::health_status::Publisher>,
    pub status_sharing_failed: bool,
    pub check_options_open: bool,
    pub sharing_options_open: bool,
    pub device: Option<Device>,
    pub allow_wake: bool,
    pub selection_error: Option<ProbeError>,
    pub result: Option<Result<Facts, ProbeError>>,
}

impl Review {
    fn edit(&mut self, draft: &str) -> bool {
        let draft = draft.trim();
        if draft == self.draft {
            return false;
        }
        self.draft = draft.to_owned();
        self.invalidate();
        true
    }

    pub fn invalidate(&mut self) {
        self.stop_live();
        self.revision = self.revision.wrapping_add(1);
        self.device = None;
        self.allow_wake = false;
        self.check_options_open = false;
        self.sharing_options_open = false;
        self.selection_error = None;
        self.result = None;
        // Do not start another provider while a discarded check is draining.
    }

    pub fn pending(&self) -> bool {
        self.reading.is_some()
    }

    fn review(&mut self) {
        if self.pending() || self.draft.is_empty() {
            return;
        }
        self.invalidate();
        let path = Path::new(&self.draft);
        match smart::device_kind(path) {
            Ok(kind) => {
                self.device = Some(Device {
                    path: path.to_owned(),
                    kind,
                })
            }
            Err(error) => self.selection_error = Some(error),
        }
    }

    pub fn can_read(&self) -> bool {
        !self.pending()
            && !self.live.active()
            && self
                .device
                .as_ref()
                .is_some_and(|device| device.kind == DeviceKind::Sata || self.allow_wake)
    }

    pub fn can_read_with_system(&self) -> bool {
        cfg!(target_os = "linux")
            && !self.pending()
            && !self.live.active()
            && self.allow_wake
            && self
                .device
                .as_ref()
                .is_some_and(|device| device.kind == DeviceKind::Nvme)
    }

    fn toggle_consent(&mut self) {
        if !self.pending()
            && !self.live.active()
            && self
                .device
                .as_ref()
                .is_some_and(|device| device.kind == DeviceKind::Nvme)
        {
            self.allow_wake = !self.allow_wake;
        }
    }

    fn begin(&mut self) -> Option<ReadRequest> {
        if !self.can_read() {
            return None;
        }
        let device = self.device.clone()?;
        let allow_wake = device.kind == DeviceKind::Nvme && self.allow_wake;
        self.allow_wake = false;
        self.check_options_open = false;
        self.result = None;
        self.reading = Some(self.revision);
        Some(ReadRequest {
            revision: self.revision,
            device,
            allow_wake,
        })
    }

    pub fn can_start_live(&self) -> bool {
        cfg!(target_os = "linux")
            && !self.pending()
            && !self.live.active()
            && self
                .device
                .as_ref()
                .is_some_and(|device| device.kind == DeviceKind::Nvme)
    }

    fn start_live(&mut self) -> Option<(u64, u64, PathBuf)> {
        if !self.can_start_live() {
            return None;
        }
        let path = self.device.as_ref()?.path.clone();
        self.live_epoch = self.live_epoch.wrapping_add(1);
        self.live = LiveState::Starting;
        self.allow_wake = false;
        self.reading = Some(self.revision);
        self.system_pending = true;
        Some((self.live_epoch, self.revision, path))
    }

    fn stop_live(&mut self) {
        self.live_epoch = self.live_epoch.wrapping_add(1);
        self.live = LiveState::Off;
        self.sharing_options_open = false;
        self.clear_status_sharing();
    }

    pub fn status_sharing(&self) -> bool {
        #[cfg(target_os = "linux")]
        return self.status_publisher.is_some();
        #[cfg(not(target_os = "linux"))]
        false
    }

    fn clear_status_sharing(&mut self) {
        #[cfg(target_os = "linux")]
        {
            self.status_publisher = None;
        }
        self.status_sharing_failed = false;
    }

    fn toggle_status_sharing(&mut self) {
        #[cfg(target_os = "linux")]
        {
            if self.live != LiveState::Running || self.status_sharing() {
                self.clear_status_sharing();
                return;
            }
            if let Some(Ok(facts)) = &self.result {
                match pira_core::health_status::Publisher::start().and_then(|publisher| {
                    publisher.publish(facts)?;
                    Ok(publisher)
                }) {
                    Ok(publisher) => {
                        self.status_publisher = Some(publisher);
                        self.status_sharing_failed = false;
                    }
                    Err(_) => self.status_sharing_failed = true,
                }
            }
        }
    }

    fn begin_live_poll(&mut self, epoch: u64) -> Option<u64> {
        if self.live != LiveState::Running || self.live_epoch != epoch || self.pending() {
            return None;
        }
        self.reading = Some(self.revision);
        Some(self.revision)
    }

    fn finish_live(
        &mut self,
        epoch: u64,
        revision: u64,
        result: Result<Facts, ProbeError>,
    ) -> bool {
        if self.reading != Some(revision) {
            return false;
        }
        self.reading = None;
        self.system_pending = false;
        if self.revision != revision || self.live_epoch != epoch || !self.live.active() {
            return false;
        }
        match result {
            Ok(facts) => {
                #[cfg(target_os = "linux")]
                if self
                    .status_publisher
                    .as_ref()
                    .is_some_and(|publisher| publisher.publish(&facts).is_err())
                {
                    self.clear_status_sharing();
                    self.status_sharing_failed = true;
                }
                self.result = Some(Ok(facts));
                self.live = LiveState::Running;
                true
            }
            Err(error) => {
                // Keep the last reading and mark the session paused, not a bad disk.
                if !matches!(self.result, Some(Ok(_))) {
                    self.result = Some(Err(error));
                }
                self.live = LiveState::Paused;
                self.clear_status_sharing();
                false
            }
        }
    }

    fn finish(&mut self, revision: u64, result: Result<Facts, ProbeError>) {
        if self.reading != Some(revision) {
            return;
        }
        self.reading = None;
        self.system_pending = false;
        if self.revision == revision {
            self.result = Some(result);
        }
    }
}

impl Workspace {
    pub fn edit_smart_target(&mut self, cx: &mut Context<Self>) {
        let draft = self.smart_input.read(cx).query();
        if self.smart_review.edit(draft) {
            cx.notify();
        }
    }

    pub fn review_smart_target(&mut self, cx: &mut Context<Self>) {
        if self.page == Page::Health {
            self.edit_smart_target(cx);
            self.smart_review.review();
            cx.notify();
        }
    }

    pub fn toggle_smart_wake(&mut self, cx: &mut Context<Self>) {
        if self.page == Page::Health {
            self.edit_smart_target(cx);
            self.smart_review.toggle_consent();
            cx.notify();
        }
    }

    pub fn read_smart(&mut self, cx: &mut Context<Self>) -> bool {
        self.run_smart(false, cx)
    }

    pub fn read_smart_with_system(&mut self, cx: &mut Context<Self>) -> bool {
        self.run_smart(true, cx)
    }

    pub fn start_smart_live(&mut self, cx: &mut Context<Self>) {
        if self.page != Page::Health {
            return;
        }
        self.edit_smart_target(cx);
        let Some((epoch, revision, path)) = self.smart_review.start_live() else {
            return;
        };
        // This is the only click on the live path that can request authorization.
        // The button explicitly covers possible wake-ups during this live session.
        let job =
            cx.background_spawn(async move { smart::start_desktop_nvme_monitor(&path, true) });
        cx.spawn(async move |weak, cx| {
            let (facts, monitor) = match job.await {
                Ok((facts, monitor)) => (Ok(facts), Some(Arc::new(monitor))),
                Err(error) => (Err(error), None),
            };
            let _ = weak.update(cx, |this, cx| {
                let running = this.smart_review.finish_live(epoch, revision, facts);
                if this.page == Page::Health
                    && running
                    && let Some(monitor) = monitor
                {
                    this.schedule_smart_live(epoch, monitor, cx);
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn toggle_smart_check_options(&mut self, cx: &mut Context<Self>) {
        if self.page == Page::Health && !self.smart_review.pending() {
            self.smart_review.check_options_open = !self.smart_review.check_options_open;
            cx.notify();
        }
    }

    pub fn toggle_smart_sharing_options(&mut self, cx: &mut Context<Self>) {
        if self.page == Page::Health {
            self.smart_review.sharing_options_open = !(self.smart_review.sharing_options_open
                || self.smart_review.status_sharing_failed);
            self.smart_review.status_sharing_failed = false;
            cx.notify();
        }
    }

    pub fn toggle_smart_status_sharing(&mut self, cx: &mut Context<Self>) {
        if self.page == Page::Health {
            self.smart_review.toggle_status_sharing();
            cx.notify();
        }
    }

    pub fn stop_smart_live(&mut self, cx: &mut Context<Self>) {
        self.smart_review.stop_live();
        cx.notify();
    }

    fn schedule_smart_live(
        &mut self,
        epoch: u64,
        monitor: Arc<smart::DesktopNvmeMonitor>,
        cx: &mut Context<Self>,
    ) {
        let timer = cx.background_executor().timer(LIVE_INTERVAL);
        cx.spawn(async move |weak, cx| {
            timer.await;
            let _ = weak.update(cx, |this, cx| {
                if this.page != Page::Health {
                    return;
                }
                let Some(revision) = this.smart_review.begin_live_poll(epoch) else {
                    return;
                };
                let worker_monitor = Arc::clone(&monitor);
                let job = cx.background_spawn(async move { worker_monitor.poll() });
                cx.spawn(async move |weak, cx| {
                    let facts = job.await;
                    let _ = weak.update(cx, |this, cx| {
                        let running = this.smart_review.finish_live(epoch, revision, facts);
                        if this.page == Page::Health && running {
                            this.schedule_smart_live(epoch, monitor, cx);
                        }
                        cx.notify();
                    });
                })
                .detach();
                cx.notify();
            });
        })
        .detach();
    }

    fn run_smart(&mut self, system: bool, cx: &mut Context<Self>) -> bool {
        if self.page != Page::Health {
            return false;
        }
        self.edit_smart_target(cx);
        if system && !self.smart_review.can_read_with_system() {
            return false;
        }
        let Some(request) = self.smart_review.begin() else {
            return false;
        };
        self.smart_review.system_pending = system;
        let revision = request.revision;
        let probe = cx.background_spawn(async move {
            if system {
                smart::refresh_desktop_nvme(&request.device.path, request.allow_wake)
            } else {
                smart::read_desktop_device(&request.device.path, request.allow_wake)
            }
        });
        cx.spawn(async move |weak, cx| {
            let result = probe.await;
            let _ = weak.update(cx, |this, cx| {
                this.smart_review.finish(revision, result);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cannot_read_from_new_input_before_explicit_review_and_one_shot_nvme_consent() {
        let mut review = Review::default();
        assert!(review.edit("/dev/nvme17"));
        assert!(review.begin().is_none());
        review.review();
        assert_eq!(review.device.as_ref().unwrap().kind, DeviceKind::Nvme);
        assert!(review.begin().is_none());
        review.toggle_consent();
        let request = review.begin().unwrap();
        assert!(request.allow_wake);
        assert!(!review.allow_wake);
        assert!(review.begin().is_none());
        review.finish(request.revision, Err(ProbeError::PermissionDenied));
        assert!(
            review.begin().is_none(),
            "a second check needs separate consent"
        );
        assert_eq!(
            review.result.as_ref().unwrap().as_ref().unwrap_err(),
            &ProbeError::PermissionDenied
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn system_nvme_check_only_enables_with_unspent_wake_consent() {
        let mut review = Review::default();
        review.edit("/dev/nvme17");
        review.review();
        assert!(!review.can_read_with_system());
        review.toggle_consent();
        assert!(review.can_read_with_system());
        let request = review.begin().unwrap();
        assert!(!review.can_read_with_system());
        review.finish(request.revision, Err(ProbeError::SystemCheckUnconfirmed));
        assert!(!review.can_read_with_system());

        review.edit("/dev/sda");
        review.review();
        review.toggle_consent();
        assert!(!review.can_read_with_system());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn live_needs_its_own_opt_in_and_does_not_retry_after_failure_or_stop() {
        let mut review = Review::default();
        review.edit("/dev/nvme17");
        review.review();
        assert!(review.begin_live_poll(0).is_none());
        let (epoch, rev, _) = review.start_live().unwrap();
        assert!(review.begin_live_poll(epoch).is_none());
        assert!(!review.finish_live(epoch, rev, Err(ProbeError::SystemCheckUnconfirmed)));
        assert_eq!(review.live, LiveState::Paused);
        assert!(review.begin_live_poll(epoch).is_none());

        let (epoch, rev, _) = review.start_live().unwrap();
        // A confirmed live result comes from UDisks, not the smartctl JSON parser.
        let sample = || {
            Ok(Facts {
                verdict: smart::Verdict::Passed,
                temperature_celsius: Some(43),
                power_on_hours: Some(128),
                nvme_percentage_used: Some(2),
                nvme_available_spare_percent: Some(100),
                nvme_media_errors: Some(0),
                nvme_critical_warning_bits: None,
                reported_command_errors: false,
                temperature_only: false,
                cached_at_unix: Some(1_800_000_000),
                refreshed_by_udisks: true,
            })
        };
        assert!(review.finish_live(epoch, rev, sample()));
        assert!(review.begin_live_poll(epoch).is_some());
        assert!(!review.finish_live(epoch, rev, Err(ProbeError::SystemCheckUnconfirmed)));
        assert!(matches!(review.result, Some(Ok(_))));
        assert_eq!(review.live, LiveState::Paused);

        let (epoch, rev, _) = review.start_live().unwrap();
        review.stop_live();
        assert!(!review.finish_live(epoch, rev, sample()));
        assert!(review.begin_live_poll(epoch).is_none());
        assert!(!review.pending());
    }

    #[test]
    fn changing_target_or_page_discards_old_check_without_parallel_read() {
        let mut review = Review::default();
        review.edit("/dev/sda");
        review.review();
        let first = review.begin().unwrap();
        assert!(!first.allow_wake);
        review.edit("/dev/sdb");
        assert!(review.device.is_none());
        review.review();
        assert!(review.begin().is_none());
        review.finish(first.revision, Err(ProbeError::Sleeping));
        assert!(review.result.is_none());
        review.review();
        let second = review.begin().unwrap();
        review.invalidate(); // the page was left
        review.finish(second.revision, Err(ProbeError::PermissionDenied));
        assert!(review.result.is_none());
        assert!(
            review.begin().is_none(),
            "a returning user must review the target again"
        );
    }

    #[test]
    fn changing_the_drive_closes_advanced_options_and_clears_consent() {
        let mut review = Review::default();
        review.edit("/dev/nvme17");
        review.review();
        review.check_options_open = true;
        review.sharing_options_open = true;
        review.toggle_consent();
        assert!(review.allow_wake);
        review.edit("/dev/nvme18");
        assert!(!review.check_options_open);
        assert!(!review.sharing_options_open);
        assert!(!review.allow_wake);
        assert!(!review.status_sharing());
    }

    #[test]
    fn unsupported_device_is_not_reviewed_or_probed() {
        let mut review = Review::default();
        for input in [
            "/dev/sda1",
            "/dev/nvme0n1",
            "/dev/disk/by-id/drive",
            "/dev//sda",
        ] {
            review.edit(input);
            review.review();
            assert!(review.selection_error.is_some());
            assert!(review.device.is_none());
            assert!(review.begin().is_none());
        }
    }
}
