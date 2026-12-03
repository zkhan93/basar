#!/usr/bin/env bash
# Download the face, object and hand models into models/ (not in git: 51 MB), each
# checked against a pinned SHA-256, and make YuNet's input size flexible.
#
#   tools/fetch-models.sh          # once; tools/deploy-pi.sh copies models/ to the Pi
#
# | file                          | model                  | source                 | licence    |
# | yunet-2023mar-dynamic.onnx    | YuNet face detector    | OpenCV model zoo       | MIT        |
# | sface-2021dec.onnx            | SFace face fingerprint | OpenCV model zoo       | Apache-2.0 |
# | nanodet-plus-m-320.onnx       | NanoDet-Plus-m, COCO   | RangiLyu/nanodet v1.0.0-alpha-1 | Apache-2.0 |
# | palm-detection-mediapipe-2023feb.onnx       | MediaPipe palm detector | OpenCV model zoo | Apache-2.0 |
# | handpose-estimation-mediapipe-2023feb.onnx  | MediaPipe hand landmarks | OpenCV model zoo | Apache-2.0 |
#
# YuNet ships with a fixed 640×640 input; ONNX Runtime cannot resize a fixed
# input, and padding a 640×360 frame to 640×640 would waste ~40% of every
# run. Its graph is fully convolutional, so the input's height and width are
# simply declared dynamic (checked: it runs at 640×384 and 320×192).
set -euo pipefail
REPO="$(cd "$(dirname "$0")/.." && pwd)"
OUT="$REPO/models"
mkdir -p "$OUT"
fetch() {  # url  file  sha256
  if [ -f "$OUT/$2" ] && echo "$3  $OUT/$2" | sha256sum -c --quiet 2>/dev/null; then return; fi
  echo "fetching $2"
  curl -sSLf -o "$OUT/$2.part" "$1"
  echo "$3  $OUT/$2.part" | sha256sum -c --quiet || { echo "checksum mismatch for $2"; rm -f "$OUT/$2.part"; exit 1; }
  mv "$OUT/$2.part" "$OUT/$2"
}
fetch https://github.com/opencv/opencv_zoo/raw/main/models/face_detection_yunet/face_detection_yunet_2023mar.onnx \
  yunet-2023mar.onnx 8f2383e4dd3cfbb4553ea8718107fc0423210dc964f9f4280604804ed2552fa4
fetch https://github.com/opencv/opencv_zoo/raw/main/models/face_recognition_sface/face_recognition_sface_2021dec.onnx \
  sface-2021dec.onnx 0ba9fbfa01b5270c96627c4ef784da859931e02f04419c829e83484087c34e79
fetch https://github.com/RangiLyu/nanodet/releases/download/v1.0.0-alpha-1/nanodet-plus-m_320.onnx \
  nanodet-plus-m-320.onnx 4f12723cce3d48e47ca92cb925ba74d97a965c069208edca660bbb9f7ce2c610
fetch https://github.com/opencv/opencv_zoo/raw/main/models/palm_detection_mediapipe/palm_detection_mediapipe_2023feb.onnx \
  palm-detection-mediapipe-2023feb.onnx 78ff51c38496b7fc8b8ebdb6cc8c1abb02fa6c38427c6848254cdaba57fcce7c
fetch https://github.com/opencv/opencv_zoo/raw/main/models/handpose_estimation_mediapipe/handpose_estimation_mediapipe_2023feb.onnx \
  handpose-estimation-mediapipe-2023feb.onnx db0898ae717b76b075d9bf563af315b29562e11f8df5027a1ef07b02bef6d81c

if [ ! -f "$OUT/yunet-2023mar-dynamic.onnx" ]; then
  echo "making YuNet's input size dynamic"
  uv run -q --no-project --with onnx python - "$OUT" <<'PY'
import sys, onnx
out = sys.argv[1]
m = onnx.load(f"{out}/yunet-2023mar.onnx")
d = m.graph.input[0].type.tensor_type.shape.dim
d[2].dim_param, d[3].dim_param = "height", "width"
for o in m.graph.output:
    o.type.tensor_type.shape.dim[1].dim_param = "anchors"
onnx.save(m, f"{out}/yunet-2023mar-dynamic.onnx")
PY
fi
ls -la "$OUT"
