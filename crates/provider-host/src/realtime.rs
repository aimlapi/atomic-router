//! Realtime sessions (P5, D58, D83, D100, D124): a host-created inbound
//! `stream<list<u8>>` passed in `invocation.inbound`, the module's
//! `session-handle.outbound` piped into a host channel, per-dispatch CPU budget re-arming
//! and committed session seconds.
//!
//! One tokio task owns the wasm store and runs `Store::run_concurrent` for the whole
//! session; the ingress handler talks to it through channels (`send_event` /
//! `next_event`). A single long-lived event loop avoids dropping or re-entering
//! `run_concurrent` mid-session, which made wasmtime 52 trap (`cannot enter component
//! instance`, D124).

use std::path::Path;
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll};
use std::time::Duration;

use wasmtime::component::{Destination, StreamProducer, StreamReader, StreamResult, VecBuffer};
use wasmtime::{Store, StoreContextMut, UpdateDeadline};

use crate::bindings::atomic_router::provider::types as wit;
use crate::host_api::HostState;
use crate::invoke::{ChannelConsumer, provider_error, surface_to_wit};
use crate::{HostError, HostInvocation, ProviderHost};

/// Host-side producer for the realtime inbound stream (`invocation.inbound`): forwards
/// the OpenAI Realtime client events queued by [`RealtimeSession::send_event`] into the
/// guest's stream reads (verbatim bytes, one event per item).
struct InboundProducer {
    rx: tokio::sync::mpsc::UnboundedReceiver<Vec<u8>>,
}

impl<D: 'static> StreamProducer<D> for InboundProducer {
    type Item = Vec<u8>;
    type Buffer = VecBuffer<Vec<u8>>;

    fn poll_produce<'a>(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        _store: StoreContextMut<'a, D>,
        mut destination: Destination<'a, Vec<u8>, VecBuffer<Vec<u8>>>,
        finish: bool,
    ) -> Poll<wasmtime::Result<StreamResult>> {
        if finish {
            return Poll::Ready(Ok(StreamResult::Cancelled));
        }
        let polled = self.get_mut().rx.poll_recv(cx);
        match polled {
            Poll::Ready(Some(item)) => {
                destination.set_buffer(vec![item].into());
                Poll::Ready(Ok(StreamResult::Completed))
            }
            Poll::Ready(None) => Poll::Ready(Ok(StreamResult::Dropped)),
            Poll::Pending => Poll::Pending,
        }
    }
}

/// The outcome of one [`RealtimeSession::next_event`] poll.
#[derive(Debug)]
pub enum RealtimePoll {
    /// One OpenAI Realtime server event from the module (verbatim JSON bytes).
    Event(Vec<u8>),
    /// Nothing arrived within the poll window; the store stays live.
    Pending,
    /// The module's outbound stream ended (peer close).
    Closed,
}

/// One open realtime session: the outbound event channel (module → host), the inbound
/// event channel (host → module), the driver task's shutdown handle and the
/// committed-session clock (D83, D100).
pub struct RealtimeSession {
    outbound: tokio::sync::mpsc::UnboundedReceiver<Option<Vec<u8>>>,
    inbound: tokio::sync::mpsc::UnboundedSender<Vec<u8>>,
    poke: tokio::sync::mpsc::UnboundedSender<()>,
    /// Dropping the sender stops the driver task (and releases the store + pool slot).
    _shutdown: tokio::sync::oneshot::Sender<()>,
    error: Arc<Mutex<Option<String>>>,
    cpu_budget_ms: u64,
    cpu_remaining: Arc<AtomicU64>,
    open_deadline: tokio::time::Instant,
    committed_at: Option<tokio::time::Instant>,
    eof: bool,
}

impl RealtimeSession {
    /// The open attempt's `first_event_ms` instant: it starts at the `invoke` call and
    /// includes pool-queue wait (D100).
    pub fn deadline(&self) -> tokio::time::Instant {
        self.open_deadline
    }

    /// Queues one OpenAI Realtime client event (verbatim JSON) for the module's inbound
    /// stream. A closed session drops the event.
    pub fn send_event(&self, bytes: Vec<u8>) {
        if self.inbound.send(bytes).is_ok() {
            self.refill_cpu_budget();
            let _ = self.poke.send(());
        }
    }

    /// Polls the next OpenAI Realtime server event for at most `wait` (the caller
    /// interleaves socket I/O between polls). `Ok(RealtimePoll::Pending)` means nothing
    /// arrived within the poll window; `Ok(RealtimePoll::Closed)` is the end of the
    /// outbound stream.
    pub async fn next_event(&mut self, wait: Duration) -> Result<RealtimePoll, HostError> {
        if self.eof {
            return Ok(RealtimePoll::Closed);
        }
        match tokio::time::timeout(wait, self.outbound.recv()).await {
            Err(_elapsed) => Ok(RealtimePoll::Pending),
            Ok(Some(Some(item))) => {
                // A dispatch completed: start the next one with a fresh CPU budget (D59, D82).
                self.refill_cpu_budget();
                Ok(RealtimePoll::Event(item))
            }
            Ok(Some(None)) | Ok(None) => {
                self.refill_cpu_budget();
                self.eof = true;
                if let Some(error) = self.error.lock().ok().and_then(|slot| slot.clone()) {
                    return Err(HostError::Trap(error));
                }
                Ok(RealtimePoll::Closed)
            }
        }
    }

    fn refill_cpu_budget(&self) {
        self.cpu_remaining.store(
            crate::engine::cpu_ticks(self.cpu_budget_ms),
            Ordering::Relaxed,
        );
    }

    /// Marks the commit point (the first server event sent to the client); committed
    /// session seconds are measured from here (D83, D100).
    pub fn mark_committed(&mut self) {
        if self.committed_at.is_none() {
            self.committed_at = Some(tokio::time::Instant::now());
        }
    }

    /// Committed session duration in whole seconds (floor; 0 before commit) —
    /// `usage {"measures":{"seconds": N}}` (D83, D100).
    pub fn committed_seconds(&self) -> u64 {
        self.committed_at
            .map(|at| at.elapsed().as_secs())
            .unwrap_or(0)
    }
}

/// Arms the per-dispatch CPU budget on `store`: each epoch tick yields to the async
/// executor and counts against `cpu_budget_ms`; the last one traps (D59, D82). The
/// counter is shared with the session so a completed dispatch replenishes it.
fn arm_realtime_cpu_budget(store: &mut Store<HostState>, cpu_budget_ms: u64) -> Arc<AtomicU64> {
    let remaining = Arc::new(AtomicU64::new(crate::engine::cpu_ticks(cpu_budget_ms)));
    let shared = Arc::clone(&remaining);
    store.epoch_deadline_callback(move |_| {
        let left = shared.load(Ordering::Relaxed);
        if left <= 1 {
            Ok(UpdateDeadline::Interrupt)
        } else {
            shared.store(left - 1, Ordering::Relaxed);
            Ok(UpdateDeadline::Yield(1))
        }
    });
    store.set_epoch_deadline(1);
    remaining
}

impl ProviderHost {
    /// Opens one realtime session attempt: invokes the module with `surface = realtime`
    /// and a host-created inbound stream, bounded by `deadline` (`first_event_ms`) from
    /// this call (pool-queue wait included, D100). Returns the session once the module
    /// returned a `session-handle`; the first server event is awaited by the caller.
    pub async fn open_realtime(
        &self,
        plugin_key: &str,
        wasm: &[u8],
        data_dir: &Path,
        hosts: &[String],
        invocation: &HostInvocation,
        deadline: Duration,
    ) -> Result<RealtimeSession, HostError> {
        let open_deadline = tokio::time::Instant::now() + deadline;
        let compiled = self.compile(plugin_key, wasm)?;
        let pre = compiled.pre.clone().ok_or_else(|| {
            HostError::Protocol("component is not typed by the provider contract".to_string())
        })?;
        // D102: the settings snapshot is taken when the invocation starts, before queueing.
        let snapshot = self.settings.snapshot(plugin_key);
        let permit = match tokio::time::timeout_at(open_deadline, self.pool.acquire()).await {
            Ok(permit) => permit,
            Err(_) => return Err(HostError::Timeout),
        };
        let mut store = self.make_store(
            plugin_key,
            hosts,
            data_dir,
            snapshot,
            crate::invoke::CallContext::default(),
        )?;
        let (inbound_tx, inbound_rx) = tokio::sync::mpsc::unbounded_channel::<Vec<u8>>();
        let reader = StreamReader::new(&mut store, InboundProducer { rx: inbound_rx })
            .map_err(|error| HostError::Protocol(format!("create inbound stream: {error}")))?;
        let call = wit::Invocation {
            surface: surface_to_wit(invocation.surface),
            model: invocation.model.clone(),
            entry: invocation.entry.clone(),
            payload: invocation.payload.clone(),
            inbound: Some(reader),
        };
        let outcome = tokio::time::timeout_at(open_deadline, async {
            let bindings = pre
                .instantiate_async(&mut store)
                .await
                .map_err(|error| HostError::Trap(error.to_string()))?;
            let guest = bindings.atomic_router_provider_provider();
            let staged = guest
                .func_invoke()
                .start_call_concurrent(&mut store, (call,))
                .map_err(|error| HostError::Trap(error.to_string()))?;
            let result = store
                .run_concurrent(async |accessor| {
                    let mut call =
                        Box::pin(guest.func_invoke().finish_call_concurrent(accessor, staged));
                    loop {
                        tokio::select! {
                            biased;
                            result = &mut call => break result,
                            _ = tokio::time::sleep(Duration::from_millis(5)) => {}
                        }
                    }
                })
                .await
                .map_err(|error| HostError::Trap(error.to_string()))?;
            let (result,) = result.map_err(|error| HostError::Trap(error.to_string()))?;
            match result {
                Ok(wit::CallResult::Session(handle)) => Ok(handle.outbound),
                Ok(wit::CallResult::Complete(_)) => Err(HostError::Protocol(
                    "realtime invoke returned a complete result".to_string(),
                )),
                Ok(wit::CallResult::Stream(_)) => Err(HostError::Protocol(
                    "realtime invoke returned a stream result".to_string(),
                )),
                Err(error) => Err(provider_error(error)),
            }
        })
        .await;
        let outbound = match outcome {
            Ok(Ok(outbound)) => outbound,
            Ok(Err(error)) => return Err(error),
            Err(_) => return Err(HostError::Timeout),
        };
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel::<Option<Vec<u8>>>();
        outbound
            .pipe(&mut store, ChannelConsumer { tx: Some(tx) })
            .map_err(|error| HostError::Protocol(error.to_string()))?;
        let cpu_remaining = arm_realtime_cpu_budget(&mut store, self.config.cpu_budget_ms);
        let (shutdown_tx, shutdown_rx) = tokio::sync::oneshot::channel::<()>();
        let (poke_tx, mut poke_rx) = tokio::sync::mpsc::unbounded_channel::<()>();
        let error = Arc::new(Mutex::new(None));
        let driver_error = Arc::clone(&error);
        tokio::spawn(async move {
            let outcome = store
                .run_concurrent(async |_accessor| {
                    let mut stop = shutdown_rx;
                    loop {
                        tokio::select! {
                            _ = &mut stop => break,
                            Some(()) = poke_rx.recv() => {}
                        }
                    }
                })
                .await;
            if let Err(error) = outcome
                && let Ok(mut slot) = driver_error.lock()
            {
                *slot = Some(error.to_string());
            }
            drop(store);
            drop(permit);
        });
        Ok(RealtimeSession {
            outbound: rx,
            inbound: inbound_tx,
            poke: poke_tx,
            _shutdown: shutdown_tx,
            error,
            cpu_budget_ms: self.config.cpu_budget_ms,
            cpu_remaining,
            open_deadline,
            committed_at: None,
            eof: false,
        })
    }
}
