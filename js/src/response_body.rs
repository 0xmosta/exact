//! A native body read is its own continuation so a waiting socket never blocks the JS thread.
use crate::HostState;
use exact_runner::{
    response_body::{BodyPull, PullMode, ResponseBody},
    Dispatch, Outcome, Request, Work,
};
use std::collections::HashMap;

struct PullWork;
impl exact_runner::HostWork for PullWork {}

#[derive(Default)]
pub(crate) struct Bodies {
    pub opening: Option<ResponseBody>,
    live: HashMap<u64, ResponseBody>,
    pulls: HashMap<u64, Pull>,
}
struct Pull {
    id: u64,
    mode: PullMode,
    claimed: bool,
}
impl Bodies {
    pub fn contains(&self, token: u64) -> bool {
        self.pulls.contains_key(&token)
    }
    pub fn close(&mut self, id: u64) {
        if let Some(body) = self.live.remove(&id) {
            body.cancel();
        }
    }
    fn claim(&mut self, token: u64) -> Option<(u64, PullMode)> {
        let pull = self.pulls.get_mut(&token)?;
        if std::mem::replace(&mut pull.claimed, true) {
            return None;
        }
        Some((pull.id, pull.mode))
    }
    pub fn dispatch(&mut self, token: u64) -> Option<Dispatch> {
        let (id, mode) = self.claim(token)?;
        // The body's own thread reads; a closed body's reply is dropped
        // unsent, which settles it aborted.
        let body = self.live.get(&id).cloned();
        Some(Dispatch::Run(Work::Later(Box::new(move |reply| {
            if let Some(body) = body {
                body.pull(mode, reply);
            }
        }))))
    }
    pub fn take(&mut self, token: u64) -> Option<Box<dyn FnOnce() -> Outcome + Send>> {
        let (id, mode) = self.claim(token)?;
        let body = self.live.get(&id).cloned();
        Some(Box::new(move || match body {
            Some(reader) => reader.read(mode),
            None => Outcome::Failed {
                kind: exact_runner::FailureKind::Aborted,
                message: "response body was cancelled".into(),
            },
        }))
    }
    pub fn landed(&mut self, token: u64) {
        self.pulls.remove(&token);
    }
    pub fn discard(&mut self, token: u64) -> bool {
        if let Some(pull) = self.pulls.remove(&token) {
            self.close(pull.id);
            return true;
        }
        false
    }
}
impl Drop for Bodies {
    fn drop(&mut self) {
        for body in self.live.values() {
            body.cancel();
        }
    }
}
pub(crate) fn door(
    state: &mut HostState,
    action: &str,
    arg: &str,
) -> Result<Option<String>, String> {
    if action == "open" {
        let body = state.bodies.opening.take().ok_or("missing response body")?;
        let id = state.next_key;
        state.next_key += 1;
        state.bodies.live.insert(id, body);
        return Ok(Some(id.to_string()));
    }
    let id = arg.parse::<u64>().map_err(|_| "invalid response body")?;
    if action == "close" {
        state.bodies.close(id);
    } else {
        let (mode, action) = match action.strip_prefix("collect:") {
            Some(ticket) => (PullMode::Collect, ticket),
            None => (PullMode::Available, action),
        };
        let ticket = action
            .parse::<u64>()
            .map_err(|_| "invalid body read ticket")?;
        let Some(body) = state.bodies.live.get(&id).cloned() else {
            return Err("response body is closed".into());
        };
        state.bodies.pulls.insert(
            ticket,
            Pull {
                id,
                mode,
                claimed: false,
            },
        );
        let mut request = Request::continuation::<PullWork>(ticket).independent(mode.max_bytes());
        request.fetch_body_pull = Some(BodyPull { body, mode });
        state.requests.push((ticket, request));
    }
    Ok(None)
}
