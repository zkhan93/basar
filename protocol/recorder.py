#!/usr/bin/env python3
"""A dora node that writes every event it receives to a file, for the harness.

    inputs:  any number of `event` outputs
    args:    --out <events.jsonl>

One JSON object per line, as received, flushed at once so nothing is lost
if the dataflow is stopped. Lines that are not JSON are kept, wrapped, so
the harness can say a node published prose.
"""

from __future__ import annotations

import argparse
import json

from dora import Node


def main() -> None:
    p = argparse.ArgumentParser()
    p.add_argument("--out", required=True)
    args = p.parse_args()
    with open(args.out, "w") as out:
        for event in Node():
            if event["type"] != "INPUT":
                continue
            for text in event["value"].to_pylist():
                try:
                    json.loads(text)
                    line = text
                except (TypeError, ValueError):
                    line = json.dumps({"_not_json": str(text), "_input": event["id"]})
                out.write(line + "\n")
                out.flush()


if __name__ == "__main__":
    main()
