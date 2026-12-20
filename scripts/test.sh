#!/bin/sh
# Run the test suite from WSL. Test binaries are Windows .exe files, which
# WSL runs natively; cargo-xwin would otherwise try to run them under wine.
CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUNNER=env exec cargo xwin test "$@"
