use denise::{decode_dual_playfield, decode_ehb, decode_ham6};

#[test]
fn palette_dual_ham_and_half_brite_match_book_color_rules() {
    let mut palette = [0; 32];
    for (index, color) in palette.iter_mut().enumerate() {
        *color = index as u16;
    }
    for first in 0..8u8 {
        for second in 0..8u8 {
            let data = (first & 1)
                | ((second & 1) << 1)
                | ((first & 2) << 1)
                | ((second & 2) << 2)
                | ((first & 4) << 2)
                | ((second & 4) << 3);
            assert_eq!(
                decode_dual_playfield(data, &palette, false),
                if first != 0 {
                    u16::from(first)
                } else if second != 0 {
                    8 + u16::from(second)
                } else {
                    0
                }
            );
            assert_eq!(
                decode_dual_playfield(data, &palette, true),
                if second != 0 {
                    8 + u16::from(second)
                } else {
                    u16::from(first)
                }
            );
        }
    }
    palette[5] = 0xf97;
    assert_eq!(decode_ehb(5, &palette), 0xf97);
    assert_eq!(decode_ehb(0x25, &palette), 0x743);
    let mut held = 0;
    for (code, expected) in [(5, 0xf97), (0x12, 0xf92), (0x23, 0x392), (0x34, 0x342)] {
        assert_eq!(decode_ham6(code, &palette, &mut held), expected);
    }
}

#[test]
fn dual_playfield_lookup_ignores_upper_bits_and_reads_the_current_palette() {
    let mut palette = [0; 32];
    for (index, color) in palette.iter_mut().enumerate() {
        *color = index as u16;
    }
    // PF1 bits occupy positions 0, 2, 4; PF2 bits occupy positions 1, 3, 5.
    for first in 0..8u8 {
        for second in 0..8u8 {
            let data = (first & 1)
                | ((first & 2) << 1)
                | ((first & 4) << 2)
                | ((second & 1) << 1)
                | ((second & 2) << 2)
                | ((second & 4) << 3);
            for upper in [0, 0x40, 0x80, 0xc0] {
                assert_eq!(
                    decode_dual_playfield(data | upper, &palette, false),
                    u16::from(if first != 0 || second == 0 {
                        first
                    } else {
                        8 + second
                    })
                );
                assert_eq!(
                    decode_dual_playfield(data | upper, &palette, true),
                    u16::from(if second != 0 { 8 + second } else { first })
                );
            }
        }
    }
    assert_eq!(decode_dual_playfield(2, &palette, true), 9);
    palette[9] = 0xabc;
    assert_eq!(decode_dual_playfield(2, &palette, true), 0xabc);
}
