//! Plan decode and validation errors.

use crate::RegionKind;

/// Why a plan (or a value) was refused. Nothing was adopted.
#[allow(missing_docs)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlanError {
    Truncated {
        needed: usize,
        available: usize,
    },
    BadMagic,
    /// An executable derive references itself or a later executable row.
    DeriveOrder {
        row: u32,
        dependency: u32,
    },
    /// A `fns` row's `value` flag is false (void/action rows are refused; LLP 1089 §6).
    FnValue {
        row: u32,
    },
    /// The sum of expanded root code lengths crosses `u32::MAX` at this root.
    FnExpandedSize {
        table: &'static str,
        row: u32,
        field: &'static str,
    },
    /// A `fns` row is not reached from any root through callees.
    FnUnreached {
        row: u32,
    },
    /// A running host received a snapshot, or the snapshot reader received another entry.
    WrongEntry,
    /// A plan compiled for another surface than the host's (LLP 1101.003
    /// D9): a terminal plan on a GUI host, or a GUI plan on the terminal.
    WrongSurface {
        plan: String,
        host: &'static str,
    },
    UnsupportedVersion(u32),
    /// The version word's event-record flag disagrees with the decoded types.
    EventRecordFieldsVersion,
    FormatDigestMismatch {
        expected: u64,
        actual: u64,
    },
    BadCount(u32),
    BadUtf8,
    TrailingBytes(usize),
    UnknownEnum {
        table: &'static str,
        field: &'static str,
        value: u8,
    },
    BadReference {
        table: &'static str,
        row: u32,
        field: &'static str,
    },
    BadCode {
        table: &'static str,
        row: u32,
        field: &'static str,
        error: CodeError,
    },
    UnknownValueTag(u8),
    NonFiniteValue,
    ValueTooDeep,
    /// A region's arm count does not match its kind (`if`/`match` 2, `for` 1).
    RegionArms {
        region: u32,
        kind: RegionKind,
        arms: u32,
    },
    /// An arm's back-reference names a region that does not own it.
    ArmOwner {
        arm: u32,
    },
    /// A timer carries invalid wait or tolerance options (LLP 1147).
    TimerWait {
        /// The invalid timer row.
        timer: u32,
    },
    /// A timer with a zero interval would never make progress.
    ZeroInterval {
        timer: u32,
    },
    /// A frame timer (LLP 1073) carries no interval and repeats.
    FrameTimer {
        timer: u32,
    },
    /// A mutation's result slot is owned otherwise than the mutation: a
    /// root mutation's is a root slot, a child's its arm's (LLP
    /// 1035.005.004 D6).
    MutationSlotOwned {
        mutation: u32,
        slot: u32,
    },
    /// A mutation's result slot is not `option<T>` for the mutation's `T`.
    MutationSlotType {
        mutation: u32,
        slot: u32,
    },
    /// A face's weight range leaves CSS Fonts' 1–1000 domain or runs
    /// backwards.
    FaceWeight {
        face: u32,
        weight: u16,
    },
    /// A face's stretch range is empty or runs backwards.
    FaceStretch {
        face: u32,
    },
    /// A face source is not a portable local relative path.
    FaceSource {
        face: u32,
    },
    /// A family repeats one `(weight range, stretch range, italic)` face.
    DuplicateFace {
        family: u32,
        face: u32,
        weight: u16,
        italic: bool,
    },
    /// A CSS fallback stack requires one to 64 members.
    StackMembers {
        stack: u32,
        members: u32,
    },
    /// A stack member is either a family reference or one generic, not both.
    StackMember {
        member: u32,
    },
    /// The eight generic stacks at ids 0–7 are missing or out of order.
    GenericStacks,
    /// The plan's stacks reach the reserved host font stack id.
    TooManyStacks(usize),
    /// A node or region nests deeper than [`crate::MAX_SITE_DEPTH`], or its parents
    /// form a cycle; realization recurses once per level.
    SiteTooDeep {
        table: &'static str,
        row: u32,
    },
    /// A type contains itself; every type-directed walk must end.
    TypeCycle {
        ty: u32,
    },
}

/// Why a code range was refused.
#[allow(missing_docs)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CodeError {
    Empty,
    Truncated {
        pc: usize,
    },
    UnknownOpcode {
        pc: usize,
        byte: u8,
    },
    NonFinite {
        pc: usize,
    },
    BadIndex {
        pc: usize,
        table: &'static str,
        index: u32,
    },
    BadEnum {
        pc: usize,
        name: &'static str,
        value: u8,
    },
    NoReturn,
    /// A `Return` before the final instruction of a `fns` body.
    EarlyReturn {
        pc: usize,
    },
    /// A jump that is backward, past a `fns` row's final `Return`, or not on an instruction boundary.
    BadJump {
        pc: usize,
        target: u32,
    },
    /// A `CallFn` targets the caller's own row or a later `fns` row.
    FnOrder {
        pc: usize,
        callee: u32,
    },
    /// A `CallFn` enters more than [`crate::MAX_FN_ENTRIES`] rows in one execution.
    FnEntries {
        pc: usize,
    },
    /// A `CallFn` nests deeper than [`crate::MAX_FN_DEPTH`].
    FnDepth {
        pc: usize,
    },
    /// A `CallFn` composes a local index past `u16::MAX`.
    LocalOverflow {
        pc: usize,
    },
    /// Expanding this instruction overflows the expanded bytecode length bound.
    ExpandedOverflow {
        pc: usize,
    },
}

impl CodeError {
    /// Attach the row this code belongs to.
    pub fn at(self, table: &'static str, row: u32, field: &'static str) -> PlanError {
        PlanError::BadCode {
            table,
            row,
            field,
            error: self,
        }
    }
}

impl std::fmt::Display for PlanError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{self:?}")
    }
}

impl std::error::Error for PlanError {}
