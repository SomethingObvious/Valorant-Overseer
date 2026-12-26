# Copyright 2026 SomethingObvious. PolyForm Strict 1.0.0, see LICENSE.md.
"""The test the module self-checks make, kept under ``python -O``."""

import time
from collections.abc import Callable


def check(ok: object, why: object = "") -> None:
    """Fail the self-check with ``why`` unless ``ok`` is true."""
    if not ok:
        raise AssertionError(why)


def present[T](value: T | None, why: object = "") -> T:
    """Fail the self-check with ``why`` if ``value`` is None, else give it back."""
    if value is None:
        raise AssertionError(why)
    return value


def until(ready: Callable[[], object], secs: float = 10) -> bool:
    """Wait up to `secs` for `ready` to be true, and return whether it came to be."""
    by = time.monotonic() + secs
    while not ready():
        if time.monotonic() >= by:
            return False
        time.sleep(0.01)
    return True


def refused(
    action: Callable[[], object], error: type[Exception], why: object = "it wasn't refused"
) -> str:
    """Return what ``error`` says, or fail the self-check when ``action`` doesn't raise it."""
    try:
        action()
    except error as e:
        return str(e)
    raise AssertionError(why)
