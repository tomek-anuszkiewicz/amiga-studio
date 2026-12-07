#![allow(clippy::unwrap_used)]

use gui::game_library::GameManifest;

#[test]
fn manifest_rejects_extra_disk_fields_and_path_components() {
    let manifest = serde_json::json!({
        "id": "game", "title": "Game", "configuration": "standard",
        "disks": [{"id": "disk", "filename": "Original.adf"}],
        "mounted": ["disk", null, null, null],
    });
    assert!(serde_json::from_value::<GameManifest>(manifest.clone())
        .unwrap()
        .validate()
        .is_ok());
    let mut legacy = manifest.clone();
    legacy["disks"][0]["path"] = serde_json::json!("Original.adf");
    assert!(serde_json::from_value::<GameManifest>(legacy).is_err());
    for invalid in [
        "../escape.adf",
        "nested/disk.adf",
        "nested\\disk.adf",
        "C:escape.adf",
        "LPT1.adf",
        "CON.adf",
        "trailing.adf ",
        "wrong.txt",
    ] {
        let mut invalid_manifest = manifest.clone();
        invalid_manifest["disks"][0]["filename"] = serde_json::json!(invalid);
        assert!(
            serde_json::from_value::<GameManifest>(invalid_manifest)
                .unwrap()
                .validate()
                .is_err(),
            "{invalid}"
        );
    }
}
