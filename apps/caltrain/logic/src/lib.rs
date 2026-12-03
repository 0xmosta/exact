//! The independently linked Caltrain business-logic module (LLP 1029.000).
//! The schedule model stays in data/, shared with the native first-frame bake.
exact_logic_abi::export!(caltrain_data::Caltrain, caltrain_data::Caltrain);
// The line map, drawn for a host that asks the module: the web's JS target
// (LLP 1071 §7), and a native host once an update has replaced its Rust.
exact_logic_abi::export_draw!(caltrain_data::Caltrain);
