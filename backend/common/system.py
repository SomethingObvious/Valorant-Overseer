# Copyright 2026 SomethingObvious. PolyForm Strict 1.0.0, see LICENSE.md.
"""Windows' own programs, by their full paths, and what is running on it."""

import ctypes
import functools
import os
import struct
from collections.abc import Iterator
from ctypes import wintypes
from pathlib import Path
from typing import Any

_SYSTEM = Path(os.environ.get("SYSTEMROOT", r"C:\Windows")) / "System32"

TASKKILL = str(_SYSTEM / "taskkill.exe")
NETSTAT = str(_SYSTEM / "netstat.exe")
POWERSHELL = str(_SYSTEM / "WindowsPowerShell" / "v1.0" / "powershell.exe")

# TH32CS_SNAPPROCESS
_ALL_PROCESSES = 0x2
_LOOK_AT = 0x1000
# PROCESS_TERMINATE, and ERROR_ACCESS_DENIED.
_END_IT = 0x0001
_DENIED = 5
# PROCESS_SET_QUOTA and PROCESS_TERMINATE, which joining a job needs.
_PUT_IN_JOB = 0x0101
# JobObjectExtendedLimitInformation, 144 bytes on 64-bit Windows, with only
# JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE set.
_JOB_LIMITS = 9
_END_WITH_US = struct.pack("<16xI124x", 0x2000)


class _Process(ctypes.Structure):
    _fields_ = (
        ("size", wintypes.DWORD),
        ("usage", wintypes.DWORD),
        ("pid", wintypes.DWORD),
        ("heap", ctypes.c_size_t),
        ("module", wintypes.DWORD),
        ("threads", wintypes.DWORD),
        ("parent", wintypes.DWORD),
        ("priority", wintypes.LONG),
        ("flags", wintypes.DWORD),
        ("exe", wintypes.WCHAR * 260),
    )


class _InSession(ctypes.Structure):
    _fields_ = (
        ("session", wintypes.DWORD),
        ("pid", wintypes.DWORD),
        ("exe", wintypes.LPWSTR),
        ("user", ctypes.c_void_p),
    )


@functools.cache
def _sessions() -> Any:
    sessions = ctypes.WinDLL("wtsapi32", use_last_error=True)
    listing = sessions.WTSEnumerateProcessesW
    each = ctypes.POINTER(ctypes.POINTER(_InSession))
    count = ctypes.POINTER(wintypes.DWORD)
    listing.argtypes = (wintypes.HANDLE, wintypes.DWORD, wintypes.DWORD, each, count)
    listing.restype = wintypes.BOOL
    sessions.WTSFreeMemory.argtypes = (ctypes.c_void_p,)
    sessions.WTSFreeMemory.restype = None
    return sessions


@functools.cache
def _kernel() -> Any:
    kernel = ctypes.WinDLL("kernel32", use_last_error=True)
    each = ctypes.POINTER(_Process)
    size = ctypes.POINTER(wintypes.DWORD)
    for name, args, gives in (
        ("CreateToolhelp32Snapshot", (wintypes.DWORD, wintypes.DWORD), wintypes.HANDLE),
        ("Process32FirstW", (wintypes.HANDLE, each), wintypes.BOOL),
        ("Process32NextW", (wintypes.HANDLE, each), wintypes.BOOL),
        ("OpenProcess", (wintypes.DWORD, wintypes.BOOL, wintypes.DWORD), wintypes.HANDLE),
        (
            "QueryFullProcessImageNameW",
            (wintypes.HANDLE, wintypes.DWORD, wintypes.LPWSTR, size),
            wintypes.BOOL,
        ),
        ("CreateJobObjectW", (wintypes.LPVOID, wintypes.LPCWSTR), wintypes.HANDLE),
        (
            "SetInformationJobObject",
            (wintypes.HANDLE, ctypes.c_int, wintypes.LPCVOID, wintypes.DWORD),
            wintypes.BOOL,
        ),
        ("AssignProcessToJobObject", (wintypes.HANDLE, wintypes.HANDLE), wintypes.BOOL),
        ("CloseHandle", (wintypes.HANDLE,), wintypes.BOOL),
    ):
        call = getattr(kernel, name)
        call.argtypes, call.restype = args, gives
    return kernel


@functools.cache
def _job() -> Any:
    kernel = _kernel()
    job = kernel.CreateJobObjectW(None, None)
    held = kernel.SetInformationJobObject(job, _JOB_LIMITS, _END_WITH_US, len(_END_WITH_US))
    return job if held else None


def end_with_us(pid: int) -> bool:
    """Have Windows end `pid`, and whatever it starts from now on, when this process ends."""
    # The job's only handle is never closed here, so Windows closes it with
    # this process, however that ends.
    kernel = _kernel()
    handle = kernel.OpenProcess(_PUT_IN_JOB, wintypes.BOOL(0), pid)
    if not handle:
        return False
    try:
        return bool(kernel.AssignProcessToJobObject(_job(), handle))
    finally:
        kernel.CloseHandle(handle)


def _processes() -> Iterator[_Process]:
    kernel = _kernel()
    snap = kernel.CreateToolhelp32Snapshot(_ALL_PROCESSES, 0)
    if snap in (None, ctypes.c_void_p(-1).value):
        raise OSError(ctypes.get_last_error(), "Windows wouldn't list the processes")
    try:
        one = _Process(size=ctypes.sizeof(_Process))
        more = kernel.Process32FirstW(snap, ctypes.byref(one))
        while more:
            yield one
            more = kernel.Process32NextW(snap, ctypes.byref(one))
    finally:
        kernel.CloseHandle(snap)


def programs() -> dict[int, str]:
    """Return what runs in this Windows session, each program's name in lower case by its pid."""
    # Another account that is signed in has a session of its own, with its own
    # Riot Client.
    listed, count = ctypes.POINTER(_InSession)(), wintypes.DWORD()
    sessions = _sessions()
    if not sessions.WTSEnumerateProcessesW(None, 0, 1, ctypes.byref(listed), ctypes.byref(count)):
        raise OSError(ctypes.get_last_error(), "Windows wouldn't list the processes")
    try:
        rows = [(one.session, one.pid, str(one.exe or "")) for one in listed[: count.value]]
    finally:
        sessions.WTSFreeMemory(listed)
    ours = next(session for session, pid, _ in rows if pid == os.getpid())
    return {pid: exe.lower() for session, pid, exe in rows if session == ours}


def process_names() -> set[str]:
    """Return the name of every program in this Windows session, in lower case."""
    return set(programs().values())


def refuses_to_end(pid: int) -> bool:
    """Return whether Windows would stop this process from ending `pid`."""
    kernel = _kernel()
    handle = kernel.OpenProcess(_END_IT, wintypes.BOOL(0), pid)
    if handle:
        kernel.CloseHandle(handle)
        return False
    return bool(ctypes.get_last_error() == _DENIED)


def parents() -> dict[int, int]:
    """Return each running process's parent, by pid."""
    return {int(p.pid): int(p.parent) for p in _processes()}


def image_of(pid: int) -> str:
    """Return the full path of the program `pid` runs, or "" when it can't be told."""
    kernel = _kernel()
    handle = kernel.OpenProcess(_LOOK_AT, wintypes.BOOL(0), pid)
    if not handle:
        return ""
    try:
        path = ctypes.create_unicode_buffer(32768)
        size = wintypes.DWORD(len(path))
        return path.value if kernel.QueryFullProcessImageNameW(handle, 0, path, size) else ""
    finally:
        kernel.CloseHandle(handle)
