"""Entry point so that `python3 -I audio_id_cli.py ...` works without touching sys.path from outside."""
import os
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))

from audio_id.run import main  # noqa: E402

if __name__ == "__main__":
    sys.exit(main())
