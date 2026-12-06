//! Bytes that releasing a set of leases would unpin (LLP 1010 §6.3).
use super::*;
impl RasterSession {
    /// Output and copy bytes of allocations in this session pinned only by `leases`.
    pub fn releasable_bytes<'a>(&self, leases: impl IntoIterator<Item = &'a RasterLease>) -> u64 {
        let (mut seen, mut held) = (BTreeSet::new(), BTreeMap::<_, (&Image, usize)>::new());
        for l in leases {
            if l.image.session == self.id() && seen.insert(std::ptr::from_ref(l) as usize) {
                let key = Arc::as_ptr(&l.image) as usize;
                held.entry(key).or_insert((&l.image, 0)).1 += 1;
            }
        }
        let _state = (!held.is_empty()).then(|| self.owner.gate.inner.state.lock().unwrap());
        let bytes = |(i, n): (&Image, usize)| {
            let (p, c) = (i.output.pins(), i.copy.as_ref());
            debug_assert!(p >= n && c.is_none_or(|c| c.pins() >= n));
            (p == n && c.is_none_or(|c| c.pins() == n))
                .then(|| i.output.bytes() + c.map_or(0, AllocationCharge::bytes))
        };
        held.into_values().filter_map(bytes).sum()
    }
}
