//! Stamps the app with the release it is, and gives the Windows executable its
//! icon, name and version.

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-env-changed=MULTIBOT_VERSION");
    println!("cargo:rerun-if-env-changed=MULTIBOT_RELEASE");
    let version = std::env::var("MULTIBOT_VERSION")
        .ok()
        .filter(|version| !version.is_empty())
        .unwrap_or_else(|| "0.0.0".to_owned());
    println!("cargo:rustc-env=MULTIBOT_VERSION={version}");
    #[cfg(windows)]
    windows(&version);
}

#[cfg(windows)]
fn windows(version: &str) {
    use winresource::{VersionInfo, WindowsResource};

    let icon = "../build/icon.ico";
    println!("cargo:rerun-if-changed={icon}");
    // Four numbers and nothing else: 1.2.3-nightly.4 is 1.2.3.4.
    let number = version
        .split(|part: char| !part.is_ascii_digit())
        .filter(|part| !part.is_empty())
        .chain(std::iter::repeat("0"))
        .take(4)
        .fold(0, |number: u64, part| {
            number << 16 | part.parse::<u64>().unwrap_or(0) & 0xffff
        });
    WindowsResource::new()
        .set_icon(icon)
        .set("ProductName", "Multibot")
        .set("FileDescription", "Multibot")
        .set("CompanyName", "smallmodelslab")
        .set("FileVersion", version)
        .set("ProductVersion", version)
        .set_version_info(VersionInfo::FILEVERSION, number)
        .set_version_info(VersionInfo::PRODUCTVERSION, number)
        .compile()
        .expect("the icon can be added");
}
