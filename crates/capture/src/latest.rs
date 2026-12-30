//! One pending frame. An idle stream retains its last image for keyframe requests.
use crate::{CaptureError, CapturedFrame};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

#[derive(Default)]
struct State {
    frame: Option<CapturedFrame>,
    spare: Option<Arc<Vec<u8>>>,
    stopped: bool,
}

#[derive(Default)]
pub(crate) struct Latest {
    state: Mutex<State>,
    ready: Condvar,
}

impl Latest {
    pub fn buffer(&self) -> Vec<u8> {
        let spare = self.state.lock().unwrap().spare.take();
        let mut buf = spare.and_then(Arc::into_inner).unwrap_or_default();
        buf.clear();
        buf
    }

    pub fn publish(&self, frame: CapturedFrame) {
        let mut state = self.state.lock().unwrap();
        if state.stopped {
            return;
        }
        let old = state.frame.replace(frame);
        let discarded = std::mem::replace(&mut state.spare, old.map(|f| f.data));
        drop(state);
        self.ready.notify_one();
        drop(discarded);
    }

    pub fn stop(&self) {
        self.state.lock().unwrap().stopped = true;
        self.ready.notify_all();
    }

    pub fn read(
        &self,
        first_timeout: Duration,
        timeout: Duration,
    ) -> Result<CapturedFrame, CaptureError> {
        let state = self.state.lock().unwrap();
        let timeout = if state.frame.is_none() {
            first_timeout
        } else {
            timeout
        };
        self.wait(state, timeout)
    }

    fn wait(
        &self,
        state: std::sync::MutexGuard<'_, State>,
        timeout: Duration,
    ) -> Result<CapturedFrame, CaptureError> {
        let (mut state, _) = self
            .ready
            .wait_timeout_while(state, timeout, |s| {
                !s.stopped && s.frame.as_ref().is_none_or(|f| !f.changed)
            })
            .unwrap();
        if state.stopped {
            return Err(CaptureError::Backend("ScreenCaptureKit stopped".into()));
        }
        let frame = state.frame.as_mut().ok_or_else(|| {
            CaptureError::Backend("timed out waiting for first ScreenCaptureKit frame".into())
        })?;
        let result = frame.clone();
        frame.changed = false;
        Ok(result)
    }
}

#[test]
fn latest_wakes_reuses_and_stops() {
    let slot = Arc::new(Latest::default());
    assert!(slot.read(Duration::ZERO, Duration::ZERO).is_err());
    let frame = |n| CapturedFrame {
        width: 1,
        height: 1,
        stride: 4,
        pixel_format: neardesk_protocol::PixelFormat::Bgra,
        timestamp_us: n,
        changed: true,
        data: Arc::new(vec![0; 4]),
    };
    slot.publish(frame(1));
    slot.publish(frame(2));
    assert!(slot.buffer().capacity() >= 4);
    let fresh = slot.read(Duration::ZERO, Duration::ZERO).unwrap();
    assert!(fresh.changed);
    assert_eq!(fresh.timestamp_us, 2);
    assert!(!slot.read(Duration::ZERO, Duration::ZERO).unwrap().changed);
    let reader = |s: Arc<Latest>| {
        let (entered, ready) = std::sync::mpsc::channel();
        let (result, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let state = s.state.lock().unwrap();
            entered.send(()).unwrap();
            result.send(s.wait(state, Duration::from_secs(5))).unwrap();
        });
        ready.recv().unwrap();
        // Publishing or stopping now acquires the same mutex only once the
        // reader has actually entered the condition-variable wait.
        rx
    };
    let waiting = reader(slot.clone());
    {
        let _guard = slot.state.lock().unwrap();
        slot.ready.notify_all();
    }
    assert!(waiting.recv_timeout(Duration::from_millis(20)).is_err());
    slot.publish(frame(3));
    assert_eq!(
        waiting
            .recv_timeout(Duration::from_secs(1))
            .unwrap()
            .unwrap()
            .timestamp_us,
        3
    );
    let waiting = reader(slot.clone());
    slot.stop();
    slot.publish(frame(4));
    assert!(
        waiting
            .recv_timeout(Duration::from_secs(1))
            .unwrap()
            .is_err()
    );
}
