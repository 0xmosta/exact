//! Contiguous JSON ops buffer backing [`super::Batch`].
//!
//! Stores `"{\"ops\":["` followed by comma-separated JSON op objects once any
//! op is recorded, with end offsets for the occasional prepend, withhold, or
//! checked append. Ordinary op writes append straight into `buf` with no
//! per-op `String` allocation, and `finish` appends the tail straight onto
//! `buf` with no copy of the ops.

pub(super) const PREFIX: &str = "{\"ops\":[";

#[derive(Debug, Default)]
pub(crate) struct OpsBuf {
    buf: String,
    ends: Vec<usize>,
}

impl OpsBuf {
    pub(super) fn is_empty(&self) -> bool {
        self.ends.is_empty()
    }

    pub(super) fn begin(&mut self) -> &mut String {
        if self.ends.is_empty() {
            if self.buf.is_empty() {
                self.buf.reserve(512);
            }
            self.buf.push_str(PREFIX);
        } else {
            self.buf.push(',');
        }
        &mut self.buf
    }

    pub(super) fn end(&mut self) {
        self.ends.push(self.buf.len());
    }

    pub(crate) fn write_with(&mut self, write: impl FnOnce(&mut String)) {
        let out = self.begin();
        write(out);
        self.end();
    }

    pub(crate) fn push(&mut self, op: impl AsRef<str>) {
        self.begin().push_str(op.as_ref());
        self.end();
    }

    pub(super) fn raw_ops(&self) -> &str {
        if self.ends.is_empty() {
            ""
        } else {
            &self.buf[PREFIX.len()..]
        }
    }

    pub(super) fn iter(&self) -> impl Iterator<Item = &str> {
        let mut start = PREFIX.len();
        self.ends.iter().map(move |&end| {
            let op = &self.buf[start..end];
            start = end + 1;
            op
        })
    }

    pub(super) fn try_reserve_ops(&mut self, ops: usize) -> Result<(), String> {
        self.ends
            .try_reserve_exact(ops)
            .map_err(|_| "native diff allocation".into())
    }

    pub(super) fn append_checked(&mut self, other: Self, max: usize) -> Result<(), String> {
        if other.is_empty() {
            return Ok(());
        }
        let raw = other.raw_ops();
        let bytes = raw
            .len()
            .checked_add(1)
            .ok_or("native diff byte overflow")?;
        if bytes > max {
            return Err("native encoded diff capacity".into());
        }
        let buf_need = if self.is_empty() {
            PREFIX
                .len()
                .checked_add(raw.len())
                .ok_or("native diff byte overflow")?
        } else {
            1usize
                .checked_add(raw.len())
                .ok_or("native diff byte overflow")?
        };
        self.ends
            .try_reserve_exact(other.ends.len())
            .map_err(|_| "native append allocation")?;
        self.buf
            .try_reserve(buf_need)
            .map_err(|_| "native append allocation")?;
        self.append_raw(&other);
        Ok(())
    }

    fn append_raw(&mut self, other: &Self) {
        if other.is_empty() {
            return;
        }
        let raw = other.raw_ops();
        let base = if self.is_empty() {
            if self.buf.is_empty() {
                self.buf.reserve(PREFIX.len() + raw.len());
            }
            self.buf.push_str(PREFIX);
            PREFIX.len()
        } else {
            self.buf.reserve(1 + raw.len());
            self.buf.push(',');
            self.buf.len()
        };
        self.buf.push_str(raw);
        let shift = base - PREFIX.len();
        self.ends.extend(other.ends.iter().map(|&end| end + shift));
    }

    pub(super) fn prepend(&mut self, mut other: Self) {
        if other.is_empty() {
            return;
        }
        if self.is_empty() {
            *self = other;
            return;
        }
        other.append_raw(self);
        *self = other;
    }

    pub(super) fn prepend_to(self, finished: &mut String) {
        if self.is_empty() {
            return;
        }
        let at = PREFIX.len();
        assert!(finished.starts_with(PREFIX), "expected an unwrapped batch");
        let raw = self.raw_ops();
        if finished.as_bytes().get(at) != Some(&b']') {
            finished.reserve(raw.len() + 1);
            finished.insert(at, ',');
        }
        finished.insert_str(at, raw);
    }

    pub(super) fn retain(&mut self, mut keep: impl FnMut(&str) -> bool) {
        if self.is_empty() {
            return;
        }
        let mut kept = Self::default();
        for op in self.iter() {
            if keep(op) {
                kept.push(op);
            }
        }
        *self = kept;
    }

    pub(super) fn into_vec(self) -> Vec<String> {
        self.iter().map(str::to_owned).collect()
    }

    pub(super) fn into_prefix_string(self, tail_hint: usize) -> String {
        if self.ends.is_empty() {
            let mut s = String::with_capacity(PREFIX.len() + 1 + tail_hint);
            s.push_str(PREFIX);
            s
        } else {
            let mut s = self.buf;
            s.reserve(1 + tail_hint);
            s
        }
    }

    #[cfg(test)]
    pub(super) fn truncate(&mut self, count: usize) {
        if count == 0 {
            self.buf.clear();
            self.ends.clear();
        } else if count < self.ends.len() {
            self.ends.truncate(count);
            self.buf.truncate(self.ends[count - 1]);
        }
    }
}
