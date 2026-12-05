# Gestures

Your registered hand gestures, one JSON file each — recorded examples of a
held hand pose. Not in git: they are your hands.

    .venv/bin/python tools/gestures.py record open_palm --wake   # the wake gesture
    .venv/bin/python tools/gestures.py record thumbs_up          # a command
    .venv/bin/python tools/gestures.py record fist --ignore      # never a gesture: stops it arming
    .venv/bin/python tools/gestures.py record-swipe swipe_right  # a swipe, shown
    .venv/bin/python tools/gestures.py list
    .venv/bin/python tools/gestures.py remove thumbs_up
    .venv/bin/python tools/gestures.py test                      # try them, live

`basar-gestures` reads this folder again whenever it changes. How poses are
matched, and the wake → command rules: `crates/basar/src/gesture.rs`.

Or from the web app, http://192.168.1.103:8095 (its Gestures page): the same
files and the same recording code (`tools/registry.py`).
