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

pub(crate) struct Sender<T>(Arc<Queue<T>>);

/// Single consumer. Closing the sender lets the receiver drain queued events.
pub struct Receiver<T>(Arc<Queue<T>>);

pub(crate) fn channel<T>() -> (Sender<T>, Receiver<T>) {
    let q = Arc::new(Queue {
        state: Mutex::new(State {
            pending: VecDeque::new(),
            waker: None,
            closed: false,
        }),
        ready: Condvar::new(),
    });
    (Sender(q.clone()), Receiver(q))
}

impl<T> Sender<T> {
    pub(crate) fn send(&self, event: T) {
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
impl<T> Drop for Sender<T> {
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

impl<T> Receiver<T> {
    /// Wait for the next event on any async executor, including NSH's UI executor.
    pub async fn recv(&mut self) -> Option<T> {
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
    pub fn recv_blocking(&mut self) -> Option<T> {
        let state = self.0.state.lock().unwrap();
        let mut state = self
            .0
            .ready
            .wait_while(state, |s| !s.closed && s.pending.is_empty())
            .unwrap();
        state.pending.pop_front()
    }

    /// Take an event without waiting.
    pub fn try_recv(&mut self) -> Option<T> {
        self.0.state.lock().unwrap().pending.pop_front()
    }
}

impl<T> Drop for Receiver<T> {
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
            tx.send(1);
            assert!(signal.0.load(Ordering::Acquire));
            assert_eq!(next.poll(&mut cx), Poll::Ready(Some(1)));
        }
        tx.send(2);
        drop(tx);
        assert_eq!(rx.recv_blocking(), Some(2));
        assert!(rx.recv_blocking().is_none());
    }
}
