use super::*;

/// A storage request runs as a continuation of the host's own. It keeps the
/// id its child gave it, so the child finds its call again in `forgotten` and
/// when the reply arrives.
#[test]
fn a_storage_request_keeps_its_childs_fetch_id() {
    #[derive(Default)]
    struct Named {
        heard: std::rc::Rc<std::cell::RefCell<Vec<Option<u64>>>>,
    }
    impl DataSource for Named {
        fn grants(&self) -> &str {
            GRANTS
        }
        fn query(&mut self, _: &str, _: &[Value]) -> Result<Value, DataError> {
            Ok(Value::Unit)
        }
        fn answer(&mut self, _: &mut Store, _: &str, _: &[Value]) -> Result<Answer, DataError> {
            let mut request = storage::request("fs.readFile", json!({"path": "app:/data/note"}));
            request.fetch = Some(42);
            Ok(Answer::Later(request))
        }
        fn parse_fetch_for(
            &mut self,
            _: exact_runner::Target,
            fetch: Option<u64>,
            _: &mut Store,
            _: &str,
            _: &[Value],
            _: Outcome,
        ) -> Result<Option<Answer>, DataError> {
            self.heard.borrow_mut().push(fetch);
            Ok(Some(Answer::Now(Value::Unit)))
        }
        fn forgotten(&mut self, _: &Store, in_flight: &[exact_runner::InFlight<'_>]) {
            let ids = in_flight.iter().map(|f| f.fetch);
            self.heard.borrow_mut().extend(ids);
        }
    }
    let paths = Paths::new();
    let child = Named::default();
    let heard = child.heard.clone();
    let mut host = Storage::new(child);
    let roots = paths.directories();
    host.configure_storage(roots.data, roots.cache, roots.temporary)
        .unwrap();
    host.activate().unwrap();
    let target = exact_runner::Target::Resource(0);
    let mut store = Store::default();
    let Answer::Later(request) = host.answer_for(target, &mut store, "note", &[]).unwrap() else {
        panic!("expected worker request")
    };
    assert!(request.storage.is_none());
    host.forgotten(
        &store,
        &[exact_runner::InFlight {
            target,
            source: "note",
            args: &[],
            fetch: request.fetch,
            continuation: request.continuation,
            call: None,
        }],
    );
    let reply = host.continuation(request.continuation.unwrap()).unwrap()();
    host.parse_fetch_for(target, request.fetch, &mut store, "note", &[], reply)
        .unwrap();
    assert_eq!(heard.borrow().as_slice(), [Some(42), Some(42)]);
}
