"""Shared in-place patching for the host binary version slot."""

from pathlib import Path

HOST_VERSION_SLOT = 16
HOST_VERSION_PREFIX = b"ACUMENVER["


def patch_host_version(binary: Path, version: str) -> bool:
    """Patch the fixed-width host version slot without changing the binary layout."""
    raw = version.encode("ascii")
    if not raw or len(raw) > HOST_VERSION_SLOT:
        raise SystemExit(f"host version too long for 16-byte slot: {version!r}")
    data = bytearray(Path(binary).read_bytes())
    patched = 0
    found = 0
    pos = 0
    while True:
        i = data.find(HOST_VERSION_PREFIX, pos)
        if i < 0:
            break
        start = i + len(HOST_VERSION_PREFIX)
        end = start + HOST_VERSION_SLOT
        if end >= len(data) or data[end:end + 1] != b"]":
            pos = i + 1
            continue
        slot = bytes(data[start:end])
        if any((c < 0x20 or c > 0x7e) for c in slot):
            pos = i + 1
            continue
        found += 1
        replacement = raw.ljust(HOST_VERSION_SLOT, b" ")
        if slot != replacement:
            data[start:end] = replacement
            patched += 1
        pos = end + 1
    if found == 0:
        raise SystemExit(f"host version marker not found in {binary}")
    if patched:
        tmp = Path(str(binary) + ".vpatch")
        tmp.write_bytes(data)
        tmp.chmod(Path(binary).stat().st_mode)
        tmp.replace(binary)
    return patched > 0
