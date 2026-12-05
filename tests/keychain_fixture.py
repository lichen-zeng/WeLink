"""An isolated native macOS keychain for test processes."""

import os
import secrets
import sys
import tempfile
from contextlib import contextmanager
from pathlib import Path
from unittest.mock import patch


@contextmanager
def disposable_keychain():
    if sys.platform != "darwin":
        yield
        return
    import Security as sec

    with tempfile.TemporaryDirectory(prefix="welink-test-keychain-") as tmp:
        filename = str(Path(tmp) / "synthetic.keychain")
        password = secrets.token_hex(24).encode()
        status, chain = sec.SecKeychainCreate(os.fsencode(filename), len(password), password, False, None, None)
        if status:
            raise RuntimeError(f"Could not create the disposable test keychain (OSStatus {status})")
        try:
            with patch.dict(os.environ, WELINK_KEYCHAIN=filename):
                yield chain
        finally:
            status = sec.SecKeychainDelete(chain)
            if status:
                raise RuntimeError(f"Could not remove the disposable test keychain (OSStatus {status})")
