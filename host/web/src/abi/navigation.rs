//! The page's navigation for the runner's router: the platform's own Back
//! and `go`, a Back or Forward of the session history with its entry's stamp,
//! and what a location names.

use super::Bridge;
use exact_route::Traversal;
use exact_runner::{DataSource, Event};

impl<D: DataSource> Bridge<D> {
    /// `exact_host_back`: the platform's own Back (LLP 1115 D5), for the Back
    /// or Forward `delivery` when it is not negative (LLP 1038 D7), a batch.
    pub fn host_back(&mut self, id: u64, delivery: f64, now_ms: f64) -> u32 {
        let delivery = (delivery >= 0.0).then_some(delivery as u64);
        let out = match self.host.as_mut() {
            Some(h) => h.host_back(id, delivery, now_ms),
            None => "{\"ops\":[],\"timers\":false,\"error\":\"not booted\"}".to_string(),
        };
        self.emit(out)
    }

    /// `exact_host_go`: the platform's own navigation to the location in the
    /// input buffer's first `len` bytes (LLP 1115.000 D4.3), answering the
    /// Back or Forward whose stamp follows in `rlen` more, when `rlen` is
    /// not 0 (LLP 1038 §3), a batch.
    pub fn host_go(&mut self, len: usize, rlen: usize, now_ms: f64) -> u32 {
        let location = String::from_utf8_lossy(&self.input[..len.min(self.input.len())]);
        let location = location.into_owned();
        let traversal = match rlen {
            0 => None,
            _ => match self.traversal(len, rlen) {
                Some(traversal) => Some(traversal),
                None => return self.refuse("invalid traversal"),
            },
        };
        let out = match self.host.as_mut() {
            Some(h) => h.host_go(&location, traversal.as_ref(), now_ms),
            None => "{\"ops\":[],\"timers\":false,\"error\":\"not booted\"}".to_string(),
        };
        self.emit(out)
    }

    /// Canonical location from the input URL. @ref LLP 1038 D8
    pub fn location_of(&mut self, len: usize) -> u32 {
        let href = String::from_utf8_lossy(&self.input[..len.min(self.input.len())]);
        self.emit(exact_route::location_of(&href))
    }

    /// Whether the location in the input buffer names a declared route
    /// (LLP 1038 §7): the page then follows a same-origin link in place.
    pub fn route_matches(&self, len: usize) -> u32 {
        let location = String::from_utf8_lossy(&self.input[..len.min(self.input.len())]);
        u32::from(
            self.host
                .as_ref()
                .is_some_and(|host| host.route_matches(&location)),
        )
    }

    /// `exact_dispatch_traversal`: a press or a navigate, as
    /// [`Bridge::dispatch`] decodes them, whose own action takes the
    /// traversal stamped after its payload (LLP 1038 §3, D7); the batch that
    /// carries its commit, now or after the work due before it, says it ran.
    pub fn dispatch_traversal(
        &mut self,
        view: u32,
        kind: u32,
        len: usize,
        rlen: usize,
        now_ms: f64,
    ) -> u32 {
        let (kind, act) = Event::unmark_kind(kind);
        let payload = String::from_utf8_lossy(&self.input[..len.min(self.input.len())]);
        let event = match kind {
            0 => Event::press(&payload),
            14 => Some(Event::Navigate(payload.into_owned())),
            _ => None,
        };
        let Some((event, traversal)) = event.zip(self.traversal(len, rlen)) else {
            return self.refuse("invalid traversal");
        };
        let out = match self.host.as_mut() {
            Some(h) => h.dispatch_traversal_at(view, event.acted(act), now_ms, traversal),
            None => "{\"ops\":[],\"timers\":false,\"error\":\"not booted\"}".to_string(),
        };
        self.emit(out)
    }

    /// The stamp the history wrote in the input buffer at `len..len + rlen`
    /// (`host/web/navigation/history.js` `delivery`): `{delivery, from,
    /// visit, tab, url, beneath: [[id, url | null], …]}`.
    fn traversal(&self, len: usize, rlen: usize) -> Option<Traversal> {
        let json: serde_json::Value =
            serde_json::from_slice(self.input.get(len..len + rlen)?).ok()?;
        let id = |v: &serde_json::Value| v.as_u64();
        Some(Traversal {
            delivery: id(&json["delivery"])?,
            source: id(&json["from"])?,
            visit: id(&json["visit"]),
            tab: json["tab"].as_str().unwrap_or_default().to_owned(),
            location: json["url"].as_str()?.to_owned(),
            beneath: (json["beneath"].as_array()?.iter())
                .map(|pair| Some((id(&pair[0])?, pair[1].as_str().map(str::to_owned))))
                .collect::<Option<_>>()?,
        })
    }
}
