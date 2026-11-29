//! Temporary configurations: the section an earlier version left in `.arro/run.toml`, and
//! the text the state of the window keeps them in.

use runner::{
    RunConfig, format_temporary_configs, load_config_store, parse_temporary_configs, save_configs,
};
use test_support::TempDir;

fn config(name: &str) -> RunConfig {
    RunConfig {
        name: name.into(),
        provider: "any".into(),
        assemble_first: false,
        ..RunConfig::default()
    }
}

#[test]
fn an_earlier_file_hands_its_temporary_configurations_over() {
    let dir = TempDir::new("runner-temporary-legacy");
    let file = dir.path().join(".arro").join("run.toml");
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(
        &file,
        "[[run]]\nname = \"Saved\"\nprovider = \"any\"\n\n\
         [[temporary]]\nname = \"Main\"\nprovider = \"any\"\n",
    )
    .unwrap();

    let store = load_config_store(&file).unwrap();

    assert_eq!(store.configs.len(), 1);
    assert_eq!(store.temporary.len(), 1);
    assert_eq!(store.temporary[0].name, "Main");
}

#[test]
fn saving_stored_configurations_drops_the_temporary_section() {
    let dir = TempDir::new("runner-temporary-dropped");
    let file = dir.path().join("run.toml");
    std::fs::write(
        &file,
        "[[run]]\nname = \"Saved\"\nprovider = \"any\"\n\n\
         [[temporary]]\nname = \"Main\"\nprovider = \"any\"\n",
    )
    .unwrap();

    save_configs(&file, &[config("Saved"), config("Other")]).unwrap();

    let text = std::fs::read_to_string(&file).unwrap();
    assert!(!text.contains("temporary"), "{text}");
    let loaded = load_config_store(&file).unwrap();
    assert_eq!(loaded.configs.len(), 2);
    assert!(loaded.temporary.is_empty());
}

#[test]
fn an_earlier_file_keeps_the_last_five_temporary_configurations() {
    let dir = TempDir::new("runner-temporary-limit");
    let file = dir.path().join("run.toml");
    let mut text = String::new();
    for number in 1..=7 {
        text.push_str(&format!(
            "[[temporary]]\nname = \"Temporary {number}\"\nprovider = \"any\"\n\n"
        ));
    }
    std::fs::write(&file, text).unwrap();

    let loaded = load_config_store(&file).unwrap();

    let names: Vec<&str> = loaded
        .temporary
        .iter()
        .map(|config| config.name.as_str())
        .collect();
    assert_eq!(
        names,
        [
            "Temporary 3",
            "Temporary 4",
            "Temporary 5",
            "Temporary 6",
            "Temporary 7"
        ]
    );
}

#[test]
fn temporary_configurations_survive_a_round_trip_in_the_state_text() {
    let configs = vec![config("Main"), config("Probe")];

    let text = format_temporary_configs(&configs).unwrap();

    assert_eq!(parse_temporary_configs(&text).unwrap(), configs);
}

#[test]
fn the_state_text_keeps_the_last_five_temporary_configurations() {
    let configs: Vec<RunConfig> = (1..=7)
        .map(|number| config(&format!("Temporary {number}")))
        .collect();

    let text = format_temporary_configs(&configs).unwrap();

    let names: Vec<String> = parse_temporary_configs(&text)
        .unwrap()
        .into_iter()
        .map(|config| config.name)
        .collect();
    assert_eq!(
        names,
        [
            "Temporary 3",
            "Temporary 4",
            "Temporary 5",
            "Temporary 6",
            "Temporary 7"
        ]
    );
}

#[test]
fn an_empty_state_text_is_an_empty_list() {
    assert!(parse_temporary_configs("").unwrap().is_empty());
    assert!(parse_temporary_configs("  \n").unwrap().is_empty());
}

#[test]
fn a_broken_state_text_is_an_error() {
    assert!(parse_temporary_configs("not [ toml").is_err());
}
