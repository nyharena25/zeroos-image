# Health files and journal fields

Written by [`zeroos-health`](../../tools/zeroos-health/README.md). Design:
`../ZeroOS/docs/os/components/zeroos-health.md`, version 2 (OS-182). Every file is local only;
nothing is sent off the machine.

## `/run/zeroos/health.json` (schema `v: 2`)

Owner `zeroos-health`, mode 0644, replaced atomically every five minutes. `null` means the source
could not be read.

| Field | Type | Meaning |
|---|---|---|
| `v` | number | Schema version, `2` |
| `ts` | string | UTC time of the run, `YYYY-MM-DDTHH:MM:SSZ` |
| `status` | string | `ok`, `degraded` or `failed` |
| `reasons` | list of strings | Why the status is not `ok`; empty when it is |
| `system_state` | string or null | systemd's `SystemState` (`running`, `degraded`, `maintenance`, …) |
| `failed_units` | number or null | Failed units now |
| `root_used_pct`, `var_used_pct` | number or null | Used space of `/sysroot` and `/var`, percent, rounded up |
| `memory_pressure_avg60` | number or null | `some avg60` of `/proc/pressure/memory` |
| `errors_this_boot` | number or null | Journal entries of error priority this boot |
| `selinux` | string or null | `Enforcing`, `Permissive` or `Disabled` |
| `firewall_default_zone` | string or null | firewalld's default zone |
| `update_staged` | boolean or null | A deployment is staged for the next boot |
| `dgpu_runtime` | string or null | The NVIDIA GPU's `runtime_status` (`suspended`, `active`) |
| `secure_boot` | boolean or null | Secure Boot is on |
| `private_layer_token_days_left` | number or null | Days until the avatar layer's pull token expires; null without its file |
| `boot_regression` | boolean or null | This boot already exceeds the previous boot in at least one count; null without a previous boot |
| `boot_counts.this`, `boot_counts.previous` | object or null | `errors`, `avc_denials`, `kernel_errors`, `nvidia_errors`, `failed_units` |
| `btrfs_device_errors` | number or null | Sum of the Btrfs device error counters |
| `battery_power_w` | number or null | Battery power draw, watts, one decimal |
| `battery_pct` | number or null | Battery charge, percent |
| `cpu_temp_c` | number or null | CPU package temperature, °C |
| `etc_drift_count` | number or null | From `privileged.json` |
| `boot_check` | string | From `privileged.json`: `match`, `mismatch` or `unknown` |
| `nvme` | list or null | From `privileged.json`: `name`, `wear_pct`, `media_errors`, `temp_c` per controller |

The `privileged.json` fields are used only when that file is younger than 25 hours.

## `/run/zeroos/privileged.json` (schema `v: 1`)

Owner root, mode 0644, written at boot and daily by `zeroos-health privileged`.

| Field | Type | Meaning |
|---|---|---|
| `v` | number | Schema version, `1` |
| `ts` | string | UTC time of the run |
| `etc_drift_count` | number or null | Lines of `ostree admin config-diff` |
| `boot_check` | string | `match`, `mismatch` or `unknown` (always `unknown` until V-54 sets the method) |
| `nvme` | list | One object per controller: `name`, `wear_pct`, `media_errors`, `temp_c` |

## Journal metrics entry

One entry per main run, `MESSAGE_ID=529698a03faa449387c9c8c29cc770ca`,
`SYSLOG_IDENTIFIER=zeroos-health`, priority 6. Fields (numbers as text; a field is left out when
unknown): `ZEROOS_HEALTH_STATUS`, `ZEROOS_POWER_W`, `ZEROOS_BATTERY_PCT`, `ZEROOS_CPU_TEMP_C`,
`ZEROOS_MEM_PSI_AVG60`, `ZEROOS_DGPU`, `ZEROOS_VAR_USED_PCT`. journald keeps them within its 1 GB
and 90-day limits (`docs/os/06`).
