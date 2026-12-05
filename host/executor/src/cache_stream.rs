//! Keep a private cache entry only after its reader reaches EOF. A refresh or write
//! can supersede it after the head has already left the executor's running queue.
use super::*;
use std::sync::Weak;

pub(super) struct Pending {
    pub(super) key: Key,
    pub(super) preloads: u16,
    started: Instant,
    requested: Instant,
}

pub(in super::super) struct StreamStore {
    shared: Weak<Shared>,
    entry: Arc<Pending>,
    response: Response,
    keep: bool,
    reservation: Reservation,
}

// Growth is admitted under the cache lock. A dropped reader can return its bytes
// without taking that lock, including when the executor itself drops an outcome.
struct Reservation {
    total: Arc<AtomicUsize>,
    bytes: usize,
}
impl Reservation {
    fn release(&mut self) {
        self.total
            .fetch_sub(std::mem::take(&mut self.bytes), Ordering::Relaxed);
    }
}
impl Drop for Reservation {
    fn drop(&mut self) {
        self.release();
    }
}

impl StreamStore {
    pub(in super::super) fn begin(
        shared: &Arc<Shared>,
        ticket: u64,
        head: &Response,
        redirected: bool,
    ) -> Option<Self> {
        let mut state = shared.state.lock().unwrap();
        let run = state.running.iter_mut().find(|run| run.ticket == ticket)?;
        let requested = run.started;
        let exchange = run.cache_exchange.take()?;
        let State { cache, running, .. } = &mut *state;
        let cache = cache.as_mut()?;
        if !exchange.store
            || exchange.superseded
            || (head.status != 200 && !redirected && !Directives::of(&head.headers).no_store)
        {
            return None;
        }
        let keep = !redirected
            && head.status == 200
            && freshness(
                &head.headers,
                Duration::ZERO,
                SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap_or_default(),
            )
            .is_some()
            && first(&head.headers, "content-length")
                .and_then(|v| v.parse::<usize>().ok())
                .is_none_or(|n| n <= MAX_ENTRY);
        if !keep {
            cache.supersede_streams(running, &exchange.key, requested, true);
            discard_redirected(cache, &exchange.key, true);
            return None;
        }
        let entry = Arc::new(Pending {
            key: exchange.key,
            preloads: exchange.previous.as_ref().map_or(0, |entry| entry.preloads),
            started: exchange.started,
            requested,
        });
        cache.streaming.retain(|live| live.strong_count() != 0);
        cache.streaming.push(Arc::downgrade(&entry));
        Some(Self {
            shared: Arc::downgrade(shared),
            entry,
            response: head.clone(),
            keep,
            reservation: Reservation {
                total: cache.streaming_bytes.clone(),
                bytes: 0,
            },
        })
    }

    pub(in super::super) fn append(&mut self, bytes: &[u8]) {
        if !self.keep {
            return;
        }
        let needed = self.response.body.len() + bytes.len();
        if needed > self.response.body.capacity() && !self.grow(needed) {
            self.response.body = Vec::new();
            self.reservation.release();
            self.keep = false;
            return;
        }
        self.response.body.extend_from_slice(bytes);
    }

    fn grow(&mut self, needed: usize) -> bool {
        if needed > MAX_ENTRY {
            return false;
        }
        let Some(shared) = self.shared.upgrade() else {
            return false;
        };
        let mut state = shared.state.lock().unwrap();
        let Some(cache) = state.cache.as_mut() else {
            return false;
        };
        let capacity = self.response.body.capacity();
        let target = needed.max(capacity * 2).min(MAX_ENTRY);
        let entry = Arc::downgrade(&self.entry);
        if !cache.streaming.iter().any(|live| live.ptr_eq(&entry))
            || !cache.room(target - capacity)
            || self
                .response
                .body
                .try_reserve_exact(target - self.response.body.len())
                .is_err()
        {
            return false;
        }
        let allocated = self.response.body.capacity() - capacity;
        self.reservation
            .total
            .fetch_add(allocated, Ordering::Relaxed);
        self.reservation.bytes += allocated;
        true
    }

    pub(in super::super) fn finish(mut self) {
        let Some(shared) = self.shared.upgrade() else {
            return;
        };
        let mut state = shared.state.lock().unwrap();
        if state.retired {
            return;
        }
        let State { cache, running, .. } = &mut *state;
        let Some(cache) = cache.as_mut() else { return };
        let id = Arc::downgrade(&self.entry);
        let Some(index) = cache.streaming.iter().position(|live| live.ptr_eq(&id)) else {
            return;
        };
        cache.streaming.swap_remove(index);
        // The cache holds weak references and only inspects them under this lock.
        let Pending {
            key,
            preloads,
            started,
            requested,
        } = Arc::into_inner(self.entry).expect("the reader owns its cache fill");
        cache.supersede_streams(running, &key, requested, true);
        if self.keep {
            // Transfer the exact-sized allocation to the stored entry under the same lock.
            self.response.body.shrink_to_fit();
            self.reservation.release();
            store_response(
                cache,
                key,
                started,
                true,
                &mut self.response,
                StoreBody::Take,
                preloads,
                Instant::now(),
                SystemTime::now(),
            );
        } else {
            discard_redirected(cache, &key, true);
        }
    }
}

impl Cache {
    // Buffered exchanges historically publish in completion order. Once a reader
    // is involved, its guest can delay EOF indefinitely, so request order wins.
    pub(super) fn supersede_streams(
        &mut self,
        running: &mut [Running],
        key: &Key,
        requested: Instant,
        streamed: bool,
    ) {
        for exchange in running
            .iter_mut()
            .filter(|r| r.started < requested)
            .filter_map(|r| r.cache_exchange.as_mut())
            .filter(|e| &e.key == key)
        {
            exchange.superseded = true;
            if streamed {
                exchange.store = false;
            }
        }
        self.streaming.retain(|weak| {
            weak.upgrade()
                .is_some_and(|p| &p.key != key || p.requested >= requested)
        });
    }
}
