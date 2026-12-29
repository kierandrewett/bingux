"""The reading and the curve of `bxdesktop.card_motion`, on frames made up in the test."""

from __future__ import annotations

from types import SimpleNamespace

import numpy as np
import pytest
from bxdesktop import card_motion as motion

REGION = (10, 10, 90, 60)


def screen(level: float) -> np.ndarray:
    """A 100 by 70 screen of dark grey with a bright card on the middle of REGION, `level` of the way to full."""
    pixels = np.full((70, 100, 3), 20, dtype=np.uint8)
    pixels[20:50, 30:70] = int(20 + (200 - 20) * level)
    return pixels


def frame(level: float, begin: float, end: float):
    return SimpleNamespace(begin=begin, end=end, shot=SimpleNamespace(pixels=screen(level)))


def test_the_curve_is_out_cubic_with_exact_ends():
    assert motion.out_cubic(0.0) == 0.0
    assert motion.out_cubic(1.0) == 1.0
    assert motion.out_cubic(0.5) == pytest.approx(0.875)
    assert motion.out_cubic(-1.0) == 0.0
    assert motion.out_cubic(2.0) == 1.0


def test_an_open_fades_and_grows_over_160_ms_after_the_delay():
    times = [0.0, 0.1, 0.1 + 0.08, 0.1 + 0.16, 1.0]
    (a, s), (b, t), (c, u), (d, v), (e, w) = motion.simulate([motion.Request(0.0, 1.0)], 0.1, times)
    assert (a, s) == (0.0, 0.9)
    assert (b, t) == (0.0, 0.9), "nothing happens until the delay is over"
    assert c == pytest.approx(0.875) and u == pytest.approx(0.9 + 0.1 * 0.875)
    assert (d, v) == (1.0, 1.0)
    assert (e, w) == (1.0, 1.0)


def test_a_close_fades_over_120_ms_and_leaves_the_scale_where_it_is():
    requests = [motion.Request(0.0, 1.0), motion.Request(1.0, 0.0)]
    out = motion.simulate(requests, 0.0, [0.99, 1.06, 1.12, 2.0])
    assert out[0] == (1.0, 1.0)
    assert out[1][0] == pytest.approx(1.0 - motion.out_cubic(0.06 / 0.12))
    assert out[1][1] == 1.0
    assert out[2][0] == 0.0 and out[3][0] == 0.0


def test_a_close_in_the_middle_of_an_open_fades_out_from_the_opacity_reached_and_freezes_the_scale():
    requests = [motion.Request(0.0, 1.0), motion.Request(0.04, 0.0)]
    reached, scale = motion.simulate(requests[:1], 0.0, [0.04])[0]
    (at_close, scale_at_close), (later, scale_later) = motion.simulate(requests, 0.0, [0.04, 0.04 + 0.06])
    assert at_close == pytest.approx(reached)
    assert later == pytest.approx(reached * (1.0 - motion.out_cubic(0.5)))
    assert scale_at_close == pytest.approx(scale) and scale_later == pytest.approx(scale)


def test_an_open_in_the_middle_of_a_close_runs_on_from_the_opacity_and_scale_the_card_has():
    requests = [motion.Request(0.0, 1.0), motion.Request(1.0, 0.0), motion.Request(1.05, 1.0)]
    ((low, _),) = motion.simulate(requests[:2], 0.0, [1.05])
    (start, start_scale), (half, half_scale), (end, end_scale) = motion.simulate(
        requests, 0.0, [1.05, 1.05 + 0.08, 1.05 + 0.16]
    )
    assert start == pytest.approx(low) and 0.0 < low < 1.0
    assert start_scale == 1.0, "the card never shrank, so it has nothing to grow from"
    assert half == pytest.approx(low + (1.0 - low) * 0.875)
    assert (end, end_scale) == (1.0, 1.0)


def test_the_opacity_and_width_are_read_from_a_frame():
    blank, final = screen(0.0), screen(1.0)
    frames = [frame(0.0, 0.0, 0.01), frame(0.5, 0.1, 0.12), frame(1.0, 0.2, 0.22)]
    readings = motion.read(frames, blank, final, REGION)
    assert readings[0].opacity == pytest.approx(0.0, abs=0.01) and readings[0].width is None
    assert readings[1].opacity == pytest.approx(0.5, abs=0.02)
    assert readings[1].width == 40 and readings[1].top == 20
    assert readings[2].opacity == pytest.approx(1.0, abs=0.01)
    assert readings[2].at == pytest.approx(0.21)
    assert motion.width_of(final, blank, REGION) == 40
    assert [r.opacity for r in motion.in_motion(readings)] == [readings[1].opacity]


def test_a_card_that_is_up_fades_out_from_full_when_it_is_closed():
    out = motion.simulate([motion.Request(1.0, 0.0)], 0.0, [0.5, 1.06, 2.0], up=True)
    assert out[0] == (1.0, 1.0)
    assert out[1][0] == pytest.approx(1.0 - motion.out_cubic(0.5))
    assert out[2] == (0.0, 1.0)
