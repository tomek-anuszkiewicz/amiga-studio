//! Parse raw hexadecimal input and assembly operands for the debugger.

use cpu::micro::encoding::{extended_mode, mode, operand_size};

/// Attempts to parse a string as space- or comma-separated hex words
pub(super) fn try_parse_hex_words(input: &str) -> Result<Vec<u16>, ()> {
    let clean = input.replace('$', "");
    let tokens: Vec<&str> = clean
        .split(|c: char| c.is_whitespace() || c == ',')
        .filter(|s| !s.is_empty())
        .collect();

    if tokens.is_empty() {
        return Err(());
    }

    let mut words = Vec::new();
    let mut pending_byte: Option<u8> = None;

    for token in tokens {
        if token.len() == 4 {
            if let Ok(w) = u16::from_str_radix(token, 16) {
                words.push(w);
                continue;
            } else {
                return Err(());
            }
        } else if token.len() == 2 {
            if let Ok(b) = u8::from_str_radix(token, 16) {
                if let Some(prev) = pending_byte.take() {
                    words.push(u16::from_be_bytes([prev, b]));
                } else {
                    pending_byte = Some(b);
                }
                continue;
            } else {
                return Err(());
            }
        } else if token.len() == 8 {
            if let Ok(val) = u32::from_str_radix(token, 16) {
                words.push((val >> 16) as u16);
                words.push(val as u16);
                continue;
            } else {
                return Err(());
            }
        } else {
            return Err(());
        }
    }

    if pending_byte.is_some() {
        return Err(()); // Odd byte count cannot form complete 16-bit words
    }

    Ok(words)
}

pub(super) fn split_mnemonic_size(mnemonic: &str) -> (&str, Option<&str>) {
    match mnemonic.split_once('.') {
        Some((base, size)) => (base, Some(size)),
        None => (mnemonic, None),
    }
}

pub(super) fn parse_size_bits(size_opt: Option<&str>) -> Result<u16, String> {
    match size_opt {
        Some("B") => Ok(operand_size::BYTE as u16),
        Some("W") | None => Ok(operand_size::WORD as u16),
        Some("L") => Ok(operand_size::LONG as u16),
        _ => Err("Invalid size specifier: expected .B, .W, or .L".to_string()),
    }
}

pub(super) fn split_two_operands(ops: &str) -> Result<(&str, &str), String> {
    match ops.split_once(',') {
        Some((a, b)) => Ok((a.trim(), b.trim())),
        None => Err(format!(
            "Expected 2 comma-separated operands, found: '{}'",
            ops
        )),
    }
}

pub(super) fn parse_dn(s: &str) -> Result<u8, String> {
    let clean = s.trim().to_ascii_uppercase();
    if clean.starts_with('D') && clean.len() == 2 {
        let digit = clean.chars().nth(1).unwrap_or(' ');
        if let Some(d) = digit.to_digit(cpu::state::REGISTER_COUNT as u32) {
            return Ok(d as u8);
        }
    }
    Err(format!("Expected data register D0-D7, found: '{}'", s))
}

pub(super) fn parse_an(s: &str) -> Result<u8, String> {
    let clean = s.trim().to_ascii_uppercase();
    if clean == "SP" {
        return Ok(cpu::state::REGISTER_STACK_POINTER as u8);
    }
    if clean.starts_with('A') && clean.len() == 2 {
        let digit = clean.chars().nth(1).unwrap_or(' ');
        if let Some(d) = digit.to_digit(cpu::state::REGISTER_COUNT as u32) {
            return Ok(d as u8);
        }
    }
    Err(format!("Expected address register A0-A7, found: '{}'", s))
}

pub(super) fn parse_imm(s: &str) -> Result<u32, String> {
    let clean = s.trim().trim_start_matches('#');
    let (is_neg, rest) = if let Some(stripped) = clean.strip_prefix('-') {
        (true, stripped)
    } else {
        (false, clean)
    };

    let val = if let Some(hex_str) = rest
        .strip_prefix('$')
        .or_else(|| rest.strip_prefix("0x"))
        .or_else(|| rest.strip_prefix("0X"))
    {
        u32::from_str_radix(hex_str, 16)
            .map_err(|_| format!("Invalid immediate hex value: '{}'", s))?
    } else if let Ok(dec) = rest.parse::<u32>() {
        dec
    } else {
        u32::from_str_radix(rest, 16).map_err(|_| format!("Invalid immediate value: '{}'", s))?
    };

    if is_neg {
        Ok((-(val as i32)) as u32)
    } else {
        Ok(val)
    }
}

pub(super) fn parse_trap_vector(s: &str) -> Result<u16, String> {
    let clean = s.trim().trim_start_matches('#');
    clean
        .parse::<u16>()
        .map_err(|_| format!("Invalid TRAP vector: '{}'", s))
}

pub(super) fn parse_branch_target(s: &str) -> Result<u32, String> {
    let clean = s.trim().trim_start_matches('$');
    u32::from_str_radix(clean, 16).map_err(|_| format!("Invalid branch target address: '{}'", s))
}

pub(super) fn parse_ea(s: &str) -> Result<(u8, u8, Vec<u16>), String> {
    parse_ea_sized(s, true, false)
}

pub(super) fn parse_ea_sized(
    s: &str,
    is_word: bool,
    is_long: bool,
) -> Result<(u8, u8, Vec<u16>), String> {
    let clean = s.trim().to_ascii_uppercase();

    // 1. Data Register Direct: Dn
    if let Ok(reg) = parse_dn(&clean) {
        return Ok((mode::DATA_REGISTER, reg, Vec::new()));
    }

    // 2. Address Register Direct: An
    if let Ok(reg) = parse_an(&clean) {
        return Ok((mode::ADDRESS_REGISTER, reg, Vec::new()));
    }

    // 3. Address Register Indirect Postincrement: (An)+
    if clean.ends_with(")+") && clean.starts_with('(') {
        let inner = &clean[1..clean.len() - 2];
        let reg = parse_an(inner)?;
        return Ok((mode::POSTINCREMENT, reg, Vec::new()));
    }

    // 4. Address Register Indirect Predecrement: -(An)
    if clean.starts_with("-(") && clean.ends_with(')') {
        let inner = &clean[2..clean.len() - 1];
        let reg = parse_an(inner)?;
        return Ok((mode::PREDECREMENT, reg, Vec::new()));
    }

    // 5. Address Register Indirect: (An)
    if clean.starts_with('(') && clean.ends_with(')') {
        let inner = &clean[1..clean.len() - 1];
        if let Ok(reg) = parse_an(inner) {
            return Ok((mode::INDIRECT, reg, Vec::new()));
        }
    }

    // 6. Immediate Data: #$val or #val
    if clean.starts_with('#') {
        let val = parse_imm(&clean)?;
        if is_long {
            return Ok((
                mode::EXTENDED,
                extended_mode::IMMEDIATE,
                vec![(val >> 16) as u16, val as u16],
            ));
        } else if is_word {
            return Ok((mode::EXTENDED, extended_mode::IMMEDIATE, vec![val as u16]));
        } else {
            // Byte immediate occupies full 16-bit extension word (low byte)
            return Ok((
                mode::EXTENDED,
                extended_mode::IMMEDIATE,
                vec![val as u8 as u16],
            ));
        }
    }

    // 7. Absolute Long or Word: $123456, ($123456).L, ($1234).W
    let is_explicit_long = clean.ends_with(".L");
    let is_explicit_word = clean.ends_with(".W");
    let mut inner = clean.as_str();
    if is_explicit_long {
        inner = &inner[..inner.len() - 2];
    } else if is_explicit_word {
        inner = &inner[..inner.len() - 2];
    }
    let inner = inner.trim();
    let inner = if inner.starts_with('(') && inner.ends_with(')') {
        inner[1..inner.len() - 1].trim()
    } else {
        inner
    };
    let hex_clean = inner.trim_start_matches('$');
    if let Ok(addr) = u32::from_str_radix(hex_clean, 16) {
        if addr > 0xFFFF || is_explicit_long || is_long {
            return Ok((
                mode::EXTENDED,
                extended_mode::ABSOLUTE_LONG,
                vec![(addr >> 16) as u16, addr as u16],
            ));
        } else {
            return Ok((
                mode::EXTENDED,
                extended_mode::ABSOLUTE_WORD,
                vec![addr as u16],
            ));
        }
    }

    Err(format!("Unrecognized effective address operand: '{}'", s))
}
