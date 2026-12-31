// Copyright (c) Michael Grier.

use std::path::Path;

fn pin_value() -> serde_json::Value {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tlc-toolchain.json");
    let text = std::fs::read_to_string(&path).expect("pin file is readable");
    serde_json::from_str(&text).expect("pin file is JSON")
}

#[test]
fn pin_states_that_changing_a_digest_is_a_breaking_change() {
    let pin = pin_value();
    let statement = pin["breaking_change"].as_str().expect("breaking_change");
    assert!(
        statement.contains("Changing a JDK digest is a breaking change"),
        "{statement}"
    );
}

#[test]
fn jdk_entry_names_vendor_build_archive_url_and_digest() {
    let jdk = &pin_value()["jdk"];
    assert_eq!(jdk["vendor"], "Microsoft Build of OpenJDK");
    assert_eq!(jdk["build"], "25.0.5.1+2-LTS");
    assert_eq!(jdk["target"], "x86_64-pc-windows-msvc");
    assert_eq!(jdk["archive"], "zip");
    assert_eq!(
        jdk["archive_url"],
        "https://aka.ms/download-jdk/microsoft-jdk-25.0.5.1-1-windows-x64.zip"
    );
    assert!(jdk.get("sha256").is_some(), "sha256 field is named");
    let url = jdk["archive_url"].as_str().expect("archive_url");
    assert!(
        url.ends_with(".zip"),
        "the pin names the zip archive, not an installer"
    );
}

#[test]
fn jdk_archive_digest_is_the_hash_of_the_host_zip() {
    let jdk = &pin_value()["jdk"];
    assert_eq!(
        jdk["sha256"],
        "0c5f4cbd780990d48727d7b65a7be042936548938b286587748f1c71415cf8ee"
    );
    let rule = jdk["installed_tree"].as_str().expect("installed_tree");
    assert!(rule.contains("25.0.5.1+2-LTS"));
    assert!(rule.contains("archive digest identifies the zip, not java.exe"));
    assert!(rule.contains("installer path is not the pin"));
    assert!(rule.contains("PATH is not searched"));
}

#[test]
fn tlc_entry_names_the_release_and_the_download_url() {
    let tlc = &pin_value()["tlc"];
    assert_eq!(tlc["asset"], "tla2tools.jar");
    assert_eq!(tlc["version"], "1.8.0");
    assert_eq!(
        tlc["asset_url"],
        "https://github.com/tlaplus/tlaplus/releases/download/v1.8.0/tla2tools.jar"
    );
    assert_eq!(
        tlc["release_api"],
        "https://api.github.com/repos/tlaplus/tlaplus/releases/tags/v1.8.0"
    );
    assert!(tlc.get("sha256").is_none(), "a TLC digest is not a pin");
}
