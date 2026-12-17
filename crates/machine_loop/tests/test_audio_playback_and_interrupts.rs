#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! Paula Audio Machine Loop Integration Tests
//!
//! Tests audio channel DMA streaming from Chip RAM, period clock division,
//! sample buffer generation, and Level 4 interrupt signaling (AUD0DSR) to the CPU.

use config::custom_reg;
mod common;
use common::MachineHarness;

#[test]
fn test_audio_dma_playback_and_interrupt_propagation() {
    let mut harness = MachineHarness::new();

    let sample_addr: u32 = 0x005000;
    let sample_words = [0x7F80, 0x7F80, 0x7F80, 0x7F80]; // +127, -128 alternating

    // 1. Write PCM audio samples into Chip RAM
    for (i, &w) in sample_words.iter().enumerate() {
        harness
            .machine
            .memory_bus
            .memory
            .write_word_debug(sample_addr + (i as u32) * 2, w);
    }

    // 2. Program Paula Channel 0 registers:
    // AUD0LCH / AUD0LCL ($DFF0A0 / $DFF0A2)
    harness.machine.memory_bus.write_custom_word(
        custom_reg::agnus::REGISTER_AUD0LCH,
        (sample_addr >> 16) as u16,
    );
    harness.machine.memory_bus.write_custom_word(
        custom_reg::agnus::REGISTER_AUD0LCL,
        (sample_addr & 0xFFFF) as u16,
    );
    // AUD0LEN ($DFF0A4): 4 words
    harness
        .machine
        .memory_bus
        .write_custom_word(custom_reg::paula::REGISTER_AUD0LEN, 4);
    // AUD0PER ($DFF0A6): Period = 5 CCKs per sample byte
    harness
        .machine
        .memory_bus
        .write_custom_word(custom_reg::paula::REGISTER_AUD0PER, 5);
    // AUD0VOL ($DFF0A8): Full volume = 64
    harness
        .machine
        .memory_bus
        .write_custom_word(custom_reg::paula::REGISTER_AUD0VOL, 64);
    // Initial sample word write to prime DAT (AUD0DAT at $DFF0AA)
    harness
        .machine
        .memory_bus
        .write_custom_word(custom_reg::paula::REGISTER_AUD0DAT, 0x7F80);

    // 3. Enable Audio 0 Level 4 Interrupt in INTENA ($DFF09A): Master + AUD0 bit 7 -> $C080
    harness
        .machine
        .memory_bus
        .write_custom_word(custom_reg::paula::REGISTER_INTENA, 0xC080);

    // 4. Enable Audio 0 DMA in DMACON ($DFF096): Master + AUD0EN bit 0 -> $8201
    harness
        .machine
        .memory_bus
        .write_custom_word(custom_reg::paula::REGISTER_DMACON, 0x8201);
    harness.step_cck(2); // Commit pipeline mutations

    // Verify channel is active and configured
    assert_eq!(harness.machine.memory_bus.paula.audio.channels[0].len, 4);
    assert_eq!(harness.machine.memory_bus.paula.audio.channels[0].per, 5);
    assert_eq!(harness.machine.memory_bus.paula.audio.channels[0].vol, 64);

    // 5. Step machine loop across several periods
    let mut cck = 0;
    while (harness.machine.memory_bus.paula.interrupts.intreq & 0x0080) == 0 {
        harness.machine.step_cck();
        cck += 1;
        assert!(
            cck < 1000,
            "Timed out waiting for Paula Audio Channel 0 interrupt request"
        );
    }

    // 6. Verify Paula INTREQ bit 7 is set and CPU IPL resolves to Level 4
    assert_eq!(
        harness.machine.memory_bus.paula.interrupts.intreq & 0x0080,
        0x0080,
        "Audio Channel 0 buffer finish did not assert INTREQ bit 7"
    );
    assert_eq!(
        harness.machine.memory_bus.paula.pending_interrupt_level(),
        4,
        "CPU IPL should be Level 4 following Audio 0 interrupt"
    );

    // 7. The DMA startup IRQ can precede the first 44.1 kHz output instant.
    let clock_hz = u64::from(harness.machine.config.video_standard().color_clock_hz());
    let first_pcm_cck = clock_hz.div_ceil(44_100);
    while harness.machine.cck < first_pcm_cck {
        harness.machine.step_cck();
    }
    assert_eq!(
        harness.machine.memory_bus.paula.audio.samples_available() as u64,
        harness.machine.cck * 44_100 / clock_hz
    );
    assert!(
        harness.machine.memory_bus.paula.audio.samples_available() > 0,
        "Paula audio engine should have generated audio samples during playback"
    );
}

#[test]
fn test_audio_register_modifications_with_pipeline_delay() {
    let mut harness = MachineHarness::new();

    // Write period 120 and volume 45 to Channel 1 ($0B6, $0B8)
    harness
        .machine
        .memory_bus
        .write_custom_word(custom_reg::paula::REGISTER_AUD1PER, 120);
    harness
        .machine
        .memory_bus
        .write_custom_word(custom_reg::paula::REGISTER_AUD1VOL, 45);

    // Before stepping CCK, values are not committed
    harness.step_cck(2);

    // After 2 CCKs, values must be committed into Paula audio channel 1
    assert_eq!(harness.machine.memory_bus.paula.audio.channels[1].per, 120);
    assert_eq!(harness.machine.memory_bus.paula.audio.channels[1].vol, 45);
}
