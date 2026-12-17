# Measuring room performance

Use the same scripts on both installed-mode release binaries. These scripts
start temporary loopback hosts with synthetic history and separate credentials.
The execution test uses a local stub CLI. The browser test needs Chrome.

```sh
cargo build --locked --release -p quorum-native
bin=target/release/quorum-native
node scripts/bench-rooms.mjs "$bin"
node scripts/bench-rooms.mjs "$bin" --chrome
node scripts/bench-room-execution.mjs "$bin"
```

Use an idle machine and alternate the binary order across three runs. Check
the reported binary hash, input size and sample count. Compare medians of the
three run medians. Keep the tail measurements too. With small samples the
reported p95 is often the slowest observation.

## Installed host

The fixture starts with 24 rooms, 5,580 main messages, six tasks per room
and tool traces. The longest room has 1,440 messages. The execution test
waits for the matching run to finish over SSE and checks the transcript,
project file, aggregate store and SQLite mirror. It excludes model inference.

Local measurements on ARM64 macOS with Node 22.22.3 and Rust 1.95.0 compare
the previous implementation at `b245371` with this change. Times are in ms.

| Operation | Previous median | New median | Previous p95 | New p95 |
| --- | ---: | ---: | ---: | ---: |
| Submit until HTTP 202 | 34.925 | 19.862 | 40.097 | 22.869 |
| Submit until completed turn over SSE | 223.810 | 140.005 | 233.011 | 150.492 |
| Save until one short-room viewer updates | 32.160 | 17.313 | 34.990 | 18.994 |
| Save until eight long-room viewers update | 58.622 | 43.942 | 65.271 | 47.886 |
| Long-room read | 1.601 | 1.608 | 2.283 | 2.230 |
| Chrome open to rendered messages | 187.538 | 177.334 | 213.068 | 213.234 |
| Chrome rename to rendered title | 83.321 | 66.602 | 83.999 | 67.431 |

* Kept ordered reuse of committed room bytes with a 32 MiB retention budget
  and transactional single-room updates. The host still writes full JSON
  envelopes for compatibility. Multi-room changes, reordering and foreign
  SQLite writes must remain safe.
* A preliminary run before enabling the ARM SHA backend took 26.743 ms for
  one viewer and 199.420 ms for a stub turn. Profiling showed software hashing
  on the save path. The final measurements include the ARM-specific
  [sha2 feature](https://docs.rs/crate/sha2/0.10.9/features). The preliminary
  sample alone cannot isolate the benefit of this change.
* Replaced the byte-count disconnect rule after a reader fell behind during
  14 rapid changes. It received only the fourth state before disconnection.
  With one queued frame and coalesced updates it reached the final state.
  Permission is checked after waiting for capacity. A stalled transport can
  still time out after 15 seconds.

## Repeated review preparation

```sh
QUORUM_BENCH_REVIEW=1 cargo test --release --locked -p quorum-native --bin quorum-native \
  repeated_reviews_keep_only_the_authorized_diff_across_unrelated_edits -- --nocapture
```

This opt-in test prints 13 individual timings in nanoseconds after two
warmups per case. Each call must produce the expected output. The fixture
surrounds unrelated history with four recent edits and an older continuation.
It also verifies that a corrupted continuation stops contributing to the diff.
For historical comparisons use the same test fixture in both builds.

The paired experiment also ran the previous algorithm immediately beside the
new one in alternating order. This changes cache warmth relative to the
standalone command. With 352 unrelated edits of about 32 kB per side across
22 checkpoints, a correction requiring neither excerpts nor optional test
discovery fell from 103.665 ms to 0.0015 ms. The previous algorithm with
the new SHA backend took 32.027 ms. When excerpts were required, the
corresponding before and after times were 103.975 and 0.235 ms.

These timings measure only preparation of the review inputs. Required tests,
model calls and the review itself are outside this measurement. The host
still discovers affected tests on initial reviews and preserves pending
checks. Small sub-microsecond intervals are especially sensitive to noise.
