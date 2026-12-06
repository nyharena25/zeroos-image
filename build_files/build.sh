#!/usr/bin/env bash
# Build steps of the laptop stage (docs/os/03). Runs inside the image build, from the
# Containerfile, with the build context bind-mounted at /ctx. Never run it on a machine.
set -euxo pipefail
umask 022

### Configuration files (docs/os/02, 03, 06) ##########################################
# Preset, kargs, sysctl, modprobe, journald, firewalld zone, registries.d, telemetry.
# Plain `cp -r` (not COPY or `cp -a`) leaves directories that already exist untouched, such
# as /etc/firewalld (0750); new files get 0644 (0755 if executable in git) whatever umask
# the checkout was made with.
cp -rv /ctx/system_files/. /
# Public half of the CI signing key, read by the sigstoreSigned policy (OS-25).
install -D -m 0644 /ctx/cosign.pub /etc/pki/containers/zeroos-cosign.pub

### Packages ZeroOS adds (docs/os/03, 09) ###########################################
# OS-20: rootless Docker. docs/os/06 says Aurora lacks docker-ce-rootless-extras; the base
# pinned on 2026-11-22 already has it (29.10.0), so this is a no-op kept as a guarantee.
# The repository is named explicitly, so this works whether or not the base left it enabled.
dnf -y install --enablerepo=docker-ce-stable docker-ce-rootless-extras
# Layer 1 of docs/os/09 and the recipe's list (zeroos-image-recipe.md section 2); names checked
# against Fedora 45 in the base (V-32). jq is also needed by the policy merge below (OS-80).
# Packages already in the base are no-ops. Developer toolchains, writing tools, spell checking
# (05), snapshots (04, OS-11), FIDO2 PAM (06), TPM2 (04), backups (10).
dnf -y install \
    gcc clang llvm cmake ninja-build meson gdb \
    git git-lfs gh just jq ripgrep \
    texlive-scheme-medium latexmk \
    hunspell-fr hunspell-en \
    snapper pam-u2f tpm2-tss restic
# Runtime parts of the shell (OS-185): Qt Quick 3D for Zero's stage on Home (OS-255), LayerShellQt
# for the overview (OS-231), KCalendarCore for the org.zeroos.files module (OS-237).
dnf -y install qt6-qtquick3d layer-shell-qt kf6-kcalendarcore
# Pandoc has no Fedora 45 package (nothing provides /usr/bin/pandoc; checked in the base on
# 2026-11-30): the upstream static release, pinned and checked by SHA-256 (OS-180). Typst is not
# in the image: mise installs it per project in the user layer (OS-180, docs/os/09).
PANDOC_VERSION=3.14
PANDOC_SHA256=c5f4720cdefb3f7bdc5d07202ef579feef0d1370773c873804dd8fdaa8c4f1b8
curl --proto '=https' --tlsv1.2 -fsSL -o /tmp/pandoc.tgz \
    "https://github.com/jgm/pandoc/releases/download/${PANDOC_VERSION}/pandoc-${PANDOC_VERSION}-linux-amd64.tar.gz"
echo "${PANDOC_SHA256}  /tmp/pandoc.tgz" | sha256sum -c -
tar -xzf /tmp/pandoc.tgz -C /tmp
install -m 0755 "/tmp/pandoc-${PANDOC_VERSION}/bin/pandoc" /usr/bin/pandoc
install -D -m 0644 "/tmp/pandoc-${PANDOC_VERSION}/share/man/man1/pandoc.1.gz" /usr/share/man/man1/pandoc.1.gz
rm -rf /tmp/pandoc.tgz "/tmp/pandoc-${PANDOC_VERSION}"
# TODO(02, V-05): scx-scheds and scx_loader; packaging (COPR or release build) is open.
dnf clean all
# dnf leaves state that `bootc container lint` flags (nonempty-run-tmp, var-tmpfiles); /var is
# per-machine on bootc, so nothing of the build's package state belongs in the image.
rm -rf /run/dnf /var/lib/dnf/repos

### Signature policy for the ZeroOS registry (docs/os/03, OS-25) #####################
# Merged in place into the policy in effect, so Universal Blue's own entries stay. Aurora ships
# it at /usr/share/containers/policy.json and has no /etc/containers/policy.json (first CI
# build, 2026-11-21); the script takes the first path that exists.
/ctx/merge-containers-policy.sh /ctx/containers-policy-zeroos.json \
    /etc/containers/policy.json /usr/share/containers/policy.json

### Unit defaults from 10-zeroos.preset, applied in the image (docs/os/03) ###############
# systemd applies presets only on a first boot (ConditionFirstBoot), and an Anaconda bootc install
# writes /etc/machine-id, so that never happens: the units keep the state of the image's own /etc,
# where Aurora enables docker.socket and podman.socket (VM install of 2026-12-06, V-IM03). So the
# preset is applied here, to every unit it names that the image has.
grep -E '^(enable|disable) ' /usr/lib/systemd/system-preset/10-zeroos.preset | while read -r _ unit; do
    if [[ -n "$(systemctl list-unit-files --no-legend "$unit")" ]]; then
        systemctl preset "$unit"
    else
        echo "10-zeroos.preset names $unit, which the image does not have; skipped"
    fi
done

### Telemetry (docs/os/06, OS-23) #####################################################
# The preset also disables the timer; masking keeps it off even if something enables it.
if [[ -e /usr/lib/systemd/system/rpm-ostree-countme.timer ]]; then
    systemctl mask rpm-ostree-countme.timer
else
    echo "rpm-ostree-countme.timer is not in the base image (answers V-27)"
fi

### Firewall default zone, set offline at build time (docs/os/06, OS-21) ##############
# TODO(V-37): this checks the build half; confirm with `firewall-cmd --get-default-zone`
#   on a booted image that the zone survives the first boot (and FR-29 for IPv6).
firewall-offline-cmd --check-config
firewall-offline-cmd --set-default-zone=zeroos-external
test "$(firewall-offline-cmd --get-default-zone)" = zeroos-external
