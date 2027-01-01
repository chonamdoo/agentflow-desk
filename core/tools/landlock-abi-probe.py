"""Landlock ABI probe for the CI `landlock` job (design §16.1). Not distributed.

Calls landlock_create_ruleset(NULL, 0, LANDLOCK_CREATE_RULESET_VERSION) and
fails unless the kernel reports at least the required ABI (default 2).
"""

from __future__ import annotations

import ctypes
import os
import platform
import sys

SYS_LANDLOCK_CREATE_RULESET = {"x86_64": 444, "aarch64": 444}
LANDLOCK_CREATE_RULESET_VERSION = 1


def probe() -> int:
    number = SYS_LANDLOCK_CREATE_RULESET.get(platform.machine())
    if number is None:
        raise SystemExit(f"unsupported machine for the probe: {platform.machine()}")
    libc = ctypes.CDLL(None, use_errno=True)
    libc.syscall.restype = ctypes.c_long
    abi = libc.syscall(
        ctypes.c_long(number),
        ctypes.c_void_p(None),
        ctypes.c_size_t(0),
        ctypes.c_uint32(LANDLOCK_CREATE_RULESET_VERSION),
    )
    if abi < 0:
        errno = ctypes.get_errno()
        raise SystemExit(f"landlock unavailable: {os.strerror(errno)} (errno {errno})")
    return int(abi)


def main() -> int:
    required = int(sys.argv[1]) if len(sys.argv) > 1 else 2
    abi = probe()
    print(f"landlock_abi={abi} required>={required} kernel={platform.release()}")
    return 0 if abi >= required else 1


if __name__ == "__main__":
    sys.exit(main())
