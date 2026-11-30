"""Pins the pixel → bearing reference (protocol/README.md §5.2)."""

import math
import sys
from pathlib import Path

import pytest

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))

from bearing import Camera, angle_gap, bearing

FX = 600.0


def cam(**mount):
    return Camera("t", 640, 480, FX, FX, 320.0, 240.0, **mount)


def test_the_centre_is_straight_ahead():
    assert bearing(cam(), 320, 240) == pytest.approx((0.0, 0.0))


def test_right_of_centre_is_negative_azimuth_and_up_is_positive_elevation():
    az, el = bearing(cam(), 320 + FX, 240)  # 45° to the right
    assert az == pytest.approx(-45.0) and el == pytest.approx(0.0)
    az, el = bearing(cam(), 320, 240 - FX)  # 45° up
    assert az == pytest.approx(0.0) and el == pytest.approx(45.0)


def test_the_image_edge_is_half_the_field_of_view():
    az, _ = bearing(cam(), 0, 240)
    assert az == pytest.approx(math.degrees(math.atan(320 / FX)))


def test_positive_yaw_turns_the_camera_left():
    az, el = bearing(cam(yaw=math.radians(30)), 320, 240)
    assert az == pytest.approx(30.0) and el == pytest.approx(0.0)


def test_positive_pitch_tilts_the_camera_down():
    az, el = bearing(cam(pitch=math.radians(10)), 320, 240)
    assert az == pytest.approx(0.0) and el == pytest.approx(-10.0)


def test_positive_roll_drops_the_right_side():
    # A point straight up in the image, with the right side dropped 90°,
    # now lies to the right of the robot.
    az, el = bearing(cam(roll=math.radians(90)), 320, 240 - FX)
    assert az == pytest.approx(-45.0) and el == pytest.approx(0.0, abs=1e-9)


def test_angle_gap_wraps():
    assert angle_gap(179.0, -179.0) == pytest.approx(2.0)
    assert angle_gap(10.0, 350.0) == pytest.approx(20.0)


def test_camera_files_load():
    root = Path(__file__).resolve().parent.parent / "fixtures" / "cameras"
    c = Camera.load(str(root / "test-640x480-mounted.json"))
    assert (c.width, c.height) == (640, 480)
    assert bearing(c, 320, 240) == pytest.approx((30.0, -10.0))
