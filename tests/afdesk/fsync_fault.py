from __future__ import annotations

import ctypes
import errno
import fcntl
import os
import select
import socket
import struct
import subprocess
import sys
import time
from collections.abc import Iterator
from contextlib import contextmanager
from dataclasses import dataclass
from pathlib import Path


_REQUEST = struct.Struct("=QIIiI7Q")
_RESPONSE = struct.Struct("=QqiI")
_ID = struct.Struct("=Q")
_NOTIF_RECV = 0xC0002100 | (_REQUEST.size << 16)
_NOTIF_SEND = 0xC0002101 | (_RESPONSE.size << 16)
_NOTIF_ID_VALID = 0x40002102 | (_ID.size << 16)
_CONTINUE = 1
_ALLOW = 0x7FFF0000
_NOTIFY = 0x7FC00000


@dataclass(frozen=True)
class FsyncRequest:
    id: int
    tid: int
    fd: int
    path: Path

    @property
    def proc_fd(self) -> Path:
        return Path(f"/proc/{self.tid}/fd/{self.fd}")


class FsyncNotifications:
    def __init__(self, listener: int):
        self.listener = listener
        self.poller = select.poll()
        self.poller.register(listener, select.POLLIN)

    def receive(self, timeout: float) -> FsyncRequest | None:
        if not any(events & select.POLLIN for _, events in self.poller.poll(timeout * 1000)):
            return None
        try:
            raw = fcntl.ioctl(self.listener, _NOTIF_RECV, bytes(_REQUEST.size))
        except FileNotFoundError:
            return None
        request_id, tid, _, _, _, _, fd, *_ = _REQUEST.unpack(raw)
        try:
            path = Path(os.readlink(f"/proc/{tid}/fd/{fd}"))
        except FileNotFoundError:
            try:
                self.reply(request_id)
            except FileNotFoundError:
                pass
            return None
        return FsyncRequest(request_id, tid, fd, path)

    def wait_for(self, path: Path, *, timeout: float = 5.0) -> FsyncRequest:
        deadline = time.monotonic() + timeout
        path = path.resolve()
        while (remaining := deadline - time.monotonic()) > 0:
            request = self.receive(remaining)
            if request is not None:
                if request.path == path:
                    return request
                self.reply(request.id)
        raise AssertionError(f"no fsync notification for {path}")

    def reply(self, request_id: int, error: int = 0) -> None:
        self._send(request_id, error, 0 if error else _CONTINUE)

    def sync_directory(self, request: FsyncRequest) -> None:
        assert self.is_pending(request)
        fd = os.open(request.proc_fd, os.O_RDONLY | os.O_DIRECTORY)
        try:
            os.fsync(fd)
        finally:
            os.close(fd)
        self._send(request.id, 0, 0)

    def _send(self, request_id: int, error: int, flags: int) -> None:
        fcntl.ioctl(self.listener, _NOTIF_SEND, _RESPONSE.pack(request_id, 0, -error, flags))

    def is_pending(self, request: FsyncRequest) -> bool:
        try:
            fcntl.ioctl(self.listener, _NOTIF_ID_VALID, _ID.pack(request.id))
        except FileNotFoundError:
            return False
        return True


@contextmanager
def watch_fsync(
    args: list[str], *, cwd: Path, env: dict[str, str],
) -> Iterator[tuple[subprocess.Popen[str], FsyncNotifications]]:
    receiver, sender = socket.socketpair(socket.AF_UNIX, socket.SOCK_SEQPACKET)
    with receiver, sender:
        with subprocess.Popen(
            [sys.executable, __file__, str(sender.fileno()), *args],
            cwd=cwd, env=env, pass_fds=(sender.fileno(),),
            stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True,
        ) as process:
            sender.close()
            try:
                receiver.settimeout(5.0)
                _, listeners, _, _ = socket.recv_fds(receiver, 1, 1)
                assert len(listeners) == 1, process.communicate(timeout=2.0)
                try:
                    yield process, FsyncNotifications(listeners[0])
                finally:
                    os.close(listeners[0])
            finally:
                if process.poll() is None:
                    process.kill()


def _exec_with_fsync_filter(socket_fd: int, args: list[str]) -> None:
    seccomp = ctypes.CDLL("libseccomp.so.2")
    seccomp.seccomp_init.argtypes = [ctypes.c_uint32]
    seccomp.seccomp_init.restype = ctypes.c_void_p
    seccomp.seccomp_syscall_resolve_name.argtypes = [ctypes.c_char_p]
    seccomp.seccomp_rule_add.argtypes = [ctypes.c_void_p, ctypes.c_uint32, ctypes.c_int, ctypes.c_uint]
    seccomp.seccomp_load.argtypes = [ctypes.c_void_p]
    seccomp.seccomp_notify_fd.argtypes = [ctypes.c_void_p]
    seccomp.seccomp_release.argtypes = [ctypes.c_void_p]
    seccomp.seccomp_release.restype = None

    def checked(result: int) -> int:
        if result < 0:
            raise OSError(-result, os.strerror(-result))
        return result

    context = seccomp.seccomp_init(_ALLOW)
    if context is None:
        raise OSError(errno.ENOMEM, "seccomp_init")
    try:
        fsync = checked(seccomp.seccomp_syscall_resolve_name(b"fsync"))
        checked(seccomp.seccomp_rule_add(context, _NOTIFY, fsync, 0))
        checked(seccomp.seccomp_load(context))
        listener = checked(seccomp.seccomp_notify_fd(context))
        with socket.socket(fileno=socket_fd) as sender:
            socket.send_fds(sender, [b"!"], [listener])
    finally:
        seccomp.seccomp_release(context)
    os.execve(args[0], args, os.environ)


if __name__ == "__main__":
    _exec_with_fsync_filter(int(sys.argv[1]), sys.argv[2:])
