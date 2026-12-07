#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use config::{
    A500Config, A500Preset, AgnusModel, ChipRamSize, DeniseModel, FastRamSize, PaulaModel,
    RtcModel, SlowRamSize, VideoStandard,
};

#[test]
fn test_default_config() {
    let config = A500Config::default();
    assert_eq!(config.active_preset(), A500Preset::Standard1Mb);
    assert_eq!(config.video_standard(), VideoStandard::Pal);
    assert_eq!(config.chip_ram(), ChipRamSize::Kb512);
    assert_eq!(config.slow_ram(), SlowRamSize::Kb512);
    assert_eq!(config.fast_ram(), FastRamSize::None);
    assert_eq!(config.rtc(), RtcModel::Msm6242b);
    assert_eq!(config.agnus_model(), AgnusModel::OcsPal8371);
    assert_eq!(config.denise_model(), DeniseModel::Ocs8362);
    assert_eq!(config.paula_model(), PaulaModel::Ocs8364);
}

#[test]
fn test_bare_512k_preset() {
    let config = A500Config::bare_512k(VideoStandard::Ntsc);
    assert_eq!(config.active_preset(), A500Preset::Bare512k);
    assert_eq!(config.video_standard(), VideoStandard::Ntsc);
    assert_eq!(config.chip_ram(), ChipRamSize::Kb512);
    assert_eq!(config.slow_ram(), SlowRamSize::None);
    assert_eq!(config.fast_ram(), FastRamSize::None);
    assert_eq!(config.rtc(), RtcModel::None);
    assert_eq!(config.agnus_model(), AgnusModel::OcsNtsc8370);
    assert_eq!(config.denise_model(), DeniseModel::Ocs8362);
}

#[test]
fn test_expanded_power_user_preset() {
    let config = A500Config::expanded_power_user(VideoStandard::Pal);
    assert_eq!(config.active_preset(), A500Preset::ExpandedPowerUser);
    assert_eq!(config.video_standard(), VideoStandard::Pal);
    assert_eq!(config.chip_ram(), ChipRamSize::Kb512);
    assert_eq!(config.slow_ram(), SlowRamSize::Kb512);
    assert_eq!(config.fast_ram(), FastRamSize::Mb4);
    assert_eq!(config.rtc(), RtcModel::Msm6242b);
}

#[test]
fn test_default_config_is_standard_1mb_pal() {
    let config = A500Config::default();
    assert_eq!(config.active_preset(), A500Preset::Standard1Mb);
    assert_eq!(config.video_standard(), VideoStandard::Pal);
    assert_eq!(config.chip_ram(), ChipRamSize::Kb512);
    assert_eq!(config.slow_ram(), SlowRamSize::Kb512);
    assert_eq!(config.fast_ram(), FastRamSize::None);
    assert_eq!(config.rtc(), RtcModel::Msm6242b);
}

#[test]
fn bare_512k_preset_excludes_slow_ram_fast_ram_and_rtc() {
    let config = A500Config::bare_512k(VideoStandard::Ntsc);
    assert_eq!(config.active_preset(), A500Preset::Bare512k);
    assert_eq!(config.video_standard(), VideoStandard::Ntsc);
    assert_eq!(config.chip_ram(), ChipRamSize::Kb512);
    assert_eq!(config.slow_ram(), SlowRamSize::None);
    assert_eq!(config.fast_ram(), FastRamSize::None);
    assert_eq!(config.rtc(), RtcModel::None);
}

#[test]
fn expanded_power_user_preset_includes_slow_ram_fast_ram_and_rtc() {
    let config = A500Config::expanded_power_user(VideoStandard::Pal);
    assert_eq!(config.active_preset(), A500Preset::ExpandedPowerUser);
    assert_eq!(config.video_standard(), VideoStandard::Pal);
    assert_eq!(config.chip_ram(), ChipRamSize::Kb512);
    assert_eq!(config.slow_ram(), SlowRamSize::Kb512);
    assert_eq!(config.fast_ram(), FastRamSize::Mb4);
    assert_eq!(config.rtc(), RtcModel::Msm6242b);
}

#[test]
fn test_apply_preset_mutation() {
    let mut config = A500Config::bare_512k(VideoStandard::Pal);
    assert_eq!(config.active_preset(), A500Preset::Bare512k);
    assert_eq!(config.rtc(), RtcModel::None);

    // Apply standard 1MB preset
    config.apply_preset(A500Preset::Standard1Mb);
    assert_eq!(config.active_preset(), A500Preset::Standard1Mb);
    assert_eq!(config.slow_ram(), SlowRamSize::Kb512);
    assert_eq!(config.rtc(), RtcModel::Msm6242b);
}
