#!/usr/bin/env bash
set -euo pipefail

[ "${SERVER_TESTS_TIMES:-on}" != off ] || exit 0

RUN_STATUS="$1"
TOTAL="$2"
THREADS="$3"
STAGES="$4"
REPORT="$5"
ALLOWED_PERCENT=15
COMPARED_RUNS=5
TAB="$(printf '\t')"

key="cpus=$(getconf _NPROCESSORS_ONLN 2>/dev/null || echo unknown) threads=$THREADS"
history="${SERVER_TESTS_TIMES_FILE:-}"
if [ -z "$history" ]; then
  common="$(git rev-parse --git-common-dir 2>/dev/null)" || common="$REPORT"
  history="$common/af-server-test-times.tsv"
fi

previous=""
[ ! -f "$history" ] \
  || previous="$(awk -F '\t' -v key="$key" '$1 == key' "$history" | tail -n "$COMPARED_RUNS")"

median() {
  sort -n | awk '{ value[NR] = $1 }
    END { if (NR) print int((value[int((NR + 1) / 2)] + value[int(NR / 2) + 1]) / 2) }'
}

stage_median() {
  printf '%s\n' "$previous" | awk -F '\t' -v stage="$1" '{
    count = split($3, part, " ")
    for (i = 1; i <= count; i++) {
      split(part[i], pair, "=")
      if (pair[1] == stage) print pair[2]
    }
  }' | median
}

base="$(printf '%s\n' "$previous" | awk -F '\t' 'NF { print $2 }' | median)"
slowest_stage=""
slowest_growth=0
echo "==> 단계별 시간(초): 이번 / 이 컴퓨터의 지난 중앙값"
while read -r stage seconds; do
  before="$(stage_median "$stage")"
  printf '    %-13s %6s / %s\n' "$stage" "$seconds" "${before:--}"
  if [ -n "$before" ] && [ "$((seconds - before))" -gt "$slowest_growth" ]; then
    slowest_growth=$((seconds - before))
    slowest_stage="$stage"
  fi
done < "$STAGES"
printf '    %-13s %6s / %s\n' total "$TOTAL" "${base:--}"

echo "==> 가장 긴 시험 10개(초)"
reports=()
for group in server other nested; do
  [ ! -f "$REPORT/$group/junit.xml" ] || reports+=("$REPORT/$group/junit.xml")
done
if [ "${#reports[@]}" -gt 0 ]; then
  awk '/<testcase / {
    if (!match($0, / time="[0-9.]+"/)) next
    seconds = substr($0, RSTART + 7, RLENGTH - 8)
    name = ""
    if (match($0, / name="[^"]*"/)) name = substr($0, RSTART + 7, RLENGTH - 8)
    suite = ""
    if (match($0, / classname="[^"]*"/)) suite = substr($0, RSTART + 12, RLENGTH - 13)
    printf "%s\t%s %s\n", seconds, suite, name
  }' "${reports[@]}" \
    | LC_ALL=C sort -t "$TAB" -k1,1 -rn \
    | awk -F '\t' 'NR <= 10 { printf "    %8.2f  %s\n", $1, $2 }'
fi

[ "$RUN_STATUS" = 0 ] || exit 0

if [ -z "$base" ]; then
  echo "==> 이 컴퓨터에 같은 설정의 지난 기록이 없어 비교하지 않습니다. 기록: $history"
elif [ "$((TOTAL * 100))" -gt "$((base * (100 + ALLOWED_PERCENT)))" ]; then
  echo "경고: 전체 ${TOTAL}초가 이 컴퓨터의 지난 중앙값 ${base}초보다 ${ALLOWED_PERCENT}% 넘게 깁니다. 실패로 치지 않습니다." >&2
  [ -z "$slowest_stage" ] || echo "      가장 늘어난 단계: $slowest_stage (+${slowest_growth}초)" >&2
  echo "      위의 가장 긴 시험을 확인하세요. 기록: $history" >&2
fi

printf '%s\t%s\t%s\n' "$key" "$TOTAL" \
  "$(awk '{ printf "%s%s=%s", (NR > 1 ? " " : ""), $1, $2 }' "$STAGES")" >> "$history"
