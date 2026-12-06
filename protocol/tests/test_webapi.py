"""The web app's API and the shared registry, without dora or a browser:
what a request does to the gestures and people folders, the lock shared
with the command line, and which files the node will serve."""

from __future__ import annotations

import os
import sys
import time
from pathlib import Path

import pytest

REPO = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(REPO / "nodes"))
sys.path.insert(0, str(REPO / "tools"))

import registry
from webapi import Api, Problem, Taps
from webwatch import static_file


@pytest.fixture
def api(tmp_path):
    sent = []
    a = Api(Taps(), sent.append, gestures=tmp_path / "gestures", people=tmp_path / "people")
    a.sent = sent
    return a


def test_a_named_swipe_is_registered_listed_and_removed(api):
    out = api.post("/api/gestures", {"name": "swipe_up", "kind": "swipe", "direction": "up"})
    assert out["done"]["stage"] == "done"
    assert "\033" not in out["done"]["text"]  # plain words for the browser
    rows = api.get("/api/gestures")["gestures"]
    assert rows == [
        {
            "name": "swipe_up",
            "role": "command",
            "kind": "swipe",
            "direction": "up",
            "samples": 0,
            "recorded": rows[0]["recorded"],
        }
    ]
    with pytest.raises(Problem) as e:  # one name per direction, as the tool says
        api.post("/api/gestures", {"name": "other", "kind": "swipe", "direction": "up"})
    assert e.value.code == 409
    assert api.delete("/api/gestures/swipe_up") == {"removed": "swipe_up"}
    assert api.get("/api/gestures")["gestures"] == []


def test_names_cannot_leave_the_folder(api, tmp_path):
    (tmp_path / "secret.json").write_text("{}")
    for bad in ("../secret", "..%2Fsecret", "", "Upper"):
        with pytest.raises(Problem) as e:
            api.delete(f"/api/gestures/{bad}")
        assert e.value.code == 404
        with pytest.raises(Problem) as e:
            api.post("/api/gestures", {"name": bad, "kind": "swipe", "direction": "up"})
        assert e.value.code == 400
    assert (tmp_path / "secret.json").exists()


def test_bad_requests_are_refused(api):
    for body in (
        {"name": "x", "kind": "wave"},
        {"name": "x", "role": "boss"},
        {"name": "x", "takes": 99},
        {"name": "x", "kind": "swipe", "direction": "sideways"},
    ):
        with pytest.raises(Problem) as e:
            api.post("/api/gestures", body)
        assert e.value.code == 400
    with pytest.raises(Problem):
        api.post("/api/people", {"name": "x", "seconds": 1})


def test_the_command_lines_lock_refuses_a_web_recording(api):
    folder = api.gestures
    folder.mkdir()
    # A terminal recording, alive: this process stands in for it.
    (folder / ".recording").write_text(f"thumbs_up {os.getpid()}")
    with pytest.raises(Problem) as e:
        api.post("/api/gestures", {"name": "fist", "role": "ignore"})
    assert e.value.code == 409 and "thumbs_up" in str(e.value)
    assert api.get("/api/gestures")["recording"] == "thumbs_up"
    # …and one that died leaves a lock that holds nothing.
    (folder / ".recording").write_text("thumbs_up 999999999")
    assert api.get("/api/gestures")["recording"] is None


def fingerprints(track=1, n=40, start=0):
    for i in range(n):
        yield {
            "type": "fingerprint",
            "track": track,
            "captured_ns": 1_000 + start + i,
            "face_px": 50,
            "vector": [1.0, 0.1 * (i % 3)],
        }


def test_a_web_enrolment_runs_on_the_taps_and_can_be_cancelled(api, monkeypatch):
    out = api.post("/api/people", {"name": "ada", "seconds": 5})
    assert out["job"]["state"] == "running"
    with pytest.raises(Problem) as e:  # one recording at a time
        api.post("/api/people", {"name": "bob", "seconds": 5})
    assert e.value.code == 409
    assert (api.people / ".enrolling").exists()
    time.sleep(0.3)
    api.post("/api/job/cancel", {})
    for _ in range(50):
        if api.job["state"] != "running":
            break
        time.sleep(0.1)
    assert api.job["state"] == "cancelled"
    assert not (api.people / ".enrolling").exists()
    assert api.get("/api/people")["people"] == []
    assert api.sent[-1]["kind"] == "job"


def test_enrolment_keeps_one_face_and_lists_counts_not_fingerprints(tmp_path):
    folder = tmp_path / "people"
    events = fingerprints()
    steps = list(registry.enrol(lambda _t: next(events, None), "ada", 0.3, folder, registry.PLAIN))
    assert steps[0]["stage"] == "start" and steps[-1]["stage"] == "done"
    assert any(s["live"] for s in steps)
    [row] = registry.person_rows(folder)
    assert row["name"] == "ada" and row["fingerprints"] > 5 and "vectors" not in row


def test_each_sample_keeps_its_face_and_can_be_removed_or_added_to(tmp_path):
    folder = tmp_path / "people"
    faces = {}

    def crop(track, captured_ns):  # the web node's memory of the faces node's crops
        return faces.setdefault((track, captured_ns), f"jpeg {captured_ns}".encode())

    events = fingerprints()
    steps = list(registry.enrol(lambda _t: next(events, None), "ada", 0.3, folder, crop=crop))
    assert steps[-1]["stage"] == "done"
    samples = registry.person_samples(folder, "ada")
    n = len(samples)
    assert n > 5 and all(s["crop"] for s in samples)
    first = registry.crop_file(folder, "ada", samples[0]["crop"])
    assert first and first.read_bytes().startswith(b"jpeg")
    assert registry.crop_file(folder, "ada", "../ada.json") is None  # nothing outside

    assert registry.remove_sample(folder, "ada", 0) == n - 1
    assert not first.exists(), "a removed sample's face goes with it"
    assert registry.remove_sample(folder, "ada", 99) is None

    events = fingerprints(start=100)
    list(registry.enrol(lambda _t: next(events, None), "ada", 0.3, folder, crop=crop, add=True))
    assert len(registry.person_samples(folder, "ada")) > n - 1, "added to, not replaced"

    registry.remove(folder, "ada")
    assert not (folder / "ada").exists(), "the faces go with the person"


def test_the_built_app_is_served_and_nothing_outside_it(tmp_path):
    dist = tmp_path / "dist"
    assert static_file("/", dist) is None  # not built
    (dist / "assets").mkdir(parents=True)
    (dist / "index.html").write_text("<html>")
    (dist / "assets" / "app-1a2b.js").write_text("")
    (tmp_path / "secret.txt").write_text("")
    assert static_file("/assets/app-1a2b.js", dist) == ((dist / "assets/app-1a2b.js"), True)
    assert static_file("/gestures", dist) == (dist / "index.html", False)  # a page of the app
    assert static_file("/assets/../../secret.txt", dist) == (dist / "index.html", False)
