"""`make.sh` starts this."""

import shutil
import sys

from .build import main

if __name__ == "__main__":
    if shutil.which("git") is None:
        sys.exit("Git isn't installed")
    main()
