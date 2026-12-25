# Copyright 2026 SomethingObvious. PolyForm Strict 1.0.0, see LICENSE.md.
"""The backend's launcher, which the window starts for itself."""

from __future__ import annotations

import _winapi
import contextlib
import ctypes
import faulthandler
import hashlib
import importlib.util
import io
import itertools
import json
import msvcrt
import os
import re
import secrets
import signal
import socket
import string
import subprocess
import sys
import time
from collections import deque
from ctypes import wintypes
from dataclasses import dataclass
from pathlib import Path
from typing import IO, NoReturn

from common import env_number, load_env, write_atomic
from common.check import check, present
from common.system import NETSTAT, POWERSHELL, TASKKILL, image_of, parents

BACKEND = Path(__file__).resolve().parent
ROOT = BACKEND.parent
OVERSEER_DIR = ROOT / ".overseer"
_RUNTIME_STATE = OVERSEER_DIR / "runtime-state.json"
_CONSOLE_LOG = OVERSEER_DIR / "backend-console.log"
_INSIDE = (str(ROOT).rstrip("\\") + os.sep).lower()
_ASCII_LOWER = str.maketrans(string.ascii_uppercase, string.ascii_lowercase)

try:
    import overseerlog

    LOG = overseerlog.get_logger("launcher")
except ImportError:
    import logging

    LOG = logging.getLogger("launcher")
    LOG.addHandler(logging.NullHandler())


for _stream in (sys.stdout, sys.stderr):
    _reconfigure = getattr(_stream, "reconfigure", None)
    if _reconfigure is not None:
        _reconfigure(encoding="utf-8", errors="replace")

_CTYPES_ERRORS = (AttributeError, OSError, ctypes.ArgumentError)

try:
    _k32 = ctypes.windll.kernel32
    _k32.CreateMutexW.restype = wintypes.HANDLE
    _k32.CreateMutexW.argtypes = (wintypes.LPVOID, wintypes.BOOL, wintypes.LPCWSTR)
    _k32.WaitForSingleObject.restype = wintypes.DWORD
    _k32.WaitForSingleObject.argtypes = (wintypes.HANDLE, wintypes.DWORD)
    _k32.ReleaseMutex.argtypes = (wintypes.HANDLE,)
    _k32.CloseHandle.argtypes = (wintypes.HANDLE,)
except _CTYPES_ERRORS as e:
    LOG.warning("could not set up kernel32: %r", e)


def _tell(message: str) -> None:
    if "--prod" not in sys.argv:
        return
    try:
        ctypes.windll.user32.MessageBoxW(None, message, "Valorant Overseer", 0x10)
    except Exception as e:
        LOG.warning("the dialog didn't show: %r", e)


CANT_START = 78


def die(code: str, msg: str, *, status: int = CANT_START) -> NoReturn:
    """Log `msg` under `code`, show it, and end the launch.

    The window starts a backend that stopped again, but not one that ended
    with `CANT_START`, since the next would only show the same box.
    """
    LOG.error("%s %s", code, msg)
    _tell(f"{code}: {msg}\n\nDetails: {OVERSEER_DIR / 'launcher.log'}")
    sys.exit(status)


def resolve_python() -> str:
    """Return the Python to run the backend with."""
    own = ROOT / ".venv" / "Scripts" / "python.exe"
    if own.exists():
        return str(own)
    if importlib.util.find_spec("websockets") is not None:
        return sys.executable
    die("VG-PY-001", "There is no Python environment in .venv. Run install.bat to set one up.")


_RUNTIME_OK = OVERSEER_DIR / "runtime-ok"


def _runtime_stamp(py: str) -> str:
    site = Path(py).parent.parent / "Lib" / "site-packages"
    try:
        names = sorted(n.name for n in site.iterdir() if n.name.endswith(".dist-info"))
        pins = (BACKEND / "requirements.txt").read_bytes()
    except OSError:
        return ""
    digest = hashlib.sha256(pins)
    for part in (py, *names):
        digest.update(part.encode("utf-8") + b"\0")
    return digest.hexdigest()


def forget_runtime() -> None:
    """Make the next launch check the packages again, after a backend that didn't start."""
    with contextlib.suppress(OSError):
        _RUNTIME_OK.unlink(missing_ok=True)


def validate_runtime(py: str) -> None:
    """Check the runtime's packages match the pins before anything starts."""
    stamp = _runtime_stamp(py)
    try:
        if stamp and _RUNTIME_OK.read_text(encoding="utf-8") == stamp:
            return
    except (OSError, ValueError):
        # Unreadable, or not UTF-8 after an edit. Either way it gets rewritten.
        pass
    _check_runtime(py)
    if stamp:
        with contextlib.suppress(OSError):
            OVERSEER_DIR.mkdir(exist_ok=True)
            _RUNTIME_OK.write_text(stamp, encoding="utf-8")


_CHECK_WAIT = 120


def _check_runtime(py: str) -> None:
    pins = BACKEND / "requirements.txt"
    repair = "Run install.bat to repair them. Your settings and data are kept."
    checks: tuple[tuple[Path, list[str], str], ...] = (
        (
            ROOT / "scripts" / "verify_installed.py",
            # The app never runs pip, which tells people to upgrade it.
            ["--requirements", str(pins), "--without", "pip"],
            "The installed packages don't match this release.",
        ),
        (
            ROOT / "scripts" / "import_smoke.py",
            [],
            "Some installed packages are broken or missing.",
        ),
    )
    for script, args, fault in checks:
        if not script.exists() or (args and not pins.exists()):
            continue
        try:
            ran = subprocess.run(
                [py, str(script), *args],
                capture_output=True,
                encoding="utf-8",
                errors="replace",
                check=False,
                timeout=_CHECK_WAIT,
            )
        except subprocess.TimeoutExpired:
            # An antivirus scan holding the imports is slow, not broken, and
            # a check that never ends must not keep the app from starting.
            LOG.warning("%s took over %ss, so it was skipped", script.name, _CHECK_WAIT)
            continue
        if ran.returncode != 0:
            LOG.error("VG-DEPS-001 %s failed:\n%s", script.name, (ran.stderr or ran.stdout).strip())
            die("VG-DEPS-001", f"{fault} {repair}")


@dataclass
class _State:
    instance_lock: int | None = None


_STATE = _State()


def _path_fingerprint() -> str:
    # Has to agree with Get-FolderId in scripts/common.ps1, which lowers
    # ASCII letters alone, or the two sides name different mutexes.
    folded = str(ROOT).rstrip("\\").translate(_ASCII_LOWER)
    return hashlib.sha256(folded.encode("utf-8")).hexdigest()[:16].upper()


def _mutex_name(purpose: str) -> str:
    return rf"Local\Overseer-{purpose}-{_path_fingerprint()}"


def _end(pid: int, *, force: bool = True) -> None:
    try:
        subprocess.run(
            [TASKKILL, "/PID", str(pid), "/T", *(["/F"] if force else [])],
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
            check=False,
            timeout=15,
        )
    except (OSError, subprocess.SubprocessError) as e:
        LOG.warning("ending %s failed: %r", pid, e)


def _parent_map() -> dict[int, int]:
    try:
        return parents()
    except OSError as e:
        LOG.warning("the process list failed: %r", e)
        return {}


def _mine(parent_of: dict[int, int]) -> set[int]:
    mine: set[int] = set()
    pid = os.getpid()
    while pid and pid not in mine and len(mine) < 5:
        mine.add(pid)
        pid = parent_of.get(pid, 0)
    return mine


def _python_commands() -> dict[int, str]:
    # A Toolhelp snapshot has no command lines, so this one question goes to WMI.
    query = (
        "[Console]::OutputEncoding = [Text.Encoding]::UTF8; "
        "Get-CimInstance Win32_Process -Filter \"Name like 'py%'\" | "
        "ForEach-Object { '{0} {1}' -f $_.ProcessId, $_.CommandLine }"
    )
    try:
        out = subprocess.run(
            [POWERSHELL, "-NoProfile", "-Command", query],
            capture_output=True,
            timeout=20,
            check=False,
        ).stdout.decode("utf-8", "replace")
    except (OSError, subprocess.SubprocessError) as e:
        LOG.warning("the running Pythons weren't listed: %r", e)
        return {}
    commands = {}
    for line in out.splitlines():
        pid, _, command = line.strip().partition(" ")
        if pid.isdigit():
            commands[int(pid)] = command.lower()
    return commands


def _ours(pid: int, parent_of: dict[int, int], commands: dict[int, str]) -> bool:
    # Two above, as the venv's python.exe starts the real interpreter, which
    # runs from wherever Python is installed.
    for _ in range(3):
        if not pid:
            return False
        if _INSIDE in f"{image_of(pid)} {commands.get(pid, '')}".lower():
            return True
        pid = parent_of.get(pid, 0)
    return False


def _recorded_pid() -> int:
    try:
        state = json.loads(_RUNTIME_STATE.read_text(encoding="utf-8"))
        return max(int(state.get("pid", 0)), 0)
    except FileNotFoundError:
        return 0
    except (OSError, ValueError, TypeError, AttributeError) as e:
        LOG.warning("runtime-state.json couldn't be read: %r", e)
        return 0


def _kill_leftover_instances() -> None:
    parent_of = _parent_map()
    commands = _python_commands()
    script = str(BACKEND / "run.py").lower()
    leftover = {pid for pid, command in commands.items() if script in command}
    recorded = _recorded_pid()
    if recorded and _ours(recorded, parent_of, commands):
        leftover.add(recorded)
    leftover -= _mine(parent_of)
    for pid in leftover:
        LOG.info("ending pid %s, a launch left over from before", pid)
        _end(pid)


def acquire_instance_lock() -> bool:
    """Take the mutex that makes this launch the app."""
    kernel = ctypes.windll.kernel32
    try:
        handle = kernel.CreateMutexW(None, 0, _mutex_name("App"))
        # 0 and 0x80 are a mutex this launch now holds, the second because
        # the launch that held it died.
        wait = kernel.WaitForSingleObject(handle, 0) if handle else None
        if wait not in (None, 0, 0x80):
            _kill_leftover_instances()
            # Asked again even with nothing found to end, since the search
            # takes a second and the old launch can finish during it.
            wait = kernel.WaitForSingleObject(handle, 3000)
    except Exception:
        LOG.exception("could not create the app instance mutex")
        return False
    if not handle:
        LOG.error("could not create the app instance mutex: CreateMutexW failed")
        return False
    if wait not in (0, 0x80):
        kernel.CloseHandle(handle)
        return False
    _STATE.instance_lock = handle
    return True


def release_instance_lock() -> None:
    """Let go of the app mutex, if this launch holds it."""
    if not _STATE.instance_lock:
        return
    try:
        ctypes.windll.kernel32.ReleaseMutex(_STATE.instance_lock)
        ctypes.windll.kernel32.CloseHandle(_STATE.instance_lock)
    finally:
        _STATE.instance_lock = None


def write_runtime_state(ws_port: int) -> None:
    """Write this launch's pid and port, for maintenance to find the app by."""
    state = {"pid": os.getpid(), "wsPort": int(ws_port), "startedAt": int(time.time())}
    if not write_atomic(str(_RUNTIME_STATE), state, prefix=".runtime-state-", durable=False):
        LOG.warning("runtime-state.json wasn't written, which only maintenance misses")


def clear_runtime_state() -> None:
    """Delete this launch's runtime state, once it stops."""
    with contextlib.suppress(OSError):
        _RUNTIME_STATE.unlink(missing_ok=True)


def _port_free(port: int) -> bool:
    try:
        probe = socket.create_server(("127.0.0.1", port))
    except OSError:
        return False
    probe.close()
    return True


def _any_port() -> int:
    try:
        with socket.create_server(("127.0.0.1", 0)) as probe:
            return int(probe.getsockname()[1])
    except OSError as e:
        LOG.warning("Windows had no port to give: %r", e)
        return 0


def _port_holders(port: int) -> set[int]:
    try:
        out = subprocess.run(
            [NETSTAT, "-ano"], capture_output=True, timeout=15, check=False
        ).stdout.decode("ascii", "replace")
    except (OSError, subprocess.SubprocessError) as e:
        LOG.warning("netstat failed: %r", e)
        return set()
    # Picked out by the empty far end, as Windows translates the word LISTENING.
    listening = re.compile(
        rf"^\s*TCP\s+\S+:{port}\s+(?:0\.0\.0\.0|\[::\]):0\s+\S+\s+(\d+)\s*$", re.MULTILINE
    )
    return {int(pid) for pid in listening.findall(out)} - {0, 4, os.getpid()}


def _kill_our_stale(port: int) -> bool:
    holders = _port_holders(port)
    if not holders:
        return False
    parent_of, commands = _parent_map(), _python_commands()
    ended = False
    for pid in holders:
        if not _ours(pid, parent_of, commands):
            continue
        LOG.info("asking pid %s, a backend of ours left on port %s, to close", pid, port)
        _end(pid, force=False)
        ended = True
        until = time.monotonic() + 3
        while not _port_free(port) and time.monotonic() < until:
            time.sleep(0.15)
        if not _port_free(port):
            LOG.warning("pid %s didn't close when asked, so it is forced", pid)
            _end(pid)
    return ended


def choose_port(preferred: str | int, label: str) -> int:
    """Return a free port for `label`, `preferred` when it can be had."""
    preferred = int(preferred)
    if _port_free(preferred):
        return preferred
    if _kill_our_stale(preferred):
        for _ in range(20):
            if _port_free(preferred):
                return preferred
            time.sleep(0.25)
    holder = next((image_of(pid) or f"PID {pid}" for pid in _port_holders(preferred)), "")
    # Hyper-V can reserve hundreds of ports in a row, and a reserved one looks
    # busy, so the last try is whichever port Windows gives.
    nearby = range(preferred + 1, min(preferred + 21, 65536))
    alt = next((port for port in nearby if _port_free(port)), 0) or _any_port()
    if alt:
        LOG.warning(
            "VG-PORT-001 port %s (%s) busy (%s); using alternate %s", preferred, label, holder, alt
        )
        return alt
    die(
        "VG-PORT-001",
        f"No port could be opened for the {label}. Port {preferred} is held by "
        f"{holder or 'another program'}. Close it, or set WS_PORT in backend\\.env "
        f"to a free port.",
    )


def wait_bridge(launch_id: str, timeout: float) -> bool:
    """Wait for the backend to publish .overseer/bridge.json for this launch."""
    # The file survives from the previous run, so it only counts once it names
    # this launch. It is matched on the launch id because the venv's
    # python.exe re-execs, so the pid handed to Popen is not the pid the
    # backend reports.
    bridge = OVERSEER_DIR / "bridge.json"
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        try:
            data = json.loads(bridge.read_text(encoding="utf-8"))
            if int(data.get("wsPort", 0)) > 0 and data.get("launchId") == launch_id:
                return True
        except (OSError, ValueError, TypeError, AttributeError):
            pass
        time.sleep(0.6)
    LOG.warning("the backend didn't write %s within %ss", bridge, int(timeout))
    return False


def _rotate(path: Path, keep: int = 5, over: int = 2 * 1024 * 1024) -> None:
    names = [path, *(path.with_name(f"{path.name}.{n}") for n in range(1, keep + 1))]
    try:
        if path.stat().st_size <= over:
            return
        for newer, older in reversed(list(itertools.pairwise(names))):
            if newer.exists():
                newer.replace(older)
    except OSError:
        pass


def backend_output(*, prod: bool) -> IO[str] | None:
    """Open the backend's console log, rotated, for a launch with --prod."""
    if not prod:
        return None
    try:
        OVERSEER_DIR.mkdir(exist_ok=True)
        _rotate(_CONSOLE_LOG)
        # Line buffered, so the last lines before a crash make it to disk.
        return _CONSOLE_LOG.open("a", encoding="utf-8", errors="replace", buffering=1)
    except OSError:
        return None


def tail_backend_log(lines: int = 12) -> str:
    """Return the backend console log's last `lines` lines, for an error message."""
    try:
        with _CONSOLE_LOG.open(encoding="utf-8", errors="replace") as log:
            last = deque(log, maxlen=lines)
    except OSError:
        return ""
    return "".join(last).rstrip("\n")


def stop(proc: subprocess.Popen[bytes]) -> None:
    """Stop the backend, politely first and then its whole process tree by force."""
    if proc.poll() is not None:
        return
    with contextlib.suppress(OSError, ValueError):
        proc.send_signal(signal.CTRL_BREAK_EVENT)
    with contextlib.suppress(subprocess.TimeoutExpired):
        proc.wait(timeout=2)
        return
    LOG.warning("pid %s ignored a graceful shutdown, so its process tree is forced", proc.pid)
    _end(proc.pid)
    with contextlib.suppress(subprocess.TimeoutExpired):
        proc.wait(timeout=1.5)


def open_process(pid: int) -> int | None:
    """Open a handle that says when `pid` ends, or return None if it already has."""
    synchronize, inherit = 0x00100000, False
    try:
        return _winapi.OpenProcess(synchronize, inherit, pid)
    except OSError:
        return None


def first_to_end(*handles: int) -> int:
    """Wait for any of these processes to end and return which, by its place in the call."""
    wait_all = False
    return _winapi.WaitForMultipleObjects(handles, wait_all, _winapi.INFINITE)


def wait_window(window: int | None) -> None:
    """Wait for the window to close, or until Ctrl+C without one."""
    if window is None:
        # Not Event().wait(), which Ctrl+C can't interrupt on Windows.
        while True:
            time.sleep(3600)
    first_to_end(window)


def _write_to(log: IO[str]) -> None:
    sys.stdout.flush()
    sys.stderr.flush()
    for std, fd in ((-11, 1), (-12, 2)):
        os.dup2(log.fileno(), fd)
        ctypes.windll.kernel32.SetStdHandle(std, msvcrt.get_osfhandle(fd))
    sys.stdout = sys.stderr = log


def serves_here(py: str) -> bool:
    """Whether `py` is the Python running this, so the backend can run in this process."""
    return Path(py).resolve() == Path(sys.executable).resolve()


def serve_here(py: str, ws_port: int, launch_id: str, log: IO[str] | None) -> None:
    """Start the backend in this process, or stop with why it didn't start."""
    os.environ["WS_PORT"] = str(ws_port)
    os.environ["OVERSEER_LAUNCH_ID"] = launch_id
    os.chdir(BACKEND)
    if log is not None:
        _write_to(log)
    # Nothing outside this process is left to notice a native crash, so it at
    # least leaves a stack in the log. The stamp goes until the bridge is up,
    # so a crash on the way there gets the packages checked next launch.
    faulthandler.enable(sys.stderr)
    stamp: bytes | None = None
    with contextlib.suppress(OSError):
        stamp = _RUNTIME_OK.read_bytes()
    forget_runtime()
    try:
        import app

        app.start()
    except (Exception, SystemExit):
        LOG.exception("VG-BACKEND-001 backend did not start")
        _check_runtime(py)
        die("VG-BACKEND-001", "The backend didn't start.")
    if stamp is not None:
        with contextlib.suppress(OSError):
            _RUNTIME_OK.write_bytes(stamp)


def _serve_beside(
    py: str, ws_port: int, launch_id: str, log: IO[str] | None, window: int | None
) -> None:
    # Runs the backend in a process of its own, until it or the window ends.
    proc = subprocess.Popen(
        [py, "app.py"],
        cwd=str(BACKEND),
        env={**os.environ, "WS_PORT": str(ws_port), "OVERSEER_LAUNCH_ID": launch_id},
        stdout=log,
        stderr=subprocess.STDOUT if log is not None else None,
        creationflags=subprocess.CREATE_NEW_PROCESS_GROUP,
    )
    details = (
        "See .overseer\\backend-console.log for details."
        if log is not None
        else "Its output is above."
    )
    try:
        if not wait_bridge(launch_id, 40):
            forget_runtime()
            LOG.error("VG-BACKEND-001 backend did not start; last output:\n%s", tail_backend_log())
            die("VG-BACKEND-001", f"The backend didn't start. {details}")
        backend = open_process(proc.pid)
        watched = [h for h in (backend, window) if h is not None]
        if backend is not None and first_to_end(*watched) == 1:
            LOG.info("the window that started this backend has closed, so it is shutting down")
            return
        proc.wait()
        forget_runtime()
        LOG.error(
            "VG-BACKEND-001 backend exited (code %s); last output:\n%s",
            proc.returncode,
            tail_backend_log(),
        )
        die(
            "VG-BACKEND-001",
            f"The backend stopped unexpectedly (exit {proc.returncode}). {details}",
            status=1,
        )
    finally:
        stop(proc)


def parent_pid() -> int | None:
    """Return the pid after --parent, if one was given."""
    try:
        return int(sys.argv[sys.argv.index("--parent") + 1])
    except (ValueError, IndexError):
        return None


def main() -> None:
    """Run the backend until it stops or the window after --parent closes."""
    load_env(ROOT / ".env", BACKEND / ".env")
    parent = parent_pid()
    # Opened before the checks, which can take minutes, because Windows gives a
    # closed window's pid to the next program that starts.
    window = None if parent is None else open_process(parent)
    if parent is not None and window is None:
        LOG.info("the window that started this backend has already closed")
        return
    if not acquire_instance_lock():
        LOG.info("a backend is already being served, so this launch leaves it")
        return
    served = False
    log = None
    wanted = int(env_number("WS_PORT", 7878, low=1, high=65535))
    try:
        # Setup finds the app by this, also while a box about broken packages
        # is open, which tells you to run setup.
        write_runtime_state(wanted)
        py = resolve_python()
        validate_runtime(py)
        log = backend_output(prod="--prod" in sys.argv)
        ws_port = choose_port(wanted, "WebSocket bridge")
        launch_id = secrets.token_hex(8)
        LOG.info("starting stack: ws=%s", ws_port)
        write_runtime_state(ws_port)
        if serves_here(py):
            serve_here(py, ws_port, launch_id, log)
            served = True
            wait_window(window)
            LOG.info("the window that started this backend has closed, so it is shutting down")
            return
        _serve_beside(py, ws_port, launch_id, log, window)
    finally:
        if log is not None:
            with contextlib.suppress(OSError):
                log.close()
        # Before the lock, since the next launch writes its own once it has that.
        clear_runtime_state()
        release_instance_lock()
        if served:
            os._exit(0)


def _report_crash() -> None:
    import traceback

    trace = traceback.format_exc()
    # stderr is the backend's log by now, which may be closed already.
    with contextlib.suppress(OSError, ValueError):
        print(trace, file=sys.stderr)
    crash = OVERSEER_DIR / "crash.log"
    try:
        OVERSEER_DIR.mkdir(exist_ok=True)
        _rotate(crash)
        stamp = time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime())
        with crash.open("a", encoding="utf-8") as log:
            log.write(f"\n--- {stamp} ---\n{trace}")
    except OSError as e:
        LOG.warning("%s wasn't written: %r", crash, e)
    last = trace.strip().rpartition("\n")[2]
    _tell(f"Valorant Overseer stopped with an error.\n\n{last}\n\nDetails were saved to:\n{crash}")


def _check_bridge(tmp: Path) -> None:
    def bridge(**fields: object) -> None:
        (tmp / "bridge.json").write_text(json.dumps(fields), encoding="utf-8")

    bridge(wsPort=7878, pid=4242, launchId="an-older-launch")
    check(not wait_bridge("mine", 1.2), "a stale bridge was accepted")

    bridge(wsPort=0, pid=999, launchId="mine")
    check(not wait_bridge("mine", 1.2), "a portless bridge was accepted")


def _check_stamp(tmp: Path) -> None:
    site = tmp / "venv" / "Lib" / "site-packages"
    site.mkdir(parents=True)
    py = str(tmp / "venv" / "Scripts" / "python.exe")
    (site / "requests-2.34.2.dist-info").mkdir()
    before = _runtime_stamp(py)
    check(before and before == _runtime_stamp(py), "the same runtime, the same stamp")
    (site / "requests-2.34.2.dist-info").rename(site / "requests-2.35.0.dist-info")
    check(_runtime_stamp(py) != before, "an upgraded package went unnoticed")
    check(_runtime_stamp(str(tmp / "nowhere" / "python.exe")) == "")


def _check_crash(tmp: Path) -> None:
    from unittest import mock

    with (
        mock.patch(f"{__name__}._tell") as told,
        mock.patch.object(sys, "stderr", io.StringIO()) as shut,
    ):
        shut.close()
        try:
            int("boom")
        except ValueError:
            _report_crash()
        check(told.called, "a closed log kept the crash dialog away")
        wrote = (tmp / "crash.log").read_text(encoding="utf-8")
        check("boom" in wrote, "a closed log kept crash.log away")


def _check_main(tmp: Path) -> None:
    from unittest import mock

    state = tmp / "runtime-state.json"

    def broken(_py: str) -> NoReturn:
        check(_recorded_pid() == os.getpid(), "setup can't find a launch that shows a box")
        raise SystemExit(CANT_START)

    with (
        mock.patch(f"{__name__}._RUNTIME_STATE", state),
        mock.patch.object(sys, "argv", ["run.py"]),
        mock.patch(f"{__name__}.load_env"),
        mock.patch(f"{__name__}.acquire_instance_lock", return_value=True),
        mock.patch(f"{__name__}.resolve_python", return_value="python.exe"),
        mock.patch(f"{__name__}.validate_runtime", side_effect=broken),
        contextlib.suppress(SystemExit),
    ):
        main()
    check(not state.exists(), "a launch that ended left its pid behind")


def _check_lock() -> None:
    from unittest import mock

    with (
        mock.patch("ctypes.windll") as windows,
        mock.patch(f"{__name__}._kill_leftover_instances"),
    ):
        windows.kernel32.WaitForSingleObject.side_effect = [0x102, 0]
        check(acquire_instance_lock(), "a launch that ended by itself was still in the way")
        release_instance_lock()


def _check_pins(tmp: Path) -> None:
    from unittest import mock

    # The real verify_installed.py, against pins that only pip fails.
    pins = tmp / "requirements.txt"
    pins.write_text("pip==0.0.1\n", encoding="utf-8")
    with mock.patch(f"{__name__}.BACKEND", tmp):
        _check_runtime(sys.executable)


def _check_env(tmp: Path) -> None:
    from unittest import mock

    env_file = tmp / ".env"
    for encoding in ("utf-8", "utf-16"):
        env_file.write_text("=====\nOVERSEER_CHECK=1\n", encoding=encoding)
        with (
            mock.patch.dict(os.environ),
            mock.patch.object(sys, "stderr", io.StringIO()) as said,
            mock.patch("common.env._warn") as logged,
        ):
            load_env(env_file)
            read = os.environ.get("OVERSEER_CHECK")
        check(f"line 1 of {env_file}" in said.getvalue(), "a bad line went unsaid")
        check(logged.called, "a bad line isn't in the log, which is all the window keeps")
        check(encoding == "utf-16" or read == "1", "the line after a divider was lost")
    with (
        mock.patch.object(Path, "read_text", side_effect=PermissionError("held")),
        mock.patch("common.jsonstore.time.sleep"),
        mock.patch("common.env._say") as logged,
    ):
        load_env(tmp, env_file)
    check(logged.call_count == 1, "a held file or a folder was read, or went unsaid")


def _check_store(tmp: Path) -> None:
    import threading
    from unittest import mock

    store = tmp / "store.json"
    store.write_text("1", encoding="utf-8")
    held = store.open(encoding="utf-8")
    threading.Timer(0.3, held.close).start()
    check(write_atomic(str(store), 2, prefix=".store-"), "a file briefly held lost a save")
    check(store.read_text(encoding="utf-8") == "2")
    with (
        mock.patch("common.jsonstore.json.load", side_effect=PermissionError("bad sector")),
        mock.patch("common.jsonstore.time.sleep"),
    ):
        from common import read_json

        check(read_json(str(store), 3) == 3, "a store on a bad sector stopped its reader")
    check(not store.exists() and len(list(tmp.glob("store.json.unreadable-*"))) == 1)


def _check_ports() -> None:
    from unittest import mock

    with (
        mock.patch(f"{__name__}._kill_our_stale", return_value=False),
        mock.patch(f"{__name__}._port_holders", return_value=set()),
        mock.patch(f"{__name__}._any_port", return_value=40000),
    ):
        for preferred in (7878, 65535):
            with mock.patch(f"{__name__}._port_free", side_effect=lambda port: port == 40000):
                check(choose_port(preferred, "bridge") == 40000, "reserved ports ended the launch")
    with socket.create_server(("127.0.0.1", 0)) as taken:
        check(not _port_free(taken.getsockname()[1]), "a port in use read as free")
    check(_port_free(_any_port()), "Windows' own pick wasn't free")


def _check_ends() -> None:
    from unittest import mock

    for status in (CANT_START, 1):
        said = None
        try:
            with mock.patch(f"{__name__}._tell"):
                die("VG-TEST-001", "Only a check.", status=status)
        except SystemExit as ended:
            said = ended.code
        check(said == status, "the window can't tell a launch that never worked")

    brief = subprocess.Popen([sys.executable, "-c", "input()"], stdin=subprocess.PIPE)
    handle = present(open_process(brief.pid))
    brief.communicate(b"\n")
    check(first_to_end(handle) == 0, "a process that ended was still waited on")


def _check_own_backend(tmp: Path) -> None:
    import shutil
    from unittest import mock

    # Every file the backend writes is beside its code, so a copy of the code
    # leaves the owner's alone. It ends with its stdin, also when this is killed.
    left_out = shutil.ignore_patterns("data", "__pycache__", ".env*")
    shutil.copytree(BACKEND, tmp / "backend", ignore=left_out)
    shutil.copy(ROOT / "VERSION", tmp)
    code = (
        "import os, sys, cards, valapi\n"
        "valapi.get = cards.art = lambda *_asked: None\n"
        "import app\n"
        "app.start()\n"
        "sys.stdin.read()\n"
        "os._exit(0)"
    )
    launch = secrets.token_hex(8)
    proc = subprocess.Popen(
        [resolve_python(), "-c", code],
        cwd=tmp / "backend",
        env={
            **os.environ,
            "WS_PORT": str(_any_port()),
            "OVERSEER_LAUNCH_ID": launch,
            "DATA_SOURCE": "demo",
            "LOCALAPPDATA": str(tmp),
        },
        stdin=subprocess.PIPE,
        stdout=subprocess.DEVNULL,
        stderr=subprocess.STDOUT,
    )
    try:
        with mock.patch(f"{__name__}.OVERSEER_DIR", tmp / ".overseer"):
            check(
                wait_bridge(launch, 45),
                "the launcher did not recognise a backend it started itself",
            )
    finally:
        try:
            proc.communicate(timeout=10)
        except subprocess.TimeoutExpired:
            _end(proc.pid)
            proc.wait()


def _self_check() -> None:
    import logging
    import tempfile
    from unittest import mock

    logging.disable()
    with tempfile.TemporaryDirectory() as made:
        tmp = Path(made)
        with mock.patch(f"{__name__}.OVERSEER_DIR", tmp):
            for checks in (
                _check_bridge,
                _check_stamp,
                _check_crash,
                _check_main,
                _check_pins,
                _check_env,
                _check_store,
            ):
                checks(tmp)
            _check_lock()
    _check_ports()
    _check_ends()
    with tempfile.TemporaryDirectory() as made:
        _check_own_backend(Path(made))
    print("run self-check OK (a launch recognises its own backend)")


if __name__ == "__main__" and "--self-check" in sys.argv:
    _self_check()
    raise SystemExit(0)

if __name__ == "__main__":
    try:
        main()
    except KeyboardInterrupt:
        pass
    except SystemExit:
        raise
    except Exception:
        _report_crash()
        sys.exit(1)
