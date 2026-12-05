#!/usr/bin/env bash
# Install the aligned zeroos-shell components into the image (OS-185; recipe
# ../ZeroOS/docs/os/components/zeroos-image-recipe.md, "Shell install"). Every component is listed
# by name, so nothing reaches the image unless it was added here on purpose.
#
# The compiled QML module org.zeroos.files is built and installed by build-qml-modules.sh.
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

# Spaces defaults (zeroos-spaces.md, OS-66, OS-199, OS-254): KWin, window rules and the Spaces'
# shortcuts are copied as they are; the base ships none of them today, and if it ever does the
# build stops so that a merge is decided instead of overwriting the base's settings.
# plasmanotifyrc is different: Plasma itself ships /etc/xdg/plasmanotifyrc (per-application
# history defaults, checked on the pinned base on 2026-12-05), and ZeroOS only adds the popup
# position in its own [Notifications] group, so that group is appended to the base's file. The
# build stops if the base ever sets [Notifications] itself.
xdg_copied=(kwinrc kwinrulesrc kglobalshortcutsrc)
for name in "${xdg_copied[@]}"; do
  f=/etc/xdg/$name
  if [[ -e "$f" ]]; then
    echo "install-shell: the base image now ships $f; decide how to merge the Spaces defaults" >&2
    exit 1
  fi
done
if [[ -e /etc/xdg/plasmanotifyrc ]] && grep -qx '\[Notifications\]' /etc/xdg/plasmanotifyrc; then
  echo "install-shell: the base's /etc/xdg/plasmanotifyrc now sets [Notifications]; decide how to merge" >&2
  exit 1
fi

# Theme version 2 (zeroos-theme.md section 17, OS-72, OS-223): the version 1 names (ZeroOS,
# org.zeroos.desktop, kept as the Carbon Dusk alias) and the four themes, each with its colour
# scheme, Plasma style, look-and-feel and Aurorae window decoration; the two marks (OS-189) and the
# ZeroAI app icon name.
themes=(ZeroOSCarbon ZeroOSLight ZeroOSNord ZeroOSViolet)
for scheme in ZeroOS "${themes[@]}"; do
  install -Dm644 "$shell/theme/color-schemes/$scheme.colors" "$share/color-schemes/$scheme.colors"
done
for style in ZeroOS "${themes[@]}"; do
  copy_tree "$shell/theme/desktoptheme/$style" "$share/plasma/desktoptheme/$style"
done
for lnf in org.zeroos.desktop org.zeroos.carbon org.zeroos.light org.zeroos.nord org.zeroos.violet; do
  copy_tree "$shell/theme/look-and-feel/$lnf" "$share/plasma/look-and-feel/$lnf"
done
for deco in "${themes[@]}"; do
  copy_tree "$shell/theme/aurorae/$deco" "$share/aurorae/themes/$deco"
done
install -Dm644 "$shell/theme/icons/zeroos-logo.svg" "$share/icons/hicolor/scalable/apps/zeroos-logo.svg"
install -Dm644 "$shell/theme/icons/zeroai-logo.svg" "$share/icons/hicolor/scalable/apps/zeroai-logo.svg"
install -Dm644 "$shell/theme/icons/zeroai-logo.svg" "$share/icons/hicolor/scalable/apps/org.zeroos.zeroai.svg"
copy_tree "$shell/theme/wallpapers/ZeroOS" "$share/wallpapers/ZeroOS"

# Plasmoids: status bar and spine (zeroos-status-bar.md, zeroos-spine.md), dock, Today, Control
# Center, overview and spacedesk (zeroos-dock.md, zeroos-today.md, zeroos-control-center.md,
# zeroos-overview.md, zeroos-spacedesk.md; OS-228 to OS-232), and the theme switcher (OS-224).
plasmoids=(
  org.zeroos.zeroai org.zeroos.resources org.zeroos.spaces org.zeroos.layoutengine org.zeroos.spine
  org.zeroos.themeswitch org.zeroos.dock org.zeroos.today org.zeroos.controlcenter
  org.zeroos.overview org.zeroos.spacedesk
)
for applet in "${plasmoids[@]}"; do
  copy_tree "$shell/plasmoids/$applet" "$share/plasma/plasmoids/$applet"
done

# Layout engine (zeroos-layouts.md).
copy_tree "$shell/kwin/scripts/org.zeroos.layouts" "$share/kwin/scripts/org.zeroos.layouts"

# Spaces (zeroos-spaces.md).
for name in "${xdg_copied[@]}"; do
  install -Dm644 "$shell/spaces/$name" "/etc/xdg/$name"
done
if [[ -e /etc/xdg/plasmanotifyrc ]]; then
  { echo; cat "$shell/spaces/plasmanotifyrc"; } >>/etc/xdg/plasmanotifyrc
else
  install -Dm644 "$shell/spaces/plasmanotifyrc" /etc/xdg/plasmanotifyrc
fi

# ZeroAI KRunner runner (zeroos-krunner-zeroai.md) and the GPU helper (zeroos-status-bar.md):
# binaries from the tools stage, sandboxed user units and D-Bus activation files.
install -Dm644 "$shell/krunner/data/org.zeroos.zeroai-runner.desktop" \
  "$share/krunner/dbusplugins/org.zeroos.zeroai-runner.desktop"
install -Dm755 "$tools/zeroos-gpu-status/target/release/zeroos-gpu-status" "$libexec/zeroos-gpu-status"
install -Dm755 "$tools/zeroos-krunner-zeroai/target/release/zeroos-krunner-zeroai" "$libexec/zeroos-krunner-zeroai"
# The shell's generators (OS-256): colour schemes, Aurorae, wallpaper and Zero's 3D body from a
# VRM model. The image ships the generated files; the binary is there for regeneration by hand.
install -Dm755 "$tools/zeroos-gen/target/release/zeroos-gen" "$libexec/zeroos-gen"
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
