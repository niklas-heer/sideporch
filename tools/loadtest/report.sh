#!/bin/sh
# Turns the JSON lines from run.sh into Markdown tables, one per image and
# size. Repeated runs of one image and size (files ending in -run1, -run2, …)
# share a table: each row shows the slowest run at that number of people (by
# Seen p95), the most memory any run used, and how many runs passed.
#
#   tools/loadtest/report.sh [tools/loadtest/results/*.jsonl]
set -eu

HERE=$(cd "$(dirname "$0")" && pwd)
[ "$#" -gt 0 ] || set -- "$HERE"/results/*.jsonl

for name in $(for file in "$@"; do basename "$file" .jsonl | sed 's/-run[0-9]*$//'; done | sort -u); do
  group=""
  for file in "$@"; do
    [ "$(basename "$file" .jsonl | sed 's/-run[0-9]*$//')" = "$name" ] && group="$group $file"
  done
  runs=$(echo "$group" | wc -w | tr -d ' ')
  echo "### $name"
  echo
  if [ "$runs" -gt 1 ]; then
    echo "| People online | Messages/s | Post p95 | Seen p95 | Seen p99 | Page p95 | Server CPU (avg) | Memory (max) | Runs passed | Result |"
    echo "| ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | --- |"
  else
    echo "| People online | Messages/s | Post p95 | Seen p95 | Seen p99 | Page p95 | Server CPU (avg) | Memory (max) | Result |"
    echo "| ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | --- |"
  fi
  # shellcheck disable=SC2086 # $group is a list of paths without spaces
  jq -rn --argjson limit "${LIMIT_MS:-1000}" --argjson many "$([ "$runs" -gt 1 ] && echo true || echo false)" '
    def ms: if . >= 1000 then "\(. / 1000 * 10 | round / 10) s" else "\(. | round) ms" end;
    def passed: .post_ms.p95 <= $limit and .delivery_ms.p95 <= $limit and .delivered_ratio >= 0.99
      and .post_errors == 0 and .page_errors == 0 and .socket_errors == 0 and .resyncs == 0;
    [inputs] | group_by(.users)[] |
      (max_by(.delivery_ms.p95)) as $slowest |
      (map(select(passed)) | length) as $ok |
      [
        $slowest.users,
        ($slowest.messages_per_s * 10 | round / 10),
        ($slowest.post_ms.p95 | ms),
        ($slowest.delivery_ms.p95 | ms),
        ($slowest.delivery_ms.p99 | ms),
        ($slowest.page_ms.p95 | ms),
        "\($slowest.server.cpu_avg_pct | round) %",
        "\(map(.server.memory_max_mib) | max | round) MiB"
      ]
      + (if $many then ["\($ok) of \(length)"] else [] end)
      + [if $ok == length then "ok" else "too slow" end]
      | "| " + (map(tostring) | join(" | ")) + " |"' $group
  echo
done
