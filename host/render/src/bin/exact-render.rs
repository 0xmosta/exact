//! Render host entry for apps with no external data sources.
use exact_runner::{DataError, DataSource, Value};
struct NoData;
impl DataSource for NoData {
    fn query(&mut self, source: &str, _: &[Value]) -> Result<Value, DataError> {
        Err(DataError::UnknownSource(source.into()))
    }
}
fn main() -> std::process::ExitCode {
    exact_render::main(&[], || NoData)
}
