pub(super) fn mix_filter(count: usize) -> String {
    format!("amix=inputs={count}:duration=longest:normalize=0,alimiter=level=0:latency=1")
}
pub(super) fn gain(value: f32) -> bool {
    (-96.0..=24.0).contains(&value)
}
