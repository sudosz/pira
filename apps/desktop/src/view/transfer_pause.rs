//! An in-memory pause between completed file attempts, never at a byte offset.
use pira_core::transfer::{CopyPhase, CopyProgress};
use std::sync::{
    Condvar, Mutex,
    atomic::{AtomicBool, Ordering},
};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum PauseState {
    #[default]
    Running,
    Requested,
    Paused,
}

#[derive(Default)]
pub(super) struct CopyPause {
    state: Mutex<PauseState>,
    changed: Condvar,
}

impl CopyPause {
    pub(super) fn state(&self) -> PauseState {
        *self.state.lock().unwrap_or_else(|error| error.into_inner())
    }

    pub(super) fn toggle(&self, cancel: &AtomicBool) {
        let mut state = self.state.lock().unwrap_or_else(|error| error.into_inner());
        if cancel.load(Ordering::Relaxed) {
            return;
        }
        *state = match *state {
            PauseState::Running => PauseState::Requested,
            PauseState::Requested | PauseState::Paused => PauseState::Running,
        };
        self.changed.notify_all();
    }

    pub(super) fn cancel(&self, cancel: &AtomicBool) {
        // The condition and its update share the mutex: cancel cannot notify
        // in the gap between the worker's condition check and its wait.
        let _state = self.state.lock().unwrap_or_else(|error| error.into_inner());
        cancel.store(true, Ordering::Relaxed);
        self.changed.notify_all();
    }

    pub(super) fn checkpoint(&self, progress: CopyProgress, cancel: &AtomicBool) {
        if progress.phase != CopyPhase::Finished || progress.index + 1 >= progress.total {
            return;
        }
        let mut state = self.state.lock().unwrap_or_else(|error| error.into_inner());
        if *state != PauseState::Requested || cancel.load(Ordering::Relaxed) {
            return;
        }
        // CopyJob emits Finished only after staging has been cleaned up or the
        // verified destination has been published. The next source isn't open.
        *state = PauseState::Paused;
        let _state = self
            .changed
            .wait_while(state, |state| {
                *state == PauseState::Paused && !cancel.load(Ordering::Relaxed)
            })
            .unwrap_or_else(|error| error.into_inner());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pira_core::transfer::{CopyJob, CopyStatus};
    use std::{fs, path::Path, sync::mpsc, thread, time::Duration};

    fn two_files(root: &Path) -> CopyJob {
        let target = root.join("target");
        fs::create_dir(&target).unwrap();
        let sources = [root.join("first"), root.join("second")];
        fs::write(&sources[0], b"first").unwrap();
        fs::write(&sources[1], b"second").unwrap();
        CopyJob::review(&sources, &target).unwrap()
    }

    fn wait_for_pause(gate: &CopyPause) -> bool {
        let deadline = std::time::Instant::now() + Duration::from_secs(2);
        while gate.state() != PauseState::Paused && std::time::Instant::now() < deadline {
            thread::sleep(Duration::from_millis(1));
        }
        gate.state() == PauseState::Paused
    }

    #[test]
    fn pause_lets_the_first_file_commit_but_never_opens_the_second_until_resume() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let job = two_files(&root);
        let gate = CopyPause::default();
        let cancel = AtomicBool::new(false);
        gate.toggle(&cancel);
        thread::scope(|scope| {
            let (send, receive) = mpsc::channel();
            let gate = &gate;
            let cancel = &cancel;
            let worker = scope.spawn(move || {
                job.execute(cancel, |progress| {
                    if progress.phase == CopyPhase::Finished && progress.index == 0 {
                        send.send(()).unwrap();
                    }
                    gate.checkpoint(progress, cancel);
                })
            });
            let result = receive.recv_timeout(Duration::from_secs(2)).map(|()| {
                let was_paused = wait_for_pause(gate);
                let target = root.join("target");
                let first = fs::read(target.join("first"));
                let second = fs::symlink_metadata(target.join("second"));
                (was_paused, first, second)
            });
            // Unblock before making any assertions so failures cannot hang.
            gate.toggle(cancel);
            assert!(worker.join().unwrap().is_complete());
            let (was_paused, first, second) = result.unwrap();
            assert!(was_paused);
            assert_eq!(first.unwrap(), b"first");
            assert_eq!(second.unwrap_err().kind(), std::io::ErrorKind::NotFound);
            assert_eq!(fs::read(root.join("target/second")).unwrap(), b"second");
        });
    }

    #[test]
    fn cancelling_at_a_file_boundary_wakes_the_worker_without_removing_verified_files() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let job = two_files(&root);
        let gate = CopyPause::default();
        let cancel = AtomicBool::new(false);
        gate.toggle(&cancel);
        thread::scope(|scope| {
            let (send, receive) = mpsc::channel();
            let gate = &gate;
            let cancel = &cancel;
            let worker = scope.spawn(move || {
                job.execute(cancel, |progress| {
                    if progress.phase == CopyPhase::Finished && progress.index == 0 {
                        send.send(()).unwrap();
                    }
                    gate.checkpoint(progress, cancel);
                })
            });
            let ready = receive.recv_timeout(Duration::from_secs(2));
            let was_paused = ready.is_ok() && wait_for_pause(gate);
            gate.cancel(cancel);
            let report = worker.join().unwrap();
            ready.unwrap();
            assert!(was_paused);
            assert_eq!(report.files[0].status, CopyStatus::Copied);
            assert_eq!(report.files[1].status, CopyStatus::Cancelled);
            assert_eq!(fs::read(root.join("target/first")).unwrap(), b"first");
            assert!(!root.join("target/second").exists());
            assert_eq!(fs::read(root.join("second")).unwrap(), b"second");
        });
    }

    #[test]
    fn the_last_finished_file_never_waits_for_a_pending_pause() {
        let gate = CopyPause::default();
        let cancel = AtomicBool::new(false);
        gate.toggle(&cancel);
        thread::scope(|scope| {
            let (send, receive) = mpsc::channel();
            let gate = &gate;
            let cancel = &cancel;
            let worker = scope.spawn(move || {
                gate.checkpoint(
                    CopyProgress {
                        index: 1,
                        total: 2,
                        phase: CopyPhase::Finished,
                        bytes: 42,
                        total_bytes: 42,
                    },
                    cancel,
                );
                send.send(gate.state() == PauseState::Requested).unwrap();
            });
            let returned = receive.recv_timeout(Duration::from_secs(2));
            gate.cancel(cancel);
            worker.join().unwrap();
            assert!(returned.unwrap());
        });
    }
}
