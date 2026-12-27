use super::TrayEvent;
use std::{
    collections::VecDeque,
    future::poll_fn,
    sync::{Arc, Condvar, Mutex},
    task::{Poll, Waker},
};

struct State<T> {
    pending: VecDeque<T>,
    waker: Option<Waker>,
    closed: bool,
}

struct Queue<T> {
    state: Mutex<State<T>>,
    ready: Condvar,
}

pub(super) struct Sender<Id>(Arc<Queue<TrayEvent<Id>>>);

/// Single consumer of tray events. Dropping the tray closes the stream after queued events.
pub struct TrayReceiver<Id = String>(Arc<Queue<TrayEvent<Id>>>);

pub(super) fn channel<Id>() -> (Sender<Id>, TrayReceiver<Id>) {
    let q = Arc::new(Queue {
        state: Mutex::new(State {
            pending: VecDeque::new(),
            waker: None,
            closed: false,
        }),
        ready: Condvar::new(),
    });
    (Sender(q.clone()), TrayReceiver(q))
}

impl<Id> Sender<Id> {
    pub(super) fn send(&self, event: TrayEvent<Id>) {
        let wake = {
            let mut state = self.0.state.lock().unwrap();
            if state.closed {
                return;
            }
            state.pending.push_back(event);
            state.waker.take()
        };
        self.0.ready.notify_one();
        if let Some(w) = wake {
            w.wake();
        }
    }
}
impl<Id> Drop for Sender<Id> {
    fn drop(&mut self) {
        let wake = {
            let mut state = self.0.state.lock().unwrap();
            state.closed = true;
            state.waker.take()
        };
        self.0.ready.notify_all();
        if let Some(w) = wake {
            w.wake();
        }
    }
}

impl<Id> TrayReceiver<Id> {
    /// Wait for the next event on any async executor, including NSH's UI executor.
    pub async fn recv(&mut self) -> Option<TrayEvent<Id>> {
        poll_fn(|cx| {
            let mut state = self.0.state.lock().unwrap();
            if state.closed || !state.pending.is_empty() {
                Poll::Ready(state.pending.pop_front())
            } else {
                state.waker = Some(cx.waker().clone());
                Poll::Pending
            }
        })
        .await
    }

    /// Wait on a worker or CLI thread. Use `recv` in an async application.
    pub fn recv_blocking(&mut self) -> Option<TrayEvent<Id>> {
        let state = self.0.state.lock().unwrap();
        let mut state = self
            .0
            .ready
            .wait_while(state, |s| !s.closed && s.pending.is_empty())
            .unwrap();
        state.pending.pop_front()
    }

    /// Take an event without waiting.
    pub fn try_recv(&mut self) -> Option<TrayEvent<Id>> {
        self.0.state.lock().unwrap().pending.pop_front()
    }
}

impl<Id> Drop for TrayReceiver<Id> {
    fn drop(&mut self) {
        let mut state = self.0.state.lock().unwrap();
        state.closed = true;
        let wake = state.waker.take();
        let pending = std::mem::take(&mut state.pending);
        drop(state);
        drop((wake, pending));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        future::Future,
        pin::pin,
        sync::atomic::{AtomicBool, Ordering},
        task::{Context, Wake},
    };
    #[test]
    fn async_wakes_and_drains_before_close() {
        struct Signal(AtomicBool);
        impl Wake for Signal {
            fn wake(self: Arc<Self>) {
                self.0.store(true, Ordering::Release);
            }
        }
        let signal = Arc::new(Signal(AtomicBool::new(false)));
        let waker = Waker::from(signal.clone());
        let mut cx = Context::from_waker(&waker);
        let (tx, mut rx) = channel::<u32>();
        {
            let mut next = pin!(rx.recv());
            assert!(next.as_mut().poll(&mut cx).is_pending());
            tx.send(TrayEvent::MenuAction(1));
            assert!(signal.0.load(Ordering::Acquire));
            assert_eq!(
                next.poll(&mut cx),
                Poll::Ready(Some(TrayEvent::MenuAction(1)))
            );
        }
        tx.send(TrayEvent::MenuAction(2));
        drop(tx);
        assert_eq!(rx.recv_blocking(), Some(TrayEvent::MenuAction(2)));
        assert!(rx.recv_blocking().is_none());
    }
}
