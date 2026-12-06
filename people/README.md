# People

The people Basar knows, one JSON file each — a few fingerprints of their
face, as the faces node takes them — and beside it a folder of the faces
those fingerprints were taken from (`<name>/<captured_ns>.jpg`), to look at
in the web app's People page. Not in git: they are your family's faces.

    .venv/bin/python tools/people.py enrol zeeshan   # 30 s of your face, sitting as you will
    .venv/bin/python tools/people.py list
    .venv/bin/python tools/people.py enrol zeeshan --add   # more samples, keeping these
    .venv/bin/python tools/people.py samples zeeshan       # each sample's face file
    .venv/bin/python tools/people.py remove-sample zeeshan 3
    .venv/bin/python tools/people.py remove zeeshan
    .venv/bin/python tools/people.py test            # who is in view, live

`basar-people` reads this folder again whenever it changes and names faces
(`identified`); the gestures node, with `--people registered`, then listens
only to registered people's hands — and to everyone's while no one is
registered. Why Basar holds people at all: docs/DECISIONS.md AD-16.

Or from the web app, http://192.168.1.103:8095 (its People page): the same
files and the same recording code (`tools/registry.py`).
