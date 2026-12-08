//! Why the host refused, and the dev loop's settle window.
use exact_runner::RunnerError;

/// Why the host refused to boot.
#[allow(missing_docs)]
#[derive(Debug)]
pub enum HostError {
    Plan(exact_plan::PlanError),
    Runner(RunnerError),
    Painter(String),
    Layout(String),
    Asset(String),
    PreparingModule,
    /// A module replacement is held while requests and waiting sends settle.
    /// A dev generation retries, then lets them go after [`LET_GO_AFTER`]
    /// (`reload_module`'s `let_go`, LLP 1007 §6).
    RequestsPending,
    /// A delivered generation needs what this binary was not composed with
    /// (LLP 1030.006 D4a): a new binary, never this update.
    Unlinked(String),
    /// A plan uses a surface painted hosts do not honour.
    Unsupported(&'static str),
}

/// Refuse plan features painted hosts do not honour (LLP 1069.011.001 D8).
pub(crate) fn check_supported(plan: &exact_plan::Plan) -> Result<(), HostError> {
    if exact_runner::uses::color_input_uses_control_size(plan) {
        return Err(HostError::Unsupported(
            "`-exact-control-size` is unavailable on `input type=\"color\"` on painted hosts",
        ));
    }
    Ok(())
}

/// How long a dev generation waits for requests and waiting sends to settle.
pub const LET_GO_AFTER: std::time::Duration = std::time::Duration::from_secs(1);

impl std::fmt::Display for HostError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{self:?}")
    }
}
