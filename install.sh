#!/usr/bin/env bash
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
binary="$root/target/release/roblox-2016-xbox"
if [[ ! -x "$binary" && -x "$root/roblox-2016-xbox" ]]; then
    binary="$root/roblox-2016-xbox"
fi
bin_dir="${HOME}/.local/bin"
applications_dir="${HOME}/.local/share/applications"
icon_file="${HOME}/.local/share/icons/roblox-2016-xbox.png"
icon_sizes=(16 24 32 48 64 128 208 256)
data_dir="${HOME}/.local/share/roblox-2016-xbox"

if [[ ! -x "$binary" ]]; then
    echo "Release binary not found at $binary" >&2
    echo "Build it first with: cargo build --release" >&2
    exit 1
fi

# The program cannot report these itself: without them it never starts.
package_command() {
    local ids
    ids=" $(. /etc/os-release 2>/dev/null && echo "${ID:-} ${ID_LIKE:-}") "
    case "$ids" in
        *" arch "*) echo "sudo pacman -S --needed $1" ;;
        *" debian "* | *" ubuntu "*) echo "sudo apt install $2" ;;
        *" fedora "* | *" rhel "*) echo "sudo dnf install $3" ;;
        *suse*) echo "sudo zypper install $4" ;;
        *) echo "install $1 with your package manager" ;;
    esac
}
linked="$(LC_ALL=C ldd "$binary" 2>&1 || true)"
if grep -q "version .GLIBC_.* not found" <<<"$linked"; then
    echo "This build needs a newer glibc than your system has." >&2
    echo "Update the system, or build from source: cargo build --release" >&2
    exit 1
fi
missing="$(awk '/=> not found/ { print $1 }' <<<"$linked" | sort -u)"
if [[ -n "$missing" ]]; then
    echo "The app cannot start because these libraries are missing:" >&2
    while IFS= read -r library; do
        case "$library" in
            libasound.so.2) hint="$(package_command alsa-lib libasound2 alsa-lib libasound2)" ;;
            libudev.so.1) hint="$(package_command systemd-libs libudev1 systemd-libs libudev1)" ;;
            libgcc_s.so.1) hint="$(package_command gcc-libs libgcc-s1 libgcc libgcc_s1)" ;;
            *) hint="find the package that contains it with your package manager" ;;
        esac
        echo "  $library: $hint" >&2
    done <<<"$missing"
    echo "Install them, then run ./install.sh again." >&2
    exit 1
fi

install -Dm755 "$binary" "$bin_dir/roblox-2016-xbox"
install -Dm644 "$root/packaging/roblox-2016-xbox.desktop" \
    "$applications_dir/roblox-2016-xbox.desktop"
install -Dm644 "$root/packaging/icons/256x256.png" "$icon_file"
for size in "${icon_sizes[@]}"; do
    install -Dm644 "$root/packaging/icons/${size}x${size}.png" \
        "${HOME}/.local/share/icons/hicolor/${size}x${size}/apps/roblox-2016-xbox.png"
done
# Absolute paths: desktop sessions often lack ~/.local/bin in PATH, and a
# failing TryExec hides the menu entry entirely.
sed -i \
    -e "s|^Icon=.*|Icon=${icon_file}|" \
    -e "s|^Exec=.*|Exec=${bin_dir}/roblox-2016-xbox|" \
    -e "s|^TryExec=.*|TryExec=${bin_dir}/roblox-2016-xbox|" \
    "$applications_dir/roblox-2016-xbox.desktop"

# Release media goes to bundled/ and is replaced on every install, so
# upgrades pick up new files. The music, sounds and background folders next
# to it are user overrides and are never touched.
bundled_dir="$data_dir/bundled/assets"
if [[ -d "$root/assets" ]]; then
    rm -rf "$data_dir/bundled"
    install -d "$bundled_dir"
    for category in music sounds background; do
        if [[ -d "$root/assets/$category" ]]; then
            cp -a "$root/assets/$category" "$bundled_dir/"
            # Older installers copied the release media into the override
            # folders, sometimes under another name. Remove any file there
            # that is byte-identical to a release file, so it stops shadowing
            # the better versions that ship now.
            if [[ -d "$data_dir/$category" ]]; then
                while IFS= read -r -d '' copy; do
                    while IFS= read -r -d '' file; do
                        if cmp -s "$file" "$copy"; then
                            rm -f "$copy"
                            break
                        fi
                    done < <(find "$root/assets/$category" -type f -size "$(stat -c %s "$copy")c" -print0)
                done < <(find "$data_dir/$category" -type f -print0)
            fi
        fi
    done
fi

if command -v update-desktop-database >/dev/null 2>&1; then
    update-desktop-database "$applications_dir" >/dev/null 2>&1 || true
fi
if command -v gtk-update-icon-cache >/dev/null 2>&1; then
    gtk-update-icon-cache -f -t "${HOME}/.local/share/icons/hicolor" >/dev/null 2>&1 || true
fi
if command -v kbuildsycoca6 >/dev/null 2>&1; then
    kbuildsycoca6 --noincremental >/dev/null 2>&1 || true
fi

echo "Installed:"
echo "  $bin_dir/roblox-2016-xbox"
echo "  $applications_dir/roblox-2016-xbox.desktop"
echo "  $icon_file"
echo "  hicolor app icons: ${icon_sizes[*]}"
if [[ -d "$root/assets" ]]; then
    echo "  media assets: $bundled_dir"
fi
echo
echo "To replace the menu music, sounds or background video, put your files in"
echo "$data_dir/music, sounds or background."
echo
"$bin_dir/roblox-2016-xbox" --check || true
