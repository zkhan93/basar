"""The scene renderer draws what truth() says it drew."""

import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))

from scene import Scene

SCENES = Path(__file__).resolve().parent.parent / "fixtures" / "scenes"


def pixel(frame: bytes, width: int, x: int, y: int) -> tuple[int, int, int]:
    i = (y * width + x) * 3
    return tuple(frame[i : i + 3])


def test_render_puts_the_square_where_placed_says():
    s = Scene.load(str(SCENES / "crossing.json"), 640, 480)
    for f in (0, 22, 44):
        (p,) = s.placed(f)
        img = s.render(f)
        assert len(img) == 640 * 480 * 3
        assert pixel(img, 640, p.x0, p.y0) == p.color
        assert pixel(img, 640, p.x1 - 1, p.y1 - 1) == p.color
        assert pixel(img, 640, p.x1, p.y0) == tuple(s.background)
        assert pixel(img, 640, p.x0 - 1, p.y0) == tuple(s.background)


def test_paths_interpolate_between_keyframes():
    s = Scene.load(str(SCENES / "crossing.json"), 640, 480)
    assert s.placed(0)[0].centre == (560.0, 240.0)
    assert s.placed(44)[0].centre == (80.0, 240.0)
    assert 300 < s.placed(22)[0].centre[0] < 340


def test_rendering_is_deterministic():
    a = Scene.load(str(SCENES / "rising-left.json"), 640, 480)
    b = Scene.load(str(SCENES / "rising-left.json"), 640, 480)
    assert a.render(10) == b.render(10)


def test_objects_exist_only_between_their_keyframes():
    s = Scene(
        {
            "frames": 10,
            "fps": 10,
            "objects": [
                {
                    "id": "o",
                    "color": [1, 2, 3],
                    "size": [4, 4],
                    "path": [[3, [10, 10]], [5, [20, 10]]],
                }
            ],
        },
        64,
        48,
    )
    assert [len(s.placed(f)) for f in range(8)] == [0, 0, 0, 1, 1, 1, 0, 0]
