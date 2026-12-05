#!/usr/bin/env bash
# Build and install the compiled QML modules of zeroos-shell (zeroos-files.md, OS-235 to OS-237)
# into the image's system QML folder. They are C++ against the base's own Qt and KDE Frameworks, so
# they are built in the laptop stage itself; the build packages are removed again in the same RUN,
# so none of them stays in the image.
#
# Usage: build-qml-modules.sh SHELL_DIR
#   SHELL_DIR  zeroos-shell at the commit in shell.ref (the named build context `shell`)
# Runs at image build time only, as root.
set -euo pipefail

shell=${1:?usage: build-qml-modules.sh SHELL_DIR}
modules=(org.zeroos.files)

before=$(mktemp)
rpm -qa --qf '%{NAME}\n' | sort -u >"$before"
dnf -y install --setopt=install_weak_deps=False \
  cmake gcc-c++ qt6-qtbase-devel qt6-qtdeclarative-devel kf6-kcalendarcore-devel

for module in "${modules[@]}"; do
  build=$(mktemp -d)
  cmake -S "$shell/qml/$module" -B "$build" -DCMAKE_BUILD_TYPE=Release -DCMAKE_INSTALL_PREFIX=/usr \
    -DZEROOS_QML_DIR=lib64/qt6/qml
  # Only the module itself: its unit tests run in zeroos-shell's own CI.
  cmake --build "$build" --target zeroosfiles -j"$(nproc)"
  cmake --install "$build"
  rm -rf "$build"
done

# Remove exactly what this script installed (cmake and gcc-c++ come from build.sh and stay).
added=$(comm -13 "$before" <(rpm -qa --qf '%{NAME}\n' | sort -u))
if [[ -n "$added" ]]; then
  # shellcheck disable=SC2086 # one package name per word
  dnf -y remove --noautoremove $added
fi
rm -f "$before"
dnf clean all
rm -rf /run/dnf /var/lib/dnf/repos

test -f /usr/lib64/qt6/qml/org/zeroos/files/qmldir
echo "build-qml-modules: ${modules[*]} installed"
