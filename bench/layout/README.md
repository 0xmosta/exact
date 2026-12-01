# Layout bench

Times Taffy as the kernel configures it, with the kernel's features and no rounding, on three trees;
`src/main.rs` describes the trees and the ops. Each row prints µs per frame (median and p90), Taffy's text measure calls
and the host's text measures per frame, and a digest of every box's position and size after the op, rounded to 0.01 px.
A call the kernel answers from its cache of a text's measurements (`MeasureContext::measurements`, by width offer, or
a max-content measurement whose lines fit the width offered) reaches no host. A one-word text's min-content measure
also leaves the max-content answer, as the painted host's does. The bench's host measure costs almost
nothing unless `MEASURE_NS` gives it a cost, so with real text, layout time grows with the host column.

```sh
cd bench/layout
cargo run --release [frames]          # 200 frames by default
ONLY=feed/text cargo run --release    # one op: <tree>/<op>
MEASURE_NS=1000 cargo run --release   # each host measure takes 1 µs, as shaping would
```

To measure a change, run the same command on a checkout without it and on one with it. The µs give the cost, and
equal digests show that no box moved. A digest depends on the frame count and on which ops ran before it.

For an Android phone, add the `aarch64-linux-android` Rust target and link with the NDK's clang:

```sh
NDK=<ndk>/toolchains/llvm/prebuilt/<host>/bin
CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER=$NDK/aarch64-linux-android30-clang \
  cargo build --release --target aarch64-linux-android
adb push target/aarch64-linux-android/release/layoutbench /data/local/tmp/
adb shell /data/local/tmp/layoutbench
```
