pub fn columns(widths: &[f32], total: f32, between: f32) -> Vec<f32> {
    let taken: f32 = widths.iter().sum::<f32>() + between * widths.len().saturating_sub(1) as f32;
    let left = (total - taken).max(0.0) / widths.len().max(1) as f32;
    let mut x = 0.0;
    widths.iter().map(|one| { let start = x; x += one + left + between; start.round() }).collect()
}
