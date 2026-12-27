//! What the start-up record says about the app and the machine.

use serde_json::{Value, json};

use crate::record::Fields;

pub(crate) fn startup(product: &str, version: &str) -> Fields {
    let (os_version, device_model) = os();
    let Value::Object(fields) = json!({
        "product": product,
        "commit": version.split_once('+').map(|(_, commit)| commit),
        "platform": std::env::consts::OS,
        "osVersion": os_version,
        "deviceModel": device_model,
        "arch": std::env::consts::ARCH,
        "locale": sys_locale::get_locale(),
        "pid": std::process::id(),
    }) else {
        unreachable!("the start-up fields are an object")
    };
    fields
}

/// The OS version and device model.
#[cfg(target_os = "macos")]
fn os() -> (Option<String>, Option<String>) {
    let output = std::process::Command::new("/usr/sbin/sysctl")
        .args(["-n", "kern.osproductversion", "hw.model"])
        .output()
        .ok()
        .and_then(|output| String::from_utf8(output.stdout).ok())
        .unwrap_or_default();
    let mut lines = output.lines().map(str::trim).map(str::to_owned);
    (lines.next(), lines.next())
}

#[cfg(windows)]
fn os() -> (Option<String>, Option<String>) {
    use windows_registry::LOCAL_MACHINE;
    let read = |path, names: &[&str]| {
        let key = LOCAL_MACHINE.open(path).ok()?;
        let values: Vec<String> = names
            .iter()
            .filter_map(|name| key.get_string(name).ok())
            .collect();
        Some(values.join(" "))
    };
    (
        read(
            r"SOFTWARE\Microsoft\Windows NT\CurrentVersion",
            &["ProductName", "DisplayVersion", "CurrentBuild"],
        ),
        read(
            r"HARDWARE\DESCRIPTION\System\BIOS",
            &["SystemManufacturer", "SystemProductName"],
        ),
    )
}

#[cfg(not(any(target_os = "macos", windows)))]
fn os() -> (Option<String>, Option<String>) {
    let release = std::fs::read_to_string("/etc/os-release")
        .ok()
        .and_then(|release| {
            release.lines().find_map(|line| {
                line.strip_prefix("PRETTY_NAME=")
                    .map(|name| name.trim_matches('"').to_owned())
            })
        });
    let model = std::fs::read_to_string("/sys/devices/virtual/dmi/id/product_name")
        .ok()
        .map(|model| model.trim().to_owned());
    (release, model)
}
