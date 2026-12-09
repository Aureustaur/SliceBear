# Security Policy

## Supported Versions

Only the latest release receives security patches.

| Version | Supported |
| ------- | --------- |
| 1.3.x   | Yes       |
| < 1.3   | No        |

## Reporting a Vulnerability

If you discover a security vulnerability in SliceBear, do not open a public issue.

Report vulnerabilities privately via [GitHub Security Advisories](https://github.com/Aureustaur/SliceBear/security/advisories/new).

### High-Priority Surfaces

SliceBear parses local 3D meshes and TOML machine profiles and emits G-code for physical hardware. We prioritize reports affecting:

- **Kinematic and thermal safety guards**: bypasses of delta/Cartesian envelope bounds, Z-axis feedrate caps, or extruder/bed temperature limits.
- **Mesh and archive parsers**: memory exhaustion, out-of-bounds reads, integer overflow, or malformed STL/OBJ/3MF input crashes.
- **Moonraker / network dispatch**: unsafe path handling or unintended outbound requests outside the operator-configured printer host.

SliceBear has no account system, cloud slicer, or telemetry.

### Triage Expectations

- Submissions will be acknowledged and triaged as quickly as possible.
- Verified fixes will be published with a release tag and a security advisory before details are made public.
- Please include the affected version, platform, and a minimal reproducer.
