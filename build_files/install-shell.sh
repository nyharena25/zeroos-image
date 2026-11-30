#!/usr/bin/env bash
# Install the aligned zeroos-shell components into the image (OS-185; recipe
# ../ZeroOS/docs/os/components/zeroos-image-recipe.md, "Shell install"). Every component is listed
# by name, so nothing reaches the image unless it was added here on purpose.
#
# Usage: install-shell.sh SHELL_DIR TOOLS_DIR
#   SHELL_DIR  zeroos-shell at the commit in shell.ref (the named build context `shell`)
#   TOOLS_DIR  the tools stage's /src, holding the release builds of the shell's Rust services
# Runs at image build time only, as root.
set -euo pipefail

shell=${1:?usage: install-shell.sh SHELL_DIR TOOLS_DIR}
tools=${2:?usage: install-shell.sh SHELL_DIR TOOLS_DIR}
share=/usr/share
libexec=/usr/libexec/zeroos

# Copy one package folder; it must not exist yet (each component is installed once).
copy_tree() {
  if [[ -e "$2" ]]; then
    echo "install-shell: $2 already exists" >&2
    exit 1
  fi
  mkdir -p "$(dirname "$2")"
  cp -r "$1" "$2"
}

# Spaces defaults (zeroos-spaces.md, OS-66). The base ships neither file today; if it ever does,
# stop so that a merge is decided instead of overwriting the base's settings.
for f in /etc/xdg/kwinrc /etc/xdg/kwinrulesrc; do
  if [[ -e "$f" ]]; then
    echo "install-shell: the base image now ships $f; decide how to merge the Spaces defaults" >&2
    exit 1
  fi
done

# Theme (zeroos-theme.md, OS-72) with its panel layout, and the two marks (OS-189).
install -Dm644 "$shell/theme/color-schemes/ZeroOS.colors" "$share/color-schemes/ZeroOS.colors"
install -Dm644 "$shell/theme/icons/zeroos-logo.svg" "$share/icons/hicolor/scalable/apps/zeroos-logo.svg"
install -Dm644 "$shell/theme/icons/zeroai-logo.svg" "$share/icons/hicolor/scalable/apps/zeroai-logo.svg"
copy_tree "$shell/theme/desktoptheme/ZeroOS" "$share/plasma/desktoptheme/ZeroOS"
copy_tree "$shell/theme/look-and-feel/org.zeroos.desktop" "$share/plasma/look-and-feel/org.zeroos.desktop"
copy_tree "$shell/theme/wallpapers/ZeroOS" "$share/wallpapers/ZeroOS"

# Status bar and spine (zeroos-status-bar.md, zeroos-spine.md).
for applet in org.zeroos.zeroai org.zeroos.resources org.zeroos.spaces org.zeroos.layoutengine org.zeroos.spine; do
  copy_tree "$shell/plasmoids/$applet" "$share/plasma/plasmoids/$applet"
done

# Layout engine (zeroos-layouts.md).
copy_tree "$shell/kwin/scripts/org.zeroos.layouts" "$share/kwin/scripts/org.zeroos.layouts"

# Spaces (zeroos-spaces.md).
install -Dm644 "$shell/spaces/kwinrc" /etc/xdg/kwinrc
install -Dm644 "$shell/spaces/kwinrulesrc" /etc/xdg/kwinrulesrc

# ZeroAI KRunner runner (zeroos-krunner-zeroai.md) and the GPU helper (zeroos-status-bar.md):
# binaries from the tools stage, sandboxed user units and D-Bus activation files.
install -Dm644 "$shell/krunner/data/org.zeroos.zeroai-runner.desktop" \
  "$share/krunner/dbusplugins/org.zeroos.zeroai-runner.desktop"
install -Dm755 "$tools/zeroos-gpu-status/target/release/zeroos-gpu-status" "$libexec/zeroos-gpu-status"
install -Dm755 "$tools/zeroos-krunner-zeroai/target/release/zeroos-krunner-zeroai" "$libexec/zeroos-krunner-zeroai"
units=(
  "helpers/zeroos-gpu-status/data/zeroos-gpu-status.service:/usr/lib/systemd/user"
  "helpers/zeroos-gpu-status/data/org.zeroos.GpuStatus1.service:$share/dbus-1/services"
  "krunner/data/zeroos-krunner-zeroai.service:/usr/lib/systemd/user"
  "krunner/data/org.zeroos.ZeroAIRunner.service:$share/dbus-1/services"
)
for entry in "${units[@]}"; do
  src=${entry%%:*}
  dest="${entry#*:}/$(basename "$src")"
  mkdir -p "$(dirname "$dest")"
  sed "s#@BINDIR@#$libexec#" "$shell/$src" >"$dest"
  chmod 644 "$dest"
done

echo "install-shell: zeroos-shell components installed"
