//! Per-test sink for the two existing transcript clipboard writes.
use std::cell::RefCell;

type Probe = Box<dyn Fn() -> bool>;

struct Sink {
    toast_at_write: Probe,
    writes: Vec<(String, bool)>,
}

thread_local! {
    static SINK: RefCell<Option<Sink>> = const { RefCell::new(None) };
}

pub(super) fn record(text: &str) -> bool {
    SINK.with(|slot| {
        let mut slot = slot.borrow_mut();
        if let Some(sink) = slot.as_mut() {
            sink.writes.push((text.into(), (sink.toast_at_write)()));
            true
        } else {
            false
        }
    })
}

pub(super) struct Capture;

impl Capture {
    pub fn new(toast_at_write: impl Fn() -> bool + 'static) -> Self {
        SINK.with(|slot| {
            assert!(slot.borrow().is_none());
            slot.replace(Some(Sink {
                toast_at_write: Box::new(toast_at_write),
                writes: Vec::new(),
            }));
        });
        Self
    }

    pub fn take(&self) -> Vec<(String, bool)> {
        SINK.with(|slot| std::mem::take(&mut slot.borrow_mut().as_mut().unwrap().writes))
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        SINK.with(|slot| {
            slot.take();
        });
    }
}
