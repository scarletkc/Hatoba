pub use hatoba_local::system::default_user;

fn first_non_blank(candidates: impl IntoIterator<Item = Option<String>>) -> Option<String> {
    candidates
        .into_iter()
        .flatten()
        .map(|c| c.trim().to_owned())
        .find(|c| !c.is_empty())
}

/// macOS gives the Computer Name from System Settings, Windows `COMPUTERNAME`, Linux `HOSTNAME` or
/// `/etc/hostname`. A GUI app on macOS has none of the environment variables a shell sets, and no
/// `/etc/hostname`.
pub fn device_name() -> String {
    first_non_blank([
        computer_name(),
        std::env::var("COMPUTERNAME").ok(),
        std::env::var("HOSTNAME").ok(),
        std::fs::read_to_string("/etc/hostname").ok(),
    ])
    .unwrap_or_else(|| "Hatoba".to_owned())
}

/// What System Settings → General → About shows as the name, falling back to the Bonjour host
/// name when no Computer Name is set. `scutil` is the supported command line for both and needs
/// no extra dependency.
#[cfg(target_os = "macos")]
fn computer_name() -> Option<String> {
    let scutil = |key: &str| {
        let out = std::process::Command::new("/usr/sbin/scutil")
            .args(["--get", key])
            .output()
            .ok()?;
        out.status
            .success()
            .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
    };
    // Lazy, so the second `scutil` runs only when the first gives no name.
    first_non_blank(["ComputerName", "LocalHostName"].into_iter().map(scutil))
}

#[cfg(not(target_os = "macos"))]
fn computer_name() -> Option<String> {
    None
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct OsVersion {
    /// On Linux: one of `DISTRIBUTIONS`, or `other`.
    pub distribution: Option<&'static str>,
    pub number: Option<String>,
}

/// Windows numbers both 10 and 11 as 10.0, which leaves the build to tell them apart.
#[cfg(windows)]
pub fn os_version() -> OsVersion {
    let version = if super::native_menu::windows_build() >= 22000 {
        "11"
    } else {
        "10"
    };
    OsVersion {
        number: Some(version.to_owned()),
        ..OsVersion::default()
    }
}

#[cfg(target_os = "macos")]
pub fn os_version() -> OsVersion {
    let version = std::process::Command::new("/usr/bin/sw_vers")
        .arg("-productVersion")
        .output()
        .map(|out| String::from_utf8_lossy(&out.stdout).into_owned())
        .unwrap_or_default();
    let major = version.trim().split('.').next().unwrap_or_default();
    OsVersion {
        number: (!major.is_empty()).then(|| major.to_owned()),
        ..OsVersion::default()
    }
}

#[cfg(target_os = "linux")]
pub fn os_version() -> OsVersion {
    let read = std::fs::read_to_string;
    linux_version(
        &read("/etc/os-release")
            .or_else(|_| read("/usr/lib/os-release"))
            .unwrap_or_default(),
    )
}

/// The `ID`s of common distributions. Any other goes by `other`, because a rare one could tell who
/// its user is.
#[cfg(any(target_os = "linux", test))]
pub const DISTRIBUTIONS: &[&str] = &[
    "ubuntu",
    "debian",
    "linuxmint",
    "fedora",
    "arch",
    "manjaro",
    "endeavouros",
    "cachyos",
    "opensuse-tumbleweed",
    "opensuse-leap",
    "pop",
    "zorin",
    "elementary",
    "neon",
    "kali",
    "nixos",
    "gentoo",
    "void",
    "deepin",
    "uos",
    "openkylin",
    "steamos",
    "bazzite",
    "rhel",
    "centos",
    "rocky",
    "almalinux",
];

#[cfg(any(target_os = "linux", test))]
fn linux_version(os_release: &str) -> OsVersion {
    let value = |name: &str| {
        os_release.lines().find_map(|line| {
            let value = line.trim().strip_prefix(name)?.strip_prefix('=')?;
            Some(value.trim_matches(['"', '\'']))
        })
    };
    let known = DISTRIBUTIONS.iter().find(|id| value("ID") == Some(id));
    OsVersion {
        distribution: Some(known.copied().unwrap_or("other")),
        number: known
            .and_then(|_| value("VERSION_ID"))
            .and_then(release_number),
    }
}

/// `3.7` of `3.7.13`. None for the date of a snapshot, as openSUSE Tumbleweed has.
#[cfg(any(target_os = "linux", test))]
fn release_number(version: &str) -> Option<String> {
    let mut parts = version.split('.');
    let numeric = |part: &str, max: usize| {
        (1..=max).contains(&part.len()) && part.bytes().all(|b| b.is_ascii_digit())
    };
    let major = parts.next().filter(|part| numeric(part, 4))?;
    Some(match parts.next().filter(|part| numeric(part, 2)) {
        Some(minor) => format!("{major}.{minor}"),
        None => major.to_owned(),
    })
}

/// macOS asks the system, because a Finder-launched app has no `LANG` or `LC_ALL`.
pub fn locale() -> String {
    first_non_blank([preferred_language(), env_locale()])
        .unwrap_or_default()
        .to_lowercase()
}

fn env_locale() -> Option<String> {
    std::env::var("LANG")
        .or_else(|_| std::env::var("LC_ALL"))
        .ok()
}

#[cfg(target_os = "macos")]
fn preferred_language() -> Option<String> {
    objc2_foundation::NSLocale::preferredLanguages()
        .firstObject()
        .map(|lang| lang.to_string())
}

#[cfg(not(target_os = "macos"))]
fn preferred_language() -> Option<String> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn linux_is_named_by_a_common_distribution_and_its_release() {
        let named = |text: &str| {
            let version = linux_version(text);
            (version.distribution.unwrap(), version.number)
        };
        let number = |text: &str| Some(text.to_owned());
        assert_eq!(
            named("NAME=\"Ubuntu\"\nVERSION_ID=\"24.04\"\nID=ubuntu\nID_LIKE=debian\n"),
            ("ubuntu", number("24.04"))
        );
        assert_eq!(
            named("ID='steamos'\nVERSION_ID=3.7.13"),
            ("steamos", number("3.7"))
        );
        assert_eq!(named("ID=arch\nBUILD_ID=rolling"), ("arch", None));
        assert_eq!(
            named("ID=\"opensuse-tumbleweed\"\nVERSION_ID=\"20261224\""),
            ("opensuse-tumbleweed", None)
        );
        assert_eq!(
            named("ID=homemade\nID_LIKE=arch\nVERSION_ID=7"),
            ("other", None)
        );
        assert_eq!(named(""), ("other", None));
    }

    #[test]
    fn the_first_candidate_with_text_wins() {
        let pick = |c: [Option<&str>; 3]| first_non_blank(c.map(|c| c.map(str::to_owned)));
        assert_eq!(
            pick([Some("Yun's MacBook"), Some("host"), None]),
            Some("Yun's MacBook".into())
        );
        assert_eq!(
            pick([None, Some(" \n"), Some(" host\n")]),
            Some("host".into())
        );
        assert_eq!(pick([Some(""), None, Some("  ")]), None);
    }

    #[test]
    fn candidates_after_the_first_with_text_are_not_read() {
        let read = std::cell::RefCell::new(Vec::new());
        let candidate = |key: &'static str| {
            read.borrow_mut().push(key);
            (key != "Blank").then(|| key.to_owned())
        };
        let name = first_non_blank(
            ["Blank", "ComputerName", "LocalHostName"]
                .into_iter()
                .map(candidate),
        );
        assert_eq!(name, Some("ComputerName".into()));
        assert_eq!(*read.borrow(), ["Blank", "ComputerName"]);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn macos_reports_a_preferred_language() {
        let lang = preferred_language().expect("macOS always has a preferred language");
        assert!(lang.len() >= 2, "{lang}");
        assert_eq!(locale(), lang.to_lowercase());
    }

    #[test]
    fn a_device_always_has_a_name() {
        assert!(!device_name().trim().is_empty());
    }
}
