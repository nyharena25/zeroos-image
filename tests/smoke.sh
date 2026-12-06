#!/usr/bin/env bash
# Smoke test, step 1: checks run inside the image as a container (CI design version 2, OS-184).
# Step 2, booting the image in a VM, follows after V-IM12.
#
# Usage: tests/smoke.sh IMAGE      (for example localhost/zeroos:testing or ghcr.io/…@sha256:…)
# Exit 0 when every check passes, 1 otherwise.
# The checks are passed in single quotes on purpose: they expand inside the image.
# shellcheck disable=SC2016
set -euo pipefail

image=${1:?usage: tests/smoke.sh IMAGE}
failures=0
check() {
    local name=$1
    shift
    if "$@" > /tmp/smoke-out 2>&1; then
        echo "PASS  $name"
    else
        echo "FAIL  $name"
        sed 's/^/      /' /tmp/smoke-out | tail -20
        failures=$((failures + 1))
    fi
}
in_image() { podman run --rm --network none "$image" bash -euo pipefail -c "$1"; }

# zeroos-kconfig-check reads the configuration of the running kernel's release, which in a
# container is the runner's; the image's own configuration is copied to that path first.
check "kernel options (zeroos-kconfig-check on the image's kernel)" in_image '
    kver=$(ls /usr/lib/modules | head -n 1)
    cp "/usr/lib/modules/$kver/config" "/boot/config-$(uname -r)"
    /usr/libexec/zeroos/zeroos-kconfig-check > /dev/null'

check "zeroos-health runs" in_image '/usr/libexec/zeroos/zeroos-health --version'

check "zeroos-postinstall runs and refuses to change anything without root" \
    bash -c "podman run --rm --network none --user 65534:65534 '$image' /usr/bin/zeroos-postinstall --version >/dev/null && { podman run --rm --network none --user 65534:65534 '$image' /usr/bin/zeroos-postinstall --subvolumes-only; test \$? -eq 2; }"

check "zeroos-health privileged refuses a non-root user" \
    bash -c "podman run --rm --network none --user 65534:65534 '$image' /usr/libexec/zeroos/zeroos-health privileged; test \$? -eq 2"

check "ZeroOS units verify" in_image '
    cd /usr/lib/systemd/system
    systemd-analyze verify zeroos-btrfs-options.service zeroos-health.service zeroos-health.timer \
        zeroos-health-privileged.service zeroos-health-privileged.timer'

check "system user zeroos-health is created" in_image '
    out=$(systemd-sysusers --dry-run 2>&1)
    grep -q "Creating user .zeroos-health." <<<"$out"'

check "preset enables the ZeroOS timers and disables rootful Docker" in_image '
    p=/usr/lib/systemd/system-preset/10-zeroos.preset
    grep -qx "enable zeroos-health.timer" "$p"
    grep -qx "enable zeroos-health-privileged.timer" "$p"
    grep -qx "disable docker.socket" "$p"'

check "preset states are applied in the image itself (no first-boot preset on a bootc install)" in_image '
    test "$(systemctl is-enabled docker.socket)" = disabled
    test "$(systemctl is-enabled podman.socket)" = disabled
    test "$(systemctl is-enabled zeroos-health.timer)" = enabled
    test "$(systemctl is-enabled zeroos-health-privileged.timer)" = enabled
    test "$(systemctl is-enabled auditd.service)" = enabled
    test "$(systemctl is-enabled snapper-cleanup.timer)" = enabled
    test "$(systemctl is-enabled zeroos-btrfs-options.service)" = enabled'

check "signature policy names the ZeroOS registry" in_image '
    # The policy in effect is the first of these that exists (containers-policy.json(5)).
    for f in /etc/containers/policy.json /usr/share/containers/policy.json; do
        [[ -f "$f" ]] && break
    done
    jq -e ".transports.docker[\"ghcr.io/nyharena25/zeroos\"][0].type == \"sigstoreSigned\"" "$f" > /dev/null'

check "ZeroOS theme installed and named as the default look-and-feel" in_image '
    test -f /usr/share/color-schemes/ZeroOS.colors
    test -f /usr/share/plasma/desktoptheme/ZeroOS/metadata.json
    test -f /usr/share/plasma/look-and-feel/org.zeroos.desktop/contents/defaults
    test -f /usr/share/plasma/look-and-feel/org.zeroos.desktop/contents/layouts/org.kde.plasma.desktop-layout.js
    test -f /usr/share/wallpapers/ZeroOS/metadata.json
    test -f /usr/share/icons/hicolor/scalable/apps/zeroos-logo.svg
    test -f /usr/share/icons/hicolor/scalable/apps/zeroai-logo.svg
    grep -qx "LookAndFeelPackage=org.zeroos.desktop" /etc/xdg/kdeglobals'

check "ZeroOS themes, decorations, defaults, QML module and generators installed" in_image '
    for t in ZeroOSCarbon ZeroOSLight ZeroOSNord ZeroOSViolet; do
        test -f "/usr/share/color-schemes/$t.colors"
        test -f "/usr/share/plasma/desktoptheme/$t/metadata.json"
        test -d "/usr/share/aurorae/themes/$t"
    done
    for l in carbon light nord violet; do test -f "/usr/share/plasma/look-and-feel/org.zeroos.$l/metadata.json"; done
    test -f /etc/xdg/kglobalshortcutsrc
    grep -qx "PopupPosition=BottomCenter" /etc/xdg/plasmanotifyrc
    grep -qx "\[Applications\]\[org.kde.klipper\]" /etc/xdg/plasmanotifyrc
    grep -qx "module org.zeroos.files" /usr/lib64/qt6/qml/org/zeroos/files/qmldir
    ! ldd /usr/lib64/qt6/qml/org/zeroos/files/libzeroosfiles.so | grep -q "not found"
    test -x /usr/libexec/zeroos/zeroos-gen
    ! rpm -q qt6-qtbase-devel'

check "ZeroOS plasmoids and KWin layout script installed" in_image '
    for p in org.zeroos.zeroai org.zeroos.resources org.zeroos.spaces org.zeroos.layoutengine org.zeroos.spine \
        org.zeroos.themeswitch org.zeroos.dock org.zeroos.today org.zeroos.controlcenter \
        org.zeroos.overview org.zeroos.spacedesk; do
        jq -e ".KPlugin.Id == \"$p\"" "/usr/share/plasma/plasmoids/$p/metadata.json" > /dev/null
    done
    jq -e ".KPlugin.EnabledByDefault == true" /usr/share/kwin/scripts/org.zeroos.layouts/metadata.json > /dev/null
    ! grep -rqE "executable|plasma5support|dbus-send" /usr/share/plasma/plasmoids/org.zeroos.*/contents'

check "Spaces defaults: six named desktops (OS-245) and the starting rules" in_image '
    grep -qx "Number=6" /etc/xdg/kwinrc
    grep -qx "Name_1=Home" /etc/xdg/kwinrc
    grep -qx "Name_5=Personal" /etc/xdg/kwinrc
    grep -qx "Name_6=Cloud" /etc/xdg/kwinrc
    grep -qx "count=4" /etc/xdg/kwinrulesrc'

check "shell Rust services, units and activation files" in_image '
    for b in zeroos-gpu-status zeroos-krunner-zeroai; do
        test -x "/usr/libexec/zeroos/$b"
        ! ldd "/usr/libexec/zeroos/$b" | grep -q "not found"
    done
    grep -qx "ExecStart=/usr/libexec/zeroos/zeroos-gpu-status" /usr/lib/systemd/user/zeroos-gpu-status.service
    grep -qx "ExecStart=/usr/libexec/zeroos/zeroos-krunner-zeroai" /usr/lib/systemd/user/zeroos-krunner-zeroai.service
    grep -qx "Exec=/usr/libexec/zeroos/zeroos-gpu-status" /usr/share/dbus-1/services/org.zeroos.GpuStatus1.service
    grep -qx "SystemdService=zeroos-krunner-zeroai.service" /usr/share/dbus-1/services/org.zeroos.ZeroAIRunner.service
    grep -qx "X-Plasma-DBusRunner-Service=org.zeroos.ZeroAIRunner" /usr/share/krunner/dbusplugins/org.zeroos.zeroai-runner.desktop
    # --user verify needs a runtime folder, which a bare container lacks.
    rt=$(mktemp -d)
    cd /usr/lib/systemd/user
    XDG_RUNTIME_DIR=$rt systemd-analyze --user verify zeroos-gpu-status.service zeroos-krunner-zeroai.service'

check "bootc container lint" in_image 'bootc container lint'

echo "smoke: $failures failure(s)"
[[ $failures -eq 0 ]]
