//! Embed the release source commit when the build supplies it.
//!
//! `marqdo inspect --environment --json` reports the adjacent worker build
//! identity through the worker's offline `--build-info` command. The commit is
//! optional: a development build reports `null` rather than a guessed SHA.

fn main() {
    println!("cargo:rerun-if-env-changed=MARQDO_BUILD_SOURCE_SHA");
    let Ok(sha) = std::env::var("MARQDO_BUILD_SOURCE_SHA") else {
        return;
    };
    let sha = sha.trim();
    let valid = sha.len() == 40
        && sha
            .chars()
            .all(|ch| ch.is_ascii_hexdigit() && !ch.is_ascii_uppercase());
    if valid {
        println!("cargo:rustc-env=MARQDO_BUILD_SOURCE_SHA={sha}");
    } else {
        println!(
            "cargo:warning=MARQDO_BUILD_SOURCE_SHA is not a full lowercase 40-hex commit; \
             the worker build-info will not claim a source commit"
        );
    }
}
