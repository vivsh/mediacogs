/// Exact pixel dimensions. Each renderer validates its own bounds before use.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Canvas {
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
}
impl Canvas {
    /// Sets the exact output dimensions.
    pub const fn exact(width: u32, height: u32) -> Self {
        Self { width, height }
    }
}
