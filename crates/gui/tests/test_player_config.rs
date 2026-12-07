#![allow(clippy::unwrap_used, clippy::panic)]

use gui::player_config::{ConfigurationCatalog, InputSource, PortBinding};
use save_state::launch::DeviceKind;

#[test]
fn full_catalog_validation_rejects_broken_identities_and_unused_mapping_fields() {
    assert!(ConfigurationCatalog::default().validate_all().is_ok());
    let rejected = |edit: fn(&mut ConfigurationCatalog), expected: &str| {
        let mut catalog = ConfigurationCatalog::default();
        let mut unused = catalog.mappings[0].clone();
        unused.id = "unused".into();
        catalog.mappings.push(unused);
        edit(&mut catalog);
        assert!(catalog.validate_all().unwrap_err().contains(expected));
    };
    rejected(
        |c| c.selected = "missing".into(),
        "Select an existing configuration",
    );
    rejected(
        |c| c.configurations[0].controls.host.mouse_sensitivity = 0.05,
        "Mouse sensitivity must be between 0.1 and 4",
    );
    rejected(
        |c| {
            c.selected.clear();
            c.configurations[0].id.clear();
        },
        "Configuration identities",
    );
    rejected(
        |c| c.configurations.push(c.configurations[0].clone()),
        "Configuration identities",
    );
    rejected(
        |c| c.mappings[2].id.clear(),
        "Mappings require unique identities",
    );
    rejected(
        |c| c.mappings[2].id = "arrows".into(),
        "Mappings require unique identities",
    );
    rejected(
        |c| c.mappings[2].name.clear(),
        "Mappings require unique identities",
    );
    rejected(|c| c.mappings[2].keys[0] = 0x80, "supported mapping keys");
    rejected(|c| c.mappings[2].buttons[0] = 16, "supported mapping keys");
    rejected(|c| c.mappings[2].axes[0] = 16, "supported mapping keys");
    rejected(|c| c.mappings[2].threshold = 0.05, "supported mapping keys");
}

#[test]
fn configuration_rejects_ambiguous_devices_keys_and_frontend_actions() {
    use gui::player_config::{FrontendAction, GamepadShortcut};
    fn rejected(
        change: impl FnOnce(&mut ConfigurationCatalog, &mut gui::player_config::NamedConfiguration),
        expected: &str,
    ) {
        let mut catalog = ConfigurationCatalog::default();
        let mut configuration = catalog.selected().unwrap().clone();
        change(&mut catalog, &mut configuration);
        assert!(
            catalog
                .validate(&configuration)
                .err()
                .unwrap_or_else(|| panic!("Accepted invalid configuration: {expected}"))
                .contains(expected),
            "{expected}"
        );
    }
    rejected(|_, c| c.launch.drives[0] = false, "DF0");
    rejected(|_, c| c.name.clear(), "configuration name");
    rejected(
        |_, c| c.controls.ports[1] = c.controls.ports[0].clone(),
        "one system mouse",
    );
    rejected(
        |_, c| c.controls.ports[0].source = InputSource::None,
        "compatible",
    );
    rejected(
        |_, c| c.controls.ports[0] = c.controls.ports[1].clone(),
        "conflicting destinations",
    );
    rejected(
        |_, c| c.controls.ports[1].source = InputSource::Keyboard("missing".into()),
        "existing input mapping",
    );
    let pad = PortBinding {
        device: DeviceKind::Joystick,
        source: InputSource::Gamepad {
            identity: "pad".into(),
            mapping: "arrows".into(),
        },
    };
    rejected(
        |_, c| c.controls.ports = [pad.clone(), pad.clone()],
        "different available controller",
    );
    rejected(
        |catalog, c| {
            c.controls.ports[1] = pad.clone();
            catalog.mappings[0].threshold = 0.05;
        },
        "threshold",
    );
    rejected(
        |_, c| {
            c.controls.ports[1] = pad.clone();
            c.controls.host.gamepad_shortcuts.push(GamepadShortcut {
                identity: "pad".into(),
                button: 0,
                action: FrontendAction::Pause,
            });
        },
        "conflicting frontend/joystick",
    );
    rejected(
        |_, c| {
            let s = GamepadShortcut {
                identity: "other".into(),
                button: 9,
                action: FrontendAction::Pause,
            };
            c.controls.host.gamepad_shortcuts = vec![s.clone(), s];
        },
        "conflicting frontend/joystick",
    );
    rejected(
        |_, c| c.controls.host.keyboard = vec![(0x20.into(), 0x80)],
        "7-bit",
    );
    rejected(
        |_, c| c.controls.host.keyboard = vec![(0x20.into(), 0x21), (0x20.into(), 0x22)],
        "unique physical",
    );
    rejected(
        |_, c| c.controls.host.keyboard = vec![(0x4c.into(), 0x20)],
        "joystick key",
    );
    rejected(
        |_, c| c.controls.host.frontend.pause = "missing-key".into(),
        "physical frontend key",
    );
    rejected(
        |_, c| c.controls.host.frontend.pause = "F12".into(),
        "reserved",
    );
    rejected(
        |_, c| c.controls.host.frontend.pause = c.controls.host.frontend.save.clone(),
        "different keys",
    );
    rejected(
        |_, c| {
            c.controls.host.frontend.pause = "A".into();
            c.controls.host.keyboard = vec![(0x20.into(), 0x21)];
        },
        "keyboard override",
    );
    for key in ["ArrowUp", "ArrowDown", "ArrowLeft", "ArrowRight"] {
        rejected(
            |_, c| c.controls.host.frontend.pause = key.into(),
            "joystick mapping",
        );
    }
    let catalog = ConfigurationCatalog::default();
    let mut valid = catalog.selected().unwrap().clone();
    valid.controls.ports[1] = pad;
    valid.controls.host.gamepad_shortcuts.push(GamepadShortcut {
        identity: "pad".into(),
        button: 9,
        action: FrontendAction::Pause,
    });
    assert!(catalog.validate(&valid).is_ok());
}

#[test]
fn packaging_accepts_f12_for_the_player_and_checks_conflicting_bindings() {
    let catalog = ConfigurationCatalog::default();
    let mut profile = catalog.selected().unwrap().clone();
    profile.controls.host.frontend.pause = "F12".into();
    assert!(catalog.validate(&profile).unwrap_err().contains("reserved"));
    assert!(catalog.validate_for_package(&profile).is_ok());
    profile
        .controls
        .host
        .keyboard
        .push((gui::host_keys::HostKey::Position("F12".into()), 0x20));
    assert!(catalog
        .validate_for_package(&profile)
        .unwrap_err()
        .contains("keyboard override"));
    profile.controls.host.frontend.pause = "F5".into();
    assert!(catalog.validate_for_package(&profile).is_ok());
}
