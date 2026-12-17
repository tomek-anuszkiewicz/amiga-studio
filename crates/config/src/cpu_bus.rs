//! Address masks for CPU memory transfers.

/// Significant bits on the external CPU address bus.
pub const MASK_PHYSICAL_ADDRESS: u32 = 0x00FF_FFFF;
pub const MASK_WORD_ADDRESS: u32 = MASK_PHYSICAL_ADDRESS & !1;
