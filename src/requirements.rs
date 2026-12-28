//! Finds programs and libraries the shell needs and says how to install them.

use std::ffi::CString;
use std::io::IsTerminal;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const SOBER_REF: &str = "https://dl.flathub.org/repo/appstream/org.vinegarhq.Sober.flatpakref";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Family {
    Arch,
    Debian,
    Fedora,
    Suse,
    Other,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Distro {
    family: Family,
    ubuntu: bool,
    /// SteamOS and the ostree systems replace the system as one image.
    image_based: bool,
}

/// Package names in the order Arch, Debian, Fedora, openSUSE.
type Packages = [&'static str; 4];

const FFMPEG: Packages = ["ffmpeg", "ffmpeg", "ffmpeg-free", "ffmpeg"];
const FLATPAK: Packages = ["flatpak"; 4];
const GRAPHICS: Packages = [
    "mesa vulkan-icd-loader",
    "libegl1 libgl1-mesa-dri libvulkan1 mesa-vulkan-drivers",
    "mesa-libEGL mesa-dri-drivers vulkan-loader mesa-vulkan-drivers",
    "Mesa-libEGL1 Mesa-dri libvulkan1",
];
const XKBCOMMON: (&str, Packages) = (
    "libxkbcommon.so.0",
    [
        "libxkbcommon",
        "libxkbcommon0",
        "libxkbcommon",
        "libxkbcommon0",
    ],
);
const WAYLAND: &[(&str, Packages)] = &[(
    "libwayland-client.so.0",
    [
        "wayland",
        "libwayland-client0",
        "libwayland-client",
        "libwayland-client0",
    ],
)];
const X11: &[(&str, Packages)] = &[
    ("libX11.so.6", ["libx11", "libx11-6", "libX11", "libX11-6"]),
    (
        "libX11-xcb.so.1",
        ["libx11", "libx11-xcb1", "libX11-xcb", "libX11-xcb1"],
    ),
    (
        "libXcursor.so.1",
        ["libxcursor", "libxcursor1", "libXcursor", "libXcursor1"],
    ),
    ("libXi.so.6", ["libxi", "libxi6", "libXi", "libXi6"]),
    (
        "libxkbcommon-x11.so.0",
        [
            "libxkbcommon-x11",
            "libxkbcommon-x11-0",
            "libxkbcommon-x11",
            "libxkbcommon-x11-0",
        ],
    ),
];

impl Distro {
    fn current() -> Self {
        let text = std::fs::read_to_string("/etc/os-release")
            .or_else(|_| std::fs::read_to_string("/usr/lib/os-release"))
            .unwrap_or_default();
        Self::parse(&text, Path::new("/run/ostree-booted").exists())
    }

    fn parse(os_release: &str, ostree: bool) -> Self {
        let field = |name: &str| {
            os_release
                .lines()
                .find_map(|line| line.strip_prefix(name)?.strip_prefix('='))
                .unwrap_or_default()
                .trim_matches(['"', '\''])
                .to_owned()
        };
        let id = field("ID");
        let like = field("ID_LIKE");
        let ids: Vec<&str> = std::iter::once(id.as_str())
            .chain(like.split_whitespace())
            .collect();
        let family = ids
            .iter()
            .find_map(|id| match *id {
                "arch" => Some(Family::Arch),
                "debian" | "ubuntu" => Some(Family::Debian),
                "fedora" | "rhel" => Some(Family::Fedora),
                "suse" | "opensuse" | "opensuse-tumbleweed" | "opensuse-leap" => Some(Family::Suse),
                _ => None,
            })
            .unwrap_or(Family::Other);
        Self {
            family,
            ubuntu: ids.contains(&"ubuntu"),
            image_based: ostree || id == "steamos",
        }
    }

    fn install(self, packages: Packages) -> String {
        match (self.family, self.image_based) {
            (Family::Arch, false) => format!("sudo pacman -S --needed {}", packages[0]),
            (Family::Debian, _) => format!("sudo apt install {}", packages[1]),
            (Family::Fedora, false) => format!("sudo dnf install {}", packages[2]),
            (Family::Fedora, true) => format!("rpm-ostree install {}", packages[2]),
            (Family::Suse, false) => format!("sudo zypper install {}", packages[3]),
            _ => format!(
                "install {} with your package manager",
                packages[0].replace(' ', " and ")
            ),
        }
    }

    fn install_browser(self) -> String {
        if self.image_based {
            return "flatpak install flathub org.mozilla.firefox".to_owned();
        }
        let debian = if self.ubuntu {
            "firefox"
        } else {
            "firefox-esr"
        };
        self.install(["firefox", debian, "firefox", "MozillaFirefox"])
    }

    fn install_sober(self, flatpak: bool) -> String {
        let sober = format!("flatpak install {SOBER_REF}");
        if flatpak {
            sober
        } else {
            format!("{} && {sober}", self.install(FLATPAK))
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Missing {
    pub name: &'static str,
    pub needed_for: &'static str,
    pub install: String,
}

pub fn search_path() -> Vec<PathBuf> {
    std::env::var_os("PATH")
        .map(|path| std::env::split_paths(&path).collect())
        .unwrap_or_default()
}

pub fn find_in(directories: &[PathBuf], name: &str) -> Option<PathBuf> {
    use std::os::unix::fs::PermissionsExt;
    directories
        .iter()
        .map(|directory| directory.join(name))
        .find(|path| {
            std::fs::metadata(path)
                .is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
        })
}

/// Programs the shell runs without, but with a feature turned off.
pub fn missing_programs(game_runtime_installed: bool) -> Vec<Missing> {
    let distro = Distro::current();
    let path = search_path();
    let mut missing = Vec::new();
    if !crate::login_window::browser_available() {
        missing.push(Missing {
            name: "Web browser",
            needed_for: "signing in",
            install: distro.install_browser(),
        });
    }
    if !game_runtime_installed {
        missing.push(Missing {
            name: "Sober",
            needed_for: "playing games",
            install: distro.install_sober(find_in(&path, "flatpak").is_some()),
        });
    }
    if find_in(&path, "ffmpeg").is_none() {
        missing.push(Missing {
            name: "ffmpeg",
            needed_for: "menu background video",
            install: distro.install(FFMPEG),
        });
    }
    missing
}

pub fn browser_help() -> String {
    format!(
        "Signing in needs Firefox, Chromium, Chrome, Brave or a similar browser. To install one: {}",
        Distro::current().install_browser()
    )
}

pub fn runtime_help() -> String {
    let flatpak = find_in(&search_path(), "flatpak").is_some();
    format!(
        "Sober is not installed. To install it: {}",
        Distro::current().install_sober(flatpak)
    )
}

pub fn ffmpeg_help() -> String {
    format!(
        "ffmpeg is not installed, so the generated background is in use. To install it: {}",
        Distro::current().install(FFMPEG)
    )
}

fn library_loads(name: &str) -> bool {
    let Ok(name) = CString::new(name) else {
        return false;
    };
    // SAFETY: `name` is a valid C string. The handle is kept open on purpose,
    // since unloading graphics libraries can crash.
    unsafe { !libc::dlopen(name.as_ptr(), libc::RTLD_LAZY).is_null() }
}

/// Libraries the window system and GPU code load after the program starts.
fn missing_libraries(
    distro: Distro,
    wayland: bool,
    x11: bool,
    loads: impl Fn(&str) -> bool,
) -> Vec<Missing> {
    let mut wanted = vec![XKBCOMMON];
    if wayland {
        wanted.extend(WAYLAND);
    }
    if x11 && !wayland {
        wanted.extend(X11);
    }
    let mut missing: Vec<Missing> = wanted
        .into_iter()
        .filter(|(name, _)| !loads(name))
        .map(|(name, packages)| Missing {
            name,
            needed_for: "opening the window",
            install: distro.install(packages),
        })
        .collect();
    if !loads("libvulkan.so.1") && !loads("libEGL.so.1") {
        missing.push(Missing {
            name: "Vulkan or OpenGL drivers",
            needed_for: "drawing the window",
            install: distro.install(GRAPHICS),
        });
    }
    missing
}

fn current_missing_libraries() -> Vec<Missing> {
    let set = |name: &str| std::env::var_os(name).is_some_and(|value| !value.is_empty());
    missing_libraries(
        Distro::current(),
        set("WAYLAND_DISPLAY") || set("WAYLAND_SOCKET"),
        set("DISPLAY"),
        library_loads,
    )
}

fn describe(missing: &[Missing]) -> String {
    missing
        .iter()
        .map(|item| {
            format!(
                "Missing: {} ({})\n  {}\n",
                item.name, item.needed_for, item.install
            )
        })
        .collect()
}

/// `--check`, also run by install.sh. Only libraries that stop the window
/// from opening make it fail.
pub fn print_check(game_runtime_installed: bool) -> i32 {
    let libraries = current_missing_libraries();
    let programs = missing_programs(game_runtime_installed);
    if libraries.is_empty() && programs.is_empty() {
        println!("Everything the shell needs is installed.");
        return 0;
    }
    print!("{}{}", describe(&libraries), describe(&programs));
    i32::from(!libraries.is_empty())
}

/// Explains why the window could not open or stay open. Started from the app
/// menu there is no terminal to read, so this also opens a dialog.
pub fn report_fatal(error: &str, log_file: &Path) {
    let libraries = current_missing_libraries();
    let mut message = "Roblox 2016 Xbox had to close.\n\n".to_owned();
    if !libraries.is_empty() {
        message.push_str(&describe(&libraries));
        message.push('\n');
    }
    message.push_str(&format!("{error}\n\nLog: {}", log_file.display()));
    log::error!("{message}");
    if !std::io::stderr().is_terminal() {
        show_dialog(&message);
    }
}

fn show_dialog(message: &str) {
    let title = "Roblox 2016 Xbox";
    let attempts: [(&str, &[&str]); 4] = [
        ("kdialog", &["--title", title, "--error", message]),
        (
            "zenity",
            &[
                "--error",
                "--no-markup",
                "--width=560",
                "--title",
                title,
                "--text",
                message,
            ],
        ),
        ("notify-send", &["--app-name", title, title, message]),
        ("xmessage", &["-center", message]),
    ];
    for (program, args) in attempts {
        let started = Instant::now();
        let status = Command::new(program)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        // Closing a dialog can return an error code; an instant one means it
        // never appeared.
        if status.is_ok_and(|status| status.success())
            || started.elapsed() > Duration::from_millis(1500)
        {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn install_commands_match_the_distribution() {
        let cases = [
            ("ID=arch\n", "sudo pacman -S --needed firefox"),
            (
                "ID=cachyos\nID_LIKE=arch\n",
                "sudo pacman -S --needed firefox",
            ),
            ("ID=debian\n", "sudo apt install firefox-esr"),
            (
                "ID=linuxmint\nID_LIKE=\"ubuntu debian\"\n",
                "sudo apt install firefox",
            ),
            (
                "NAME=\"Fedora Linux\"\nID=fedora\n",
                "sudo dnf install firefox",
            ),
            (
                "ID=\"opensuse-tumbleweed\"\nID_LIKE=\"opensuse suse\"\n",
                "sudo zypper install MozillaFirefox",
            ),
            (
                "ID=steamos\nID_LIKE=arch\n",
                "flatpak install flathub org.mozilla.firefox",
            ),
            ("", "install firefox with your package manager"),
        ];
        for (os_release, command) in cases {
            assert_eq!(Distro::parse(os_release, false).install_browser(), command);
        }
        assert_eq!(
            Distro::parse("ID=bazzite\nID_LIKE=\"fedora\"\n", true).install(FFMPEG),
            "rpm-ostree install ffmpeg-free"
        );
    }

    #[test]
    fn sober_steps_include_flatpak_when_it_is_missing() {
        let distro = Distro::parse("ID=debian\n", false);
        assert!(
            distro
                .install_sober(true)
                .starts_with("flatpak install https://")
        );
        assert!(
            distro
                .install_sober(false)
                .starts_with("sudo apt install flatpak && flatpak install https://")
        );
    }

    #[test]
    fn missing_libraries_name_their_package() {
        let distro = Distro::parse("ID=debian\n", false);
        assert!(missing_libraries(distro, true, true, |_| true).is_empty());
        assert!(missing_libraries(distro, true, false, |name| name != "libvulkan.so.1").is_empty());

        let missing = missing_libraries(distro, true, false, |name| name != "libxkbcommon.so.0");
        assert_eq!(missing.len(), 1);
        assert_eq!(missing[0].install, "sudo apt install libxkbcommon0");

        let missing = missing_libraries(distro, false, true, |_| false);
        assert_eq!(missing.len(), 7);
        assert_eq!(missing[6].name, "Vulkan or OpenGL drivers");
    }
}
