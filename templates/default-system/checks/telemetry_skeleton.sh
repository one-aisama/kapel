#!/bin/bash
#kapel setting: telemetry_skeleton=on
#kapel step: skeleton
# Runs the sample run of the project and looks for traces, metrics and logs in the OTLP JSON on its standard output.
run=telemetry/sample-run.sh
if [ ! -f "$run" ]; then
  echo "finding: $run | the script of the sample run is missing"
  exit 1
fi
found=0
if ! out=$(sh "$run"); then
  echo "finding: $run | the sample run failed"
  found=1
fi
for part in resourceSpans resourceMetrics resourceLogs; do
  if ! grep -q "\"$part\"" <<<"$out"; then
    echo "finding: $run | no $part in the output"
    found=1
  fi
done
if ! grep -q -E '"key"[[:space:]]*:[[:space:]]*"service\.name"' <<<"$out"; then
  echo "finding: $run | no resource attribute service.name in the output"
  found=1
fi
exit "$found"
