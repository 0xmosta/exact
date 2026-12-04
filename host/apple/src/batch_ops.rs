//! Contiguous JSON or binary ops buffer backing [`super::Batch`].
//!
//! In JSON mode, stores `"{\"ops\":["` followed by comma-separated JSON op
//! objects once any op is recorded, with end offsets for prepend, withhold, or
//! checked append. In binary mode, delegates to [`super::bin::BinOpsBuf`].

use super::bin::BinOpsBuf;

pub(super) const PREFIX: &str = "{\"ops\":[";

#[derive(Debug, Default)]
pub(crate) struct JsonOpsBuf {
    buf: String,
    ends: Vec<usize>,
}

#[derive(Debug)]
pub(crate) enum OpsBuf {
    Json(JsonOpsBuf),
    Binary(BinOpsBuf),
}

impl Default for OpsBuf {
    fn default() -> Self {
        if super::bin::is_binary_wire() {
            Self::Binary(BinOpsBuf::default())
        } else {
            Self::Json(JsonOpsBuf::default())
        }
    }
}

impl JsonOpsBuf {
    fn is_empty(&self) -> bool {
        self.ends.is_empty()
    }

    fn begin(&mut self) -> &mut String {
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

    fn end(&mut self) {
        self.ends.push(self.buf.len());
    }

    fn write_with(&mut self, write: impl FnOnce(&mut String)) {
        let out = self.begin();
        write(out);
        self.end();
    }

    fn push(&mut self, op: &str) {
        self.begin().push_str(op);
        self.end();
    }

    fn raw_ops(&self) -> &str {
        if self.ends.is_empty() {
            ""
        } else {
            &self.buf[PREFIX.len()..]
        }
    }

    fn iter(&self) -> impl Iterator<Item = &str> {
        let mut start = PREFIX.len();
        self.ends.iter().map(move |&end| {
            let op = &self.buf[start..end];
            start = end + 1;
            op
        })
    }

    fn try_reserve_ops(&mut self, ops: usize) -> Result<(), String> {
        self.ends
            .try_reserve_exact(ops)
            .map_err(|_| "native diff allocation".into())
    }

    fn append_checked(&mut self, other: Self, max: usize) -> Result<(), String> {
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

    fn prepend(&mut self, mut other: Self) {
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

    fn prepend_to(self, finished: &mut String) {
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

    fn retain(&mut self, mut keep: impl FnMut(&str) -> bool) {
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

    fn into_prefix_string(self, tail_hint: usize) -> String {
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
}

impl OpsBuf {
    pub(super) fn new_json() -> Self {
        Self::Json(JsonOpsBuf::default())
    }

    pub(super) fn is_empty(&self) -> bool {
        match self {
            Self::Json(j) => j.is_empty(),
            Self::Binary(b) => b.is_empty(),
        }
    }

    pub(crate) fn write_with(&mut self, write: impl FnOnce(&mut String)) {
        match self {
            Self::Json(j) => j.write_with(write),
            Self::Binary(b) => b.write_raw_json(write),
        }
    }

    pub(crate) fn push(&mut self, op: impl AsRef<str>) {
        match self {
            Self::Json(j) => j.push(op.as_ref()),
            Self::Binary(b) => b.push_raw_json(op.as_ref()),
        }
    }

    pub(super) fn try_reserve_ops(&mut self, ops: usize) -> Result<(), String> {
        match self {
            Self::Json(j) => j.try_reserve_ops(ops),
            Self::Binary(b) => b.try_reserve_ops(ops),
        }
    }

    pub(super) fn append_checked(&mut self, other: Self, max: usize) -> Result<(), String> {
        match (self, other) {
            (Self::Json(a), Self::Json(b)) => a.append_checked(b, max),
            (Self::Binary(a), Self::Binary(b)) => a.append_checked(b, max),
            _ => Err("mixed wire modes in batch append".into()),
        }
    }

    pub(super) fn prepend(&mut self, other: Self) {
        match (self, other) {
            (Self::Json(a), Self::Json(b)) => a.prepend(b),
            (Self::Binary(a), Self::Binary(b)) => a.prepend(b),
            _ => unreachable!("mixed wire modes in batch prepend"),
        }
    }

    pub(super) fn prepend_to(self, finished: &mut String) {
        match self {
            Self::Json(j) => j.prepend_to(finished),
            Self::Binary(b) => {
                if b.is_empty() {
                    return;
                }
                if finished == super::bin::BIN_MARKER {
                    if let Some(mut frame) = super::bin::take_binary_wire() {
                        b.prepend_to_frame(&mut frame);
                        super::bin::put_binary_wire(frame);
                    }
                } else {
                    // Fallback: convert any binary raw-json ops to JSON prefix if target is JSON
                    let mut j = JsonOpsBuf::default();
                    let mut start = 0usize;
                    for end in b.ends {
                        let op = &b.buf[start..end];
                        start = end;
                        if op[0] == super::bin::OP_RAW_JSON {
                            if let Ok(s) = std::str::from_utf8(&op[5..]) {
                                j.push(s);
                            }
                        }
                    }
                    j.prepend_to(finished);
                }
            }
        }
    }

    pub(super) fn withhold(&mut self, keep_motion: bool) {
        match self {
            Self::Json(j) => j.retain(|op| {
                !super::layout_geometry(op)
                    || (keep_motion && op.starts_with("{\"op\":\"present\""))
            }),
            Self::Binary(b) => b.withhold(keep_motion),
        }
    }

    pub(super) fn into_prefix_string(self, tail_hint: usize) -> String {
        match self {
            Self::Json(j) => j.into_prefix_string(tail_hint),
            Self::Binary(_) => unreachable!("binary batch uses finish_binary"),
        }
    }

    #[cfg(test)]
    pub(super) fn iter(&self) -> impl Iterator<Item = &str> {
        match self {
            Self::Json(j) => j.iter(),
            Self::Binary(_) => panic!("iter() is JSON-only in tests"),
        }
    }

    #[cfg(test)]
    pub(super) fn truncate(&mut self, count: usize) {
        match self {
            Self::Json(j) => {
                if count == 0 {
                    j.buf.clear();
                    j.ends.clear();
                } else if count < j.ends.len() {
                    j.ends.truncate(count);
                    j.buf.truncate(j.ends[count - 1]);
                }
            }
            Self::Binary(b) => {
                if count == 0 {
                    b.buf.clear();
                    b.ends.clear();
                } else if count < b.ends.len() {
                    b.ends.truncate(count);
                    b.buf.truncate(b.ends[count - 1]);
                }
            }
        }
    }
}
