#[path = "build/artwork.rs"]
mod artwork;

fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    let suffix = if cfg!(feature = "development") {
        "-dev"
    } else {
        ""
    };
    println!(
        "cargo::rustc-env=INK_VERSION={}{suffix}",
        env!("CARGO_PKG_VERSION")
    );
    artwork::compile();
    #[cfg(feature = "network")]
    auth_origin();
}

#[cfg(feature = "network")]
fn auth_origin() {
    const KEY: &str = "LICHESS_INK_AUTH_ORIGIN";
    println!("cargo::rerun-if-env-changed={KEY}");
    let origin = std::env::var(KEY).expect("Set LICHESS_INK_AUTH_ORIGIN or build through mise");

    // The browser and Worker compare the serialized origin exactly.
    assert!(
        url::Url::parse(&origin).is_ok_and(|url| {
            url.scheme() == "https" && url.origin().ascii_serialization() == origin
        }),
        "{KEY} must be a bare HTTPS auth origin, e.g. https://relay.example.org (no trailing slash)"
    );
    println!("cargo::rustc-env=INK_VALIDATED_AUTH_ORIGIN={origin}");
}
