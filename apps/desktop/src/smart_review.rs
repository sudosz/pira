//! Explicit, one-device SMART review. The desktop never probes on entry or edit.
use crate::workspace::{Page, Workspace};
use gpui::{AppContext, Context};
use pira_core::smart::{self, DeviceKind, Facts, ListedDevice, ProbeError};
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
    system_nvme: bool,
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
    pub sharing_options_open: bool,
    pub drive_options_open: bool,
    pub device: Option<Device>,
    pub selection_error: Option<ProbeError>,
    pub result: Option<Result<Facts, ProbeError>>,
    listed: Option<ListedDevice>,
    // Session-only; never reused across a new inventory or for a manual path.
    previous: Vec<(ListedDevice, Result<Facts, ProbeError>)>,
}

impl Review {
    fn edit(&mut self, draft: &str) -> bool {
        let draft = draft.trim();
        if draft == self.draft {
            return false;
        }
        self.remember_current();
        self.draft = draft.to_owned();
        self.invalidate();
        true
    }

    fn remember_current(&mut self) {
        if let (Some(disk), Some(result)) = (self.listed.take(), self.result.take()) {
            self.previous.retain(|(known, _)| known.path != disk.path);
            self.previous.push((disk, result));
        }
    }

    pub fn previous_for(&self, disk: &ListedDevice) -> Option<&Result<Facts, ProbeError>> {
        self.previous
            .iter()
            .find_map(|(known, result)| (known == disk).then_some(result))
    }

    pub fn select_listed(&mut self, disk: &ListedDevice) -> bool {
        if self.pending() || self.live.active() {
            return false;
        }
        let Some(path) = disk.path.to_str() else {
            return false;
        };
        self.remember_current();
        self.invalidate();
        self.draft = path.to_owned();
        self.device = Some(Device {
            path: disk.path.clone(),
            kind: disk.kind,
        });
        self.listed = Some(disk.clone());
        if let Some(index) = self.previous.iter().position(|(known, _)| known == disk) {
            self.result = Some(self.previous.swap_remove(index).1);
        }
        true
    }

    pub fn reset_inventory(&mut self) {
        self.previous.clear();
        self.invalidate();
    }

    fn invalidate(&mut self) {
        self.stop_live();
        self.revision = self.revision.wrapping_add(1);
        self.device = None;
        self.listed = None;
        self.sharing_options_open = false;
        self.drive_options_open = false;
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
        !self.pending() && !self.live.active() && self.device.is_some()
    }

    // Called only by the explicitly labelled Check disk action. Selection and
    // navigation never call it, and no approval is saved for subsequent checks.
    fn begin(&mut self) -> Option<ReadRequest> {
        if !self.can_read() {
            return None;
        }
        let device = self.device.clone()?;
        self.result = None;
        self.reading = Some(self.revision);
        Some(ReadRequest {
            revision: self.revision,
            system_nvme: device.kind == DeviceKind::Nvme,
            device,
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

    pub fn toggle_smart_drive_options(&mut self, cx: &mut Context<Self>) {
        if self.page == Page::Health && self.smart_review.device.is_some() {
            self.smart_review.drive_options_open = !self.smart_review.drive_options_open;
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

    pub fn read_smart(&mut self, cx: &mut Context<Self>) -> bool {
        if self.page != Page::Health {
            return false;
        }
        self.edit_smart_target(cx);
        let Some(request) = self.smart_review.begin() else {
            return false;
        };
        self.smart_review.system_pending = request.system_nvme;
        let revision = request.revision;
        let probe = cx.background_spawn(async move {
            if request.system_nvme {
                match smart::refresh_desktop_nvme(&request.device.path, true) {
                    // These outcomes occur before an interactive device check. Do not
                    // retry a cancelled, denied, timed-out, or unconfirmed query.
                    Err(ProbeError::SystemReaderUnavailable | ProbeError::UnsupportedDevice) => {
                        smart::read_desktop_device(&request.device.path, true)
                    }
                    result => result,
                }
            } else {
                // Direct ATA follows its standby guard; a one-shot is not wake consent.
                smart::read_desktop_device(&request.device.path, false)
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
    fn one_button_checks_only_the_selected_drive_and_does_not_start_live_mode() {
        let mut review = Review::default();
        review.edit("/dev/nvme17");
        assert!(review.begin().is_none());
        review.review();
        assert!(review.can_read());
        assert!(!review.pending(), "selection alone is not a read");
        let request = review.begin().unwrap();
        assert!(request.system_nvme);
        assert_eq!(request.device.path, Path::new("/dev/nvme17"));
        assert_eq!(review.live, LiveState::Off);
        assert!(review.begin().is_none(), "cannot overlap a check");
        review.finish(request.revision, Err(ProbeError::SystemCheckUnconfirmed));
        assert!(review.can_read());
        assert!(!review.pending(), "a refusal never queues a retry");
        assert_eq!(review.result, Some(Err(ProbeError::SystemCheckUnconfirmed)));

        review.edit("/dev/sda");
        review.review();
        let request = review.begin().unwrap();
        assert!(!request.system_nvme, "SATA uses the one-shot standby guard");
        assert_eq!(request.device.path, Path::new("/dev/sda"));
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
        let hdd = ListedDevice {
            path: "/dev/sda".into(),
            kind: DeviceKind::Sata,
            model: None,
            capacity_bytes: None,
            rotational: Some(true),
        };
        assert!(
            !review.select_listed(&hdd),
            "do not silently stop another disk’s live session"
        );
        assert_eq!(review.live, LiveState::Running);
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
        assert!(!first.system_nvme);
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
    fn changing_the_drive_closes_sharing_options_without_starting_a_check() {
        let mut review = Review::default();
        review.edit("/dev/nvme17");
        review.review();
        review.sharing_options_open = true;
        review.drive_options_open = true;
        review.edit("/dev/nvme18");
        assert!(!review.sharing_options_open);
        assert!(!review.drive_options_open);
        assert!(!review.pending());
        assert!(!review.status_sharing());
    }

    #[test]
    fn listed_disk_results_survive_switches_without_crossing_inventory_boundaries() {
        let fixture = |path: &str, kind| ListedDevice {
            path: path.into(),
            kind,
            model: Some(path.to_owned()),
            capacity_bytes: None,
            rotational: None,
        };
        let mut review = Review::default();
        let ssd = fixture("/dev/nvme17", DeviceKind::Nvme);
        let hdd = fixture("/dev/sda", DeviceKind::Sata);
        let sample = Facts {
            verdict: smart::Verdict::Passed,
            temperature_celsius: Some(41),
            power_on_hours: Some(72),
            nvme_percentage_used: Some(5),
            nvme_available_spare_percent: None,
            nvme_media_errors: None,
            nvme_critical_warning_bits: None,
            reported_command_errors: false,
            temperature_only: false,
            cached_at_unix: None,
            refreshed_by_udisks: false,
        };
        assert!(review.select_listed(&ssd));
        let req = review.begin().unwrap();
        review.finish(req.revision, Ok(sample));
        assert!(review.select_listed(&hdd));
        let req = review.begin().unwrap();
        assert!(!review.select_listed(&ssd));
        assert!(
            matches!(review.previous_for(&ssd), Some(Ok(facts)) if facts.temperature_celsius == Some(41))
        );
        review.finish(req.revision, Err(ProbeError::Sleeping));
        let other = ListedDevice {
            model: Some("replacement".into()),
            ..ssd.clone()
        };
        assert!(review.previous_for(&other).is_none());
        assert!(review.select_listed(&ssd));
        assert!(
            matches!(review.result, Some(Ok(ref facts)) if facts.nvme_percentage_used == Some(5))
        );
        assert_eq!(review.previous_for(&hdd), Some(&Err(ProbeError::Sleeping)));
        assert!(!review.pending());
        review.reset_inventory();
        assert!(review.previous_for(&hdd).is_none());
        assert!(review.select_listed(&ssd));
        assert!(review.result.is_none());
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
