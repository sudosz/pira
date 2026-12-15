//! A metadata-only, opt-in drive candidate list. Finding never selects a device.
use crate::workspace::{Page, Workspace};
use gpui::{AppContext, Context};
use pira_core::smart::{self, ListedDevice, ProbeError};

const PAGE_SIZE: usize = 6;

#[derive(Default)]
pub struct Discovery {
    epoch: u64,
    worker: Option<u64>,
    pub result: Option<Result<Vec<ListedDevice>, ProbeError>>,
    pub open: bool,
    pub page: usize,
}

impl Discovery {
    pub fn pending(&self) -> bool {
        self.worker.is_some()
    }

    fn start(&mut self) -> Option<u64> {
        if self.pending() {
            return None;
        }
        self.result = None;
        self.open = true;
        self.page = 0;
        self.worker = Some(self.epoch);
        Some(self.epoch)
    }

    fn finish(&mut self, epoch: u64, result: Result<Vec<ListedDevice>, ProbeError>) {
        if self.worker != Some(epoch) {
            return;
        }
        self.worker = None;
        if self.epoch == epoch {
            self.result = Some(result);
        }
    }

    pub fn leave(&mut self) {
        self.epoch = self.epoch.wrapping_add(1);
        self.open = false;
        self.result = None;
        self.page = 0;
    }

    pub fn pages(&self) -> usize {
        self.result
            .as_ref()
            .and_then(|result| result.as_ref().ok())
            .map_or(0, |devices| devices.len().div_ceil(PAGE_SIZE))
    }

    pub fn visible(&self) -> &[ListedDevice] {
        if !self.open {
            return &[];
        }
        let devices = self.result.as_ref().and_then(|result| result.as_ref().ok());
        devices.map_or(&[], |devices| {
            let first = self.page * PAGE_SIZE;
            let end = (first + PAGE_SIZE).min(devices.len());
            devices.get(first..end).unwrap_or_default()
        })
    }

    pub fn change_page(&mut self, direction: isize) {
        self.page = self
            .page
            .saturating_add_signed(direction)
            .min(self.pages().saturating_sub(1));
    }
}

impl Workspace {
    pub fn find_smart_devices(&mut self, cx: &mut Context<Self>) {
        if self.page != Page::Health {
            return;
        }
        let Some(epoch) = self.smart_discovery.start() else {
            return;
        };
        let lookup = cx.background_spawn(async { smart::list_devices() });
        cx.spawn(async move |weak, cx| {
            let result = lookup.await;
            let _ = weak.update(cx, |this, cx| {
                this.smart_discovery.finish(epoch, result);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn review_found_smart_device(
        &mut self,
        device: &ListedDevice,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.page != Page::Health
            || self.smart_review.pending()
            || !self.smart_discovery.visible().contains(device)
        {
            return false;
        }
        let Some(path) = device.path.to_str() else {
            return false;
        };
        if smart::device_kind(&device.path) != Ok(device.kind) {
            return false;
        }
        self.smart_input
            .update(cx, |input, cx| input.set_exact_line(path, cx));
        self.review_smart_target(cx);
        self.smart_discovery.open = false;
        cx.notify();
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pira_core::smart::DeviceKind;

    fn simulated_device(index: usize) -> ListedDevice {
        ListedDevice {
            path: format!("/dev/nvme{index}").into(),
            kind: DeviceKind::Nvme,
        }
    }

    #[test]
    fn discovery_requires_a_request_and_keeps_only_current_candidates() {
        let mut discovery = Discovery::default();
        assert!(!discovery.open);
        assert!(discovery.visible().is_empty());
        let old = discovery.start().unwrap();
        assert!(discovery.pending());
        assert!(discovery.start().is_none());
        discovery.leave();
        assert!(discovery.start().is_none());
        discovery.finish(old, Ok(vec![simulated_device(0)]));
        assert!(discovery.result.is_none());

        let current = discovery.start().unwrap();
        discovery.finish(current, Ok(vec![simulated_device(1)]));
        assert_eq!(discovery.visible(), [simulated_device(1)]);
        discovery.open = false;
        assert!(discovery.visible().is_empty());
        discovery.open = true;
        assert_eq!(discovery.visible(), [simulated_device(1)]);
    }

    #[test]
    fn candidate_pages_are_bounded_and_reset_on_refresh() {
        let mut discovery = Discovery::default();
        let first = discovery.start().unwrap();
        discovery.finish(first, Ok((0..8).map(simulated_device).collect()));
        assert_eq!(discovery.pages(), 2);
        assert_eq!(discovery.visible().len(), 6);
        discovery.change_page(1);
        assert_eq!(
            discovery.visible(),
            [simulated_device(6), simulated_device(7)]
        );
        discovery.change_page(1);
        assert_eq!(discovery.page, 1);
        let next = discovery.start().unwrap();
        assert_eq!(discovery.page, 0);
        assert!(discovery.visible().is_empty());
        discovery.finish(next, Ok(Vec::new()));
        assert_eq!(discovery.pages(), 0);
    }
}
