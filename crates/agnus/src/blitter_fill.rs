//! HRM chapter 6 area fill.

/// The original boundary bit toggles carry after producing the current bit.
pub fn apply_fill(data: u16, carry: &mut bool, exclusive: bool) -> u16 {
    let mut result = 0;
    for bit in 0..u16::BITS {
        let boundary = data & (1 << bit) != 0;
        let output = if exclusive {
            boundary ^ *carry
        } else {
            boundary | *carry
        };
        result |= u16::from(output) << bit;
        *carry ^= boundary;
    }
    result
}
