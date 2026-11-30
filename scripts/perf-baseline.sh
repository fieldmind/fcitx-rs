#!/usr/bin/env bash
# Measure the release daemon over its real IPC path in a private runtime.
set -euo pipefail
cd "$(dirname "$0")/.."
cargo build --offline --release -p fcitx-daemon
mkdir -p target/tmp
root=$(mktemp -d "$PWD/target/tmp/perf-baseline.XXXXXX")
mkdir -p "$root/runtime"
chmod 700 "$root/runtime"
printf 'version = 1\n' >"$root/config.toml"
if [ "${FCITX_PERF_FULL_LEXICON:-0}" = 1 ]; then
    python3 - "$root/learned.toml" <<'PY'
import sys

with open(sys.argv[1], "w", encoding="utf-8") as output:
    output.write("version = 2\n")
    for number in range(10_000):
        output.write(
            f'[[entries]]\nengine = "pinyin"\ncode = "shi"\n'
            f'text = "测{number:04d}"\nselections = 1\nuser_word = true\n'
        )
PY
fi
daemon_pid=
cleanup() {
    [ -z "$daemon_pid" ] || kill "$daemon_pid" 2>/dev/null || true
    [ -z "$daemon_pid" ] || wait "$daemon_pid" 2>/dev/null || true
}
trap cleanup EXIT
env -u WAYLAND_DISPLAY -u DISPLAY \
    XDG_RUNTIME_DIR="$root/runtime" FCITX_RS_CONFIG="$root/config.toml" \
    target/release/fcitxd run >"$root/daemon.out" 2>"$root/daemon.err" &
daemon_pid=$!
pointer="$root/runtime/fcitx-rs/socket"
socket_path=
for attempt in {1..100}; do
    if [ -f "$pointer" ]; then
        socket_path=$(cat "$pointer")
        [ ! -S "$socket_path" ] || break
    fi
    kill -0 "$daemon_pid" 2>/dev/null || { cat "$root/daemon.err" >&2; exit 1; }
    sleep 0.1
done
[ -S "$socket_path" ] || { cat "$root/daemon.err" >&2; exit 1; }
python3 - "$socket_path" "${FCITX_PERF_FULL_LEXICON:-0}" <<'PY' | tee "$root/metrics.txt"
import json
import socket
import statistics
import sys
import time

WARMUP = 20
SAMPLES = 100

sock = socket.socket(socket.AF_UNIX)
sock.settimeout(10)
sock.connect(sys.argv[1])
reader = sock.makefile("r", encoding="utf-8")
ready = json.loads(reader.readline())
assert ready["effect"] == "ready" and ready["version"] == 11, ready

def request(frame):
    sock.sendall((json.dumps(frame, ensure_ascii=False) + "\n").encode("utf-8"))
    effects = []
    while True:
        line = reader.readline()
        if not line:
            raise RuntimeError("daemon closed the connection before Done")
        response = json.loads(line)
        if response["effect"] == "done":
            return effects
        effects.append(response)

assert any(e["effect"] == "update" for e in request({"op": "focus"}))
full_lexicon = sys.argv[2] == "1"
expected_commit = "测0000，" if full_lexicon else "是，"
latencies = []
started = None
for cycle in range(WARMUP + SAMPLES):
    commits = []
    if cycle == WARMUP:
        started = time.perf_counter()
    for char in "shi,":
        begin = time.perf_counter()
        effects = request({"op": "key", "keysym": ord(char),
                           "modifiers": 0, "utf8": char})
        if cycle >= WARMUP:
            latencies.append((time.perf_counter() - begin) * 1000)
        commits.extend(e["text"] for e in effects if e["effect"] == "commit")
    if "".join(commits) != expected_commit:
        raise RuntimeError(f"cycle {cycle}: unexpected commit {commits!r}")
elapsed = time.perf_counter() - started
ordered = sorted(latencies)
def percentile(p):
    return ordered[min(len(ordered) - 1, int((len(ordered) - 1) * p))]

print(f"sentence_cycles: {SAMPLES}")
print(f"total_ms: {elapsed * 1000:.3f}")
print(f"per_sentence_ms: {elapsed * 1000 / SAMPLES:.3f}")
print(f"key_latency_p50_ms: {statistics.median(latencies):.3f}")
print(f"key_latency_p95_ms: {percentile(0.95):.3f}")
print(f"key_latency_p99_ms: {percentile(0.99):.3f}")

phrase_latencies = []
phrase_start = None
for cycle in range(WARMUP + SAMPLES):
    commits = []
    if cycle == WARMUP:
        phrase_start = time.perf_counter()
    for char in "nihaoshijie ":
        begin = time.perf_counter()
        effects = request({"op": "key", "keysym": ord(char),
                           "modifiers": 0, "utf8": char})
        if cycle >= WARMUP:
            phrase_latencies.append((time.perf_counter() - begin) * 1000)
        commits.extend(e["text"] for e in effects if e["effect"] == "commit")
    if commits != ["你好", "世界"]:
        raise RuntimeError(f"phrase cycle {cycle}: unexpected commit {commits!r}")
phrase_elapsed = time.perf_counter() - phrase_start
phrase_ordered = sorted(phrase_latencies)
phrase_p95 = phrase_ordered[int((len(phrase_ordered) - 1) * 0.95)]
print(f"phrase_cycles: {SAMPLES}")
print(f"phrase_per_sentence_ms: {phrase_elapsed * 1000 / SAMPLES:.3f}")
print(f"phrase_key_latency_p95_ms: {phrase_p95:.3f}")

separated_latencies = []
for cycle in range(WARMUP + SAMPLES):
    commits = []
    for char in "xi'an ":
        begin = time.perf_counter()
        effects = request({"op": "key", "keysym": ord(char),
                           "modifiers": 0, "utf8": char})
        if cycle >= WARMUP:
            separated_latencies.append((time.perf_counter() - begin) * 1000)
        commits.extend(e["text"] for e in effects if e["effect"] == "commit")
    if commits != ["西安"]:
        raise RuntimeError(f"separator cycle {cycle}: unexpected commit {commits!r}")
separated_ordered = sorted(separated_latencies)
separator_p95 = separated_ordered[int((len(separated_ordered) - 1) * 0.95)]
print(f"separator_key_latency_p95_ms: {separator_p95:.3f}")

abbreviation_latencies = []
for cycle in range(WARMUP + SAMPLES):
    commits = []
    for char in "zg ":
        begin = time.perf_counter()
        effects = request({"op": "key", "keysym": ord(char),
                           "modifiers": 0, "utf8": char})
        if cycle >= WARMUP:
            abbreviation_latencies.append((time.perf_counter() - begin) * 1000)
        commits.extend(e["text"] for e in effects if e["effect"] == "commit")
    if commits != ["中国"]:
        raise RuntimeError(f"abbreviation cycle {cycle}: unexpected commit {commits!r}")
abbreviation_ordered = sorted(abbreviation_latencies)
abbreviation_p95 = abbreviation_ordered[int((len(abbreviation_ordered) - 1) * 0.95)]
print(f"abbreviation_key_latency_p95_ms: {abbreviation_p95:.3f}")

mixed_latencies = []
for cycle in range(WARMUP + SAMPLES):
    commits = []
    for char in "beijingdx ":
        begin = time.perf_counter()
        effects = request({"op": "key", "keysym": ord(char),
                           "modifiers": 0, "utf8": char})
        if cycle >= WARMUP:
            mixed_latencies.append((time.perf_counter() - begin) * 1000)
        commits.extend(e["text"] for e in effects if e["effect"] == "commit")
    if commits != ["北京大学"]:
        raise RuntimeError(f"mixed spelling cycle {cycle}: unexpected commit {commits!r}")
mixed_ordered = sorted(mixed_latencies)
mixed_p95 = mixed_ordered[int((len(mixed_ordered) - 1) * 0.95)]
print(f"four_character_mixed_key_latency_p95_ms: {mixed_p95:.3f}")
sock.close()
PY
awk '/VmRSS/{printf "daemon_rss_kb: %s\n", $2}' "/proc/$daemon_pid/status" | tee -a "$root/metrics.txt"
echo "performance evidence: $root"
