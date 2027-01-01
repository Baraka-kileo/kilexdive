"""Deterministic tests for PipeWire capture age. No desktop or GI runtime needed."""

import importlib.util
import io
import json
from pathlib import Path
import sys
from types import SimpleNamespace
import unittest
from unittest.mock import patch


ROOT = Path(__file__).resolve().parents[1]
DESKTOP = ROOT / "crates/buadive-cursor/src/screenshot/desktop.py"
WORKER = ROOT / "crates/buadive-core/src/worker.py"
SECOND = 1_000_000_000
CLOCK_TIME_NONE = (1 << 64) - 1


class WaylandDisplay:
    pass


def load_desktop():
    spec = importlib.util.spec_from_file_location("desktop", DESKTOP)
    desktop = importlib.util.module_from_spec(spec)
    fake_gi = SimpleNamespace(require_version=lambda *_: None)
    repository = SimpleNamespace(
        Gdk=SimpleNamespace(Display=SimpleNamespace(get_default=WaylandDisplay)),
        GdkPixbuf=SimpleNamespace(
            Colorspace=SimpleNamespace(RGB=0),
            Pixbuf=SimpleNamespace(new_from_bytes=lambda *args: object()),
        ),
        GLib=SimpleNamespace(Bytes=SimpleNamespace(new=bytes)),
    )
    fake_gi.repository = repository
    with (
        patch.dict(sys.modules, {"gi": fake_gi, "gi.repository": repository}),
        patch.dict("os.environ", {}, clear=True),
    ):
        spec.loader.exec_module(desktop)
    return desktop


def sample(pts):
    data = bytes(4)
    buffer = SimpleNamespace(
        pts=pts, get_size=lambda: len(data), extract_dup=lambda *_: data,
    )
    return SimpleNamespace(
        get_buffer=lambda: buffer,
        get_caps=lambda: SimpleNamespace(
            get_structure=lambda _: SimpleNamespace(get_value=lambda _: 1),
        ),
        get_segment=lambda: SimpleNamespace(to_running_time=lambda _, pts: pts),
    )


class WaylandCaptureTests(unittest.TestCase):
    def test_reuse_preserves_capture_time_then_new_sample_advances_it(self):
        desktop = load_desktop()
        portal = desktop.Portal.__new__(desktop.Portal)
        now = iter([10 * SECOND, 14 * SECOND])
        gst_times = iter([6 * SECOND, 10 * SECOND])
        frames = iter([sample(3 * SECOND), None, sample(8 * SECOND)])
        portal.last = None
        portal.gst = SimpleNamespace(
            CLOCK_TIME_NONE=CLOCK_TIME_NONE, Format=SimpleNamespace(TIME=0),
        )
        portal.pipe = SimpleNamespace(
            get_clock=lambda: SimpleNamespace(get_time=lambda: next(gst_times)),
            get_base_time=lambda: 2 * SECOND,
        )
        portal.sink = SimpleNamespace(
            try_pull_sample=lambda _: next(frames), is_eos=lambda: False,
        )

        with patch.object(desktop.time, "monotonic_ns", side_effect=lambda: next(now)):
            first = portal.frame()
            self.assertEqual(first[1], 9 * SECOND)
            self.assertIs(portal.frame(), first)
            self.assertEqual(portal.frame()[1], 14 * SECOND)

    def test_missing_pts_uses_receipt_time_once(self):
        desktop = load_desktop()
        portal = desktop.Portal.__new__(desktop.Portal)
        frames = iter([sample(CLOCK_TIME_NONE), None])
        portal.last = None
        portal.gst = SimpleNamespace(CLOCK_TIME_NONE=CLOCK_TIME_NONE)
        portal.pipe = SimpleNamespace(get_clock=lambda: None)
        portal.sink = SimpleNamespace(
            try_pull_sample=lambda _: next(frames), is_eos=lambda: False,
        )

        with patch.object(desktop.time, "monotonic_ns", side_effect=[10 * SECOND]):
            self.assertEqual(portal.frame()[1], 10 * SECOND)
            self.assertEqual(portal.frame()[1], 10 * SECOND)

    def test_worker_sends_timestamp_and_pixels_together(self):
        output = io.BytesIO()
        stdout = io.TextIOWrapper(output, write_through=True)
        requests = io.StringIO('["capture"]\n["monitor"]\n')
        responses = [(9 * SECOND, b"RGBA"), (0, 0, 16, 16)]
        with patch.object(sys, "stdin", requests), patch.object(sys, "stdout", stdout):
            exec(compile(WORKER.read_text(), str(WORKER), "exec"),
                 {"dispatch": lambda *_: responses.pop(0)})
        meta, tail = output.getvalue().split(b"\n", 1)
        self.assertEqual(json.loads(meta), {"ok": 9 * SECOND})
        self.assertEqual(tail[:4], b"RGBA")
        self.assertEqual(json.loads(tail[4:]), {"ok": [0, 0, 16, 16]})


if __name__ == "__main__":
    unittest.main()
