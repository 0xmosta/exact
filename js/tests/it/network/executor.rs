//! Drive the same guest and HTTP peer with either host's production executor.
use exact_executor::pump::Completion;
use exact_runner::{RequestOut, Work};
use std::time::Instant;

pub(super) enum Executor {
    Render(exact_render::Executor),
    #[cfg(target_os = "macos")]
    Apple {
        executor: exact_apple::executor::Executor,
        // Fields drop in order. Core::retire synchronizes with the last wake
        // before the address supplied as its callback context is released.
        _wake: Box<std::thread::Thread>,
    },
}

impl Executor {
    pub fn start(grants: &str) -> Self {
        Self::Render(exact_render::Executor::start(grants))
    }

    #[cfg(target_os = "macos")]
    pub fn apple(grants: &str) -> Self {
        use std::{ffi::c_void, thread};
        extern "C" fn wake(context: *mut c_void) {
            // The boxed thread outlives every call, including during retirement.
            unsafe { &*context.cast::<thread::Thread>() }.unpark();
        }
        // Starting the macOS host installs process-wide filesystem roots.
        let _namespaces = crate::storage::NAMESPACES
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let thread = Box::new(thread::current());
        let ctx = std::ptr::from_ref(&*thread).cast_mut().cast();
        let grants_set = ibex2::grant::GrantSet::parse(&exact_runner::io_grants(grants)).unwrap();
        let bindings = ibex2::host::Host::new().endow(grants_set);
        Self::Apple {
            executor: exact_apple::executor::Executor::start(
                Some(bindings),
                grants,
                Some((wake, ctx)),
            ),
            _wake: thread,
        }
    }

    pub fn run(&self, request: RequestOut, work: Option<Work>) -> Result<(), String> {
        match self {
            Self::Render(e) => e.run(request, work),
            #[cfg(target_os = "macos")]
            Self::Apple { executor, .. } => executor.run(request, work),
        }
    }
    pub fn again(&self, request: &RequestOut) -> Result<(), String> {
        match self {
            Self::Render(e) => e.again(request),
            #[cfg(target_os = "macos")]
            Self::Apple { executor, .. } => executor.again(request),
        }
    }
    pub fn drain(&self) -> Vec<Completion> {
        match self {
            Self::Render(e) => e.drain(),
            #[cfg(target_os = "macos")]
            Self::Apple { executor, .. } => executor.drain(),
        }
    }
    pub fn wait(&self, until: Instant) {
        match self {
            Self::Render(e) => e.wait(until),
            #[cfg(target_os = "macos")]
            Self::Apple { executor, .. } => {
                executor.begin_pump();
                std::thread::park_timeout(until.saturating_duration_since(Instant::now()));
            }
        }
    }
}
