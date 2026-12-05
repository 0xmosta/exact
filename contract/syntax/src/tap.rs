//! Input forms for authored test steps.

/// Which input a `tap` step gives: the driver's `tap` forms (LLP 1012).
#[derive(Debug, Clone, PartialEq)]
pub enum TapForm {
    /// A press at the explicit point or the node's middle.
    Press,
    /// `hover`: a pointer over it.
    Hover,
    /// `dblclick`: two presses, the second a double click (feed F10).
    Dblclick,
    /// `dblclick touch`: two finger taps.
    DoubleTap,
    /// `contextmenu`: a secondary press.
    Contextmenu,
    /// `into "key"`: a virtualized list's row brought into view by its key
    /// (LLP 1070.000 §5), so a row outside the rendered window can be tapped.
    Into(String),
    /// `history <delta>`: browser Back or Forward through `history.go`
    /// on the navigation root (LLP 1038 D11).
    History(i32),
    /// `pinch <scale> [at x y]`: two fingers about the node's middle, or
    /// about `at` in its box (stocks: the agent's pinch, in a test file).
    Pinch {
        /// How far the fingers spread, greater than 0. `1` is no change.
        scale: f64,
        /// Where the pinch is centred, in the node's box; its middle when `None`.
        at: Option<(f64, f64)>,
    },
    /// `swipe <left|right|up|down> [at x y]`: the platform's discrete swipe,
    /// a real flick of 120 points that way from the node's middle, or from
    /// `at` in its box, which the platform's recognizer reads (LLP 1057.001
    /// §8.3).
    Swipe {
        /// `left`, `right`, `up` or `down`.
        direction: String,
        /// Where the swipe starts, in the node's box; its middle when `None`.
        at: Option<(f64, f64)>,
    },
    /// `wheel <dx> <dy>`: the agent's wheel at the node's middle, in points,
    /// as `tap <t> wheel dx dy`: a positive `dy` scrolls on toward the
    /// content's end (the offset grows), a negative one back toward its start.
    /// Applied at once, with no momentum (a macOS scroll, where a drag
    /// selects text instead).
    Wheel {
        /// Across, positive toward the content's right.
        dx: f64,
        /// Down, positive toward the content's end.
        dy: f64,
    },
    /// `drop [file "path"]… [item "type" "value"]… [text "…"] [url "…"] [refused]`:
    /// a drag from outside the app dropped at the node's middle, as the
    /// driver's `tap <t> drop` (LLP 1094.001 D6, LLP 1094.002 D6), carrying
    /// at least one of these. A file's path is from the test file's folder.
    /// An `item` is custom `x-exact/*` data on an item of its own, after the
    /// files and the words. `refused` expects the host to refuse the drop.
    Drop {
        /// The dropped files' paths, in their order.
        files: Vec<String>,
        /// Each custom item's type and value, in their order.
        items: Vec<(String, String)>,
        /// The drag's plain text.
        text: Option<String>,
        /// The drag's link.
        url: Option<String>,
        /// Whether the host is expected to refuse the drop.
        refused: bool,
    },
    /// `dragenter …`: what `drop` carries, brought over the node's middle
    /// and held over the window until the next drag step (LLP 1094.002 D6).
    DragEnter {
        /// The files' paths, in their order.
        files: Vec<String>,
        /// Each custom item's type and value, in their order.
        items: Vec<(String, String)>,
        /// The drag's plain text.
        text: Option<String>,
        /// The drag's link.
        url: Option<String>,
    },
    /// `mediasession "action" [seconds]`: the media element's session
    /// action, as the platform's handler would call it (LLP 1098 D10);
    /// never a press.
    MediaSession {
        /// `play`, `pause`, or one of the six actions.
        action: String,
        /// A seek's `seekOffset` (else the element's own), `seekto`'s
        /// `seekTime` (required there).
        seconds: Option<f64>,
    },
}
