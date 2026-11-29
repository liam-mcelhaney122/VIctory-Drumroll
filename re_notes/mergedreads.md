# Merged reads (mergedreads), 2026-11-28

Branch `fast/mergedreads` off `fast/streamlag` `5ce37eaf2`. Marks: **[code]** read in this branch,
**[log]** measured in the named file, **[derived]** computed from such data (how is said),
**[assumed]**. Scratchpad below = `C:\Users\Liam\AppData\Local\Temp\claude\0a4fa67e713e57f0\96e8ad38-6bd0-4db5-993b-0a2439c485ca\scratchpad`.

## 1. Result in short

- With the title's real batches of world 150-175 s (st-base), the joining code as built turns
  49,432 requests into 26,189 file reads (47 % fewer) for 1,678 MB read against 1,623 MB asked
  (3.4 % more) [log: `joinstats-st-base-150-175.tsv`, made by the Rust planner itself].
- Replayed without the title (one `--all` queue entry, 2026-11-28 19:30:24-19:31:36), with the drive
  in its good state (no read over 100 ms in any batch phase): the stretch was read once in 5.57 s and
  5.36 s joined against 6.77 s and 6.28 s singly, about 16 % faster [log: `replay3/replay3.tsv`].
  Under a slow tail the gain is only indicated, by `streamlag.md` section 10 (13 s against 6-7 s).
  It was not measured here, because the tail did not come tonight.
- Identity: every request still runs through `execute`; only where its source bytes come from
  changes. 44 dstorage tests pass with merging off, and the same 44 pass with
  `VICTORY_DSTORAGE_MERGE=1` set for the whole test process [log: test runs of this branch].

## 2. Design [code]

- `dstorage_merge.rs`. At `Lanes::submit`, `merge::roles` cuts the batch at its status entries and
  plans each stretch (`plan`). Requests that may join are file-sourced, use options `execute`
  serves, have a source and a destination, are not refused before their read, and have
  0 < size <= `most`. They are sorted by (file object, offset, queue index), and a neighbour joins
  while `offset <= end + gap` and the whole stays <= `most`. Overlaps join as their union; only
  joins of two or more are kept.
- A join's first request (lowest queue number) waits in `lane.reads`; the others wait in
  `lane.followers` and are counted in `entries()`, so queue capacity is unchanged. `start` takes
  the whole join, puts every member in `running`, and charges staging = joined length and the
  round robin = the sum of the member sizes.
- The worker reads the range once (`merge::with_span`): one read loop, no retries, into a buffer
  it keeps (up to `SCRATCH_KEPT`, 1 MiB). It then runs each member through `run` → `execute` in
  queue order. `read_into_now` copies the member's slice when it lies inside the buffer
  (`merge::serve`). If the joined read fails in any way (error, end of file, short read), nothing
  is served and every member reads alone, with that path's retries and errors. Members are
  finished under one lock after the join. `Lane::flush` is untouched.
- Switches: `VICTORY_DSTORAGE_MERGE=1` (through `opted`, read at every submit, so `VICTORY_AB`
  alternates it in diagnostics builds; default off). `VICTORY_DSTORAGE_MERGE_GAP` (default
  65,536) and `VICTORY_DSTORAGE_MERGE_MOST` (default 1,048,576) are read once.
  `VICTORY_DSTORAGE_MERGE_CHECK=<n>` re-reads every n-th served request the old way and compares
  the bytes (a warning on any difference or failure, a count line every 2,000).
- Why 64 KiB and 1 MiB [log: joinstats]: gap 16 KiB gives 44.8 % fewer reads for 0.9 % more bytes.
  64 KiB gives 47.0 % for 3.4 %. 256 KiB gives 49.8 % for 15.5 %. 1 MiB gives 52.5 % for 65.3 %.
  So 64 KiB is the knee. A 4 MiB largest read adds 0.5 points (25,940 reads), and sequential reads
  already run at 352-366 MB/s in 1 MiB pieces (`streamlag.md` §10.2).
- Memory: six workers × 1 MiB buffers = 6 MiB at most, within the 32 MiB staging limit. A
  member's own source copy goes through the existing `Scratch::Source`. Join sizes: p50 32 KB, p95
  461 KB, max 1 MiB; requests a join p50 2, p95 6, max 66.

Limits of the design:
- A join's members decode one after another on one worker (up to 66), not on six. The CPU work of
  a big join is serialised; the lag line's "start to done" per class shows it.
- A member that waits in `page_list` (up to 1.5 s) or in scattered-write retries holds the members
  after it. No such waits were seen in runs 27, combined1, st-fill and st-base (`streamlag.md` §3).
- After a failed joined read every member is read again, singly.
- File identity is our file object: the same package opened twice is not joined.
- A store hit (store off in all runs) leaves its slice unused.
- The first member's `T` line carries the joined read's time. Its cycle count does not.

## 3. Built and checked

Commits: `ff722552f` merged reads and lag-line fields; `c783c423a` tests; `15c099bcf` the
log planner test and replay2 `-plan/-alone` with one pass; this notes commit.

Tests (`cargo_slot.py test -p victory-hle --features diagnostics -- dstorage`, run): 44 passed,
5 ignored (existing benches and the planner over a log). The same run with
`VICTORY_DSTORAGE_MERGE=1` passed all 44. New tests:
- Planner: adjacent and near ranges, a gap one byte too wide, files apart and queue order, left-out
  and empty requests, overlaps and repeats, the largest-read bound, a request over the end of a full
  join starting the next one whole, offsets near 2^64, and a 4,000-request random batch (every
  member inside its join, each once, ascending).
- Scheduler: a join started and finished together, statuses waiting for the whole join, the first
  failure reported in order, staging held once, the follower counted in capacity; merging off
  leaves every request alone.
- End to end: a batch of raw and zlib requests with merging forced on gives the expected bytes and
  S_OK, and at least five requests are served from joins. A joined read made to fail (test hook)
  falls back to single reads: the good members get their bytes, the one past the end gets
  END_OF_FILE, and a request with no destination gets E_INVALIDARG as before.
- The check's comparison: same, different, and past the end.

`cargo check -p victory-hle --tests` without diagnostics and clippy: see the report (run after
the replay).

## 4. Lag line (`VICTORY_STREAM_LAG=1|2`) [code]

New fields:
- `file reads N (J joined X MB, S single Y MB; F joined failed), Z MB read for W MB asked`, and
  read ms joined/single p50/p95/max. Asked = the source bytes of file-sourced requests done that
  second; read = the file read commands' bytes.
- `merging in a of b submits, j joins of r requests`.
- `submit to done ms joined … alone …`: requests served from a joined read against the rest.

So in an A/B run, every second shows the phase (merging in all, none or some of its submits) and
both latency classes.

## 5. Replay (no title) [log: scratchpad `replay3/`]

`tools/streamlag/replay2` fed with the planner's own read commands: `plan` uses the default limits
and `alone` the same 744 batches and order with every request alone. Each batch was moved into the
phase's own ninth of its files (cold), 6 in flight, and read once (the wrap-round of section 10
removed).

| phase | reads | MB | first pass | reads over 100 ms | p95 per second |
|---|---|---|---|---|---|
| small (ref, 20 s) | 3,405-7,261/s | - | - | 43 in 20 s | 1.7-4.0 ms |
| alone | 49,432 | 1,622.9 | 6.77 s | 0 | 1.5-2.0 ms |
| plan | 26,189 | 1,678.3 | 5.57 s | 0 | 2.6-4.1 ms |
| alone | 49,432 | 1,622.9 | 6.28 s | 0 | 1.5-2.0 ms |
| plan | 26,189 | 1,678.3 | 5.36 s | 0 | 2.6-3.8 ms |
| merged (replay2's own, 30,985) | 30,985 | 1,702.9 | 5.44 s | 0 | 2.1-3.3 ms |
| small (ref, 20 s) | 5,587-9,057/s | - | - | 0 | 1.5-2.1 ms |

Read against section 10:
- The drive was good tonight. Section 10 read "as asked" in about 12.2 s (first pass, derived from
  its per-second reads) and merged in about 7.1 s. Tonight's single reads took 6.3-6.8 s.
- With no tail, joining saves about 16 % (mean 5.47 s against 6.53 s [derived]); that is the
  per-command cost alone. The slow-tail gain (section 10, 0.43 % → 0.13 % of reads over 100 ms) was
  not re-measured here.
- Section 10's batching was approximate. `replay2` groups by (queue, submit millisecond), and the
  log's times are rounded per request (`stream_log::request` computes `now - elapsed_ms`), so
  batches split and rejoin by key: 1,260 there against 744 by consecutive queue numbers
  [derived]. Its 30,985 merged reads compare with 26,189 for the exact batches.

## 6. Second step, the unpacked store in film order (design only; nothing built)

Existing [code, `dstorage_store.rs`]:
- Pieces are keyed by path, size, time, offset, sizes and codec, and appended to 256 MiB `.seg`
  files with `.idx` entries.
- A hit is one `seek_read` of the piece into the destination, checked against its hash. Misses go
  to `wanted.txt` in miss order (film order).
- `condition` sorts the keys by file and offset (line 503) and stores them in that order, so a
  segment holds file neighbours, not film neighbours.

Folders [read-only check, 2026-11-28 19:3x]:
- The runs st-check, st-ab, st-read and st-read3 used `bench\storage-exe\store`; st-fill used
  `bench\storage-exe\store-fill` [log: their summary.txt].
- `bench\storage-exe` now holds only `victory.exe` and `victory.pdb` (2026-11-27 14:49). No
  `wanted.txt` or `.seg` file is within three levels of `bench\` or `cache\`.
- So the previous agent's statement is true: the stores are gone and a new one starts empty.
- Free space on C: 238 GB.

To build (later):
1. Condition in `wanted.txt` order, deduplicated at first sight, so a segment is a stretch of film.
   Keep an "order" file: per segment, the first and last miss index.
2. At a hit, read ahead along the segment: from the piece's offset, up to N MiB sequential (1-4
   MiB a command, at most six in flight together with the workers), into a per-segment window
   held in memory (bounded, for example 64 MiB). Later hits in the window are copies.
3. Keep the store's per-piece hash check.
4. A piece missing from the store goes the merged-read way.
5. Filling during a run stays off (st-fill's multi-second waits, cause not found).

What it adds over merged reads:
- Reads follow the film, not one batch. One sequential command serves many batches ahead, so a cut's
  set arrives in 1-4 MiB commands and the title's batch waits meet a window already in memory.
- The decode goes too: about 300 ms of processor a second in the heavy stretch (plan.md G4).
- Merged reads only join within a batch: 26,189 commands for 25 s of film. The store could serve
  the same stretch in roughly 1.7 GB / 1 MiB ≈ 1,700 commands [derived, if read in film order; the
  unpacked bytes are larger: 20.2 GB a run against 5.2 GB needed once (G4), so per film second the
  store moves more bytes].

Cost:
- About 20 GB written per conditioning of one cutscene run (19.6-20.4 GB measured on 2026-11-27),
  under a 32 GB cap. It must be redone when the cap evicts or the order changes.
- Those writes fall on the one drive that also has the slow tail. Section 10 suggests (assumed)
  that heavy writes before a run may put it into its bad state. So conditioning must finish well
  before a run, and the first runs after it must be read with the drive's state in mind.
- Disk space: 32 GB.

First measurement:
1. With replay2 and no title, condition a store in film order from a fresh `wanted.txt` (needs one
   cutscene run with the store on and filling off, to get the miss list), and in file order as
   today.
2. Replay the same stretch's hits from each, cold, with read-ahead along segments.
3. Then a 20 GB write followed by the small reference phase every few minutes, to see whether and
   how long heavy writes put the drive into its bad state.

## 6a. Does a heavy write bring the slow tail? (2026-11-28 20:01:00-20:36:55, one `--all` entry, no title)

`tools/streamlag/writetail` (`b61a658a4`), results in
`mergedreads-data/writetail-20261128-200100/` [log]. The test:
- A 60 s reference phase: cold small random reads of st-base's sizes, six in flight.
- Then 21.47 GB written as the store's conditioning writes them.
- Then the reference phase again at 0, 2, 5, 10, 20 and 30 minutes after the last write call.
- Each phase reads its own band (3.1 % of every package, in the last 22 % of each file).

Context: combined run 3 had ended at 19:54:43, and nothing else ran (process lists at every phase:
only the queue's python). Free space was 253.1 GB before (df, 20:01:15; the tool's own "0.0" was a
bug, now fixed) and 254.1 GB after (df, 20:37); the scratch folder was deleted.

The phase summaries printed by this run are not valid. At the drive's good speed the six readers
read a 2.4 GB band of levels.rpf so fast that within 5-10 s most reads came from the file cache
(the before phase: 95 % under 50 us). Only seconds with under 10 % cache hits ("cold seconds")
measure the drive. The tool now summarises only those.

The write [log, write rows]:
- First 8.3 GB in 5 s: disk write about 1.8 GB/s.
- From 12.8 GB (our buffered count): one write call waited 30.0 s. After that the disk wrote at
  38-70 MB/s with 54-122 ms a write, until the end at 229.9 s.
- So the drive's fast write region is about 10-13 GB [derived]; past it, about 50 MB/s.

Cold seconds by phase (reads a second, read p95):

| phase | cold seconds | of them with p95 over 100 ms | reads/s and p95 in cold seconds |
|---|---|---|---|
| before | first 1-3 | 0 | 4,241-6,213/s, p95 2.0-3.6 ms, nothing over 100 ms |
| +0 min | 57 | 55 | 6-665/s, p95 142-1,170 ms; worst 1,171 ms |
| +2 min | 51 | 51 | 112-215/s, p95 145-190 ms |
| +5 min | 59 | 58 | 6-535/s, p95 147-684 ms |
| +10 min | 12 | 9 | first 4 s 18-38/s at p95 430-600 ms, then 2,546-30,000/s good |
| +20 min | 2 | 0 | 1,801-6,648/s, p95 2-7 ms (as before) |
| +30 min | 12 | 9 | first 9 s 17-47/s at p95 285-670 ms, then 1,184-8,957/s good |

Idle seconds between phases (only the system's own reads), read time per minute after the write:
- Minutes 1-11: 6-39 of every ~55 s over 50 ms, worst 168-866 ms.
- Minutes 12-19: none over 50 ms, worst 1-36 ms.
- Minutes 21-29: 6-24 a minute over 50 ms, worst 130-7,325 ms (minute 25).
- In minutes 16-19 something other than this tool wrote 5.7-8.3 MB/s on average (peaks 38-50 MB/s,
  about 1.7 GB in all [derived]). Writer not identified: no build or title could run, and the
  process lists show nothing new.

Reading:
- The 20 GB write brings the slow tail at once, with the title's signature: reads stuck near 145-150
  ms and runs of 300-750 ms. Before the write, nothing was over 100 ms.
- It lasted about 11-12 minutes with the drive left idle.
- It came back from minute 21 to past minute 30, after only about 1.7 GB written by someone else in
  minutes 16-19, possibly the drive's own background work instead (one occurrence, cause not shown).
- Episodes come and go within a phase (10 s bad, 30 s good), so a single 60 s sample can catch
  either.

## 6b. Revision after combined run 4 (2026-11-28 night)

Run 4 (`fast/combined` re_notes/combined.md §8): identity held (0 differences, 0 failed joined reads).
Joined requests' submit-to-done was 3.6/24.6 ms (p50/p95) against 2.0/20.5 ms for single requests.
The integrator read that as the serial decode of a join's requests on one worker.

What changed [code]:
- A join's first start is its read only (`merge::read_span`, a buffer of its own shared by an
  `Arc`). Its requests then go back to the scheduler (`Lanes::joined_read` → `lane.ready`) and any
  worker decodes them as single requests. `start` takes ready requests before any new read.
- The buffer's staging stays held until the last of them has finished (`Lanes::joins`), so the
  32 MiB limit still bounds joins in flight.
- The fan-out is bounded by the workers (six), as for any request.
- A request in a page-list wait or in scattered-write retries now holds only its own worker. The
  rest of its join goes on, and the status entry waits for it as it waits for any earlier request
  (unchanged `Lane::flush`). A failed joined read leaves every request of it to read alone, now in
  parallel.
- `VICTORY_DSTORAGE_MERGE_SERIAL=1` keeps the old serial decode for comparison.
- Check line: also at least every 10 s while comparisons come.
- Test forcing is a thread-local guard (`merge::Forced`), so it is scoped to the test thread that
  submits.
- Merged `fast/combined` at `9e2a8fcff` (`0ba50d433`): it brought only the integrator's `-refonly`
  probe for `writetail`; no streaming code changed.

New measure without the title [log]: `dstorage.rs` `replay_a_streaming_log` (release build, one
`--all` entry each).
- It replays st-base's requests through our real queues and workers: real files, offsets and
  codecs, decoded into our own memory, with page destinations made plain buffers.
- One thread per title queue submits its batches at their logged times and waits for each.
- It times all requests, joined against single, and whole batches (submit to status done, polled
  at 1 ms as the title does).
- Data: `mergedreads-data/replay-queues-*`.

1. Six different windows (21:26): serial joined 1.8/28.7 against single 0.8/12.3, the run-4 gap
   reproduced. Spread joined 0.6-0.8/12.3 against single 0.1-0.4/7.2-163.8. Windows differ in
   content, so this is not a comparison.
2. One window (world 150-170 s, 38,695 requests, 555 batches) under each mode (21:31 and 22:01, two
   repeats):

| mode | all requests p50/p95/p99 ms | batches p50/p95/p99 ms | joined p50/p95 | others p50/p95 |
|---|---|---|---|---|
| off (5 passes) | 1.0-1.3 / 20.5-24.6 / 57-82 | 1.5 / 16.4-20.5 / 82-131 | - | 1.0-1.3 / 20.5-24.6 |
| serial (4) | 1.0-1.3 / 20.5-24.6 / 57-66 | 1.5 / 16.4-20.5 / 82-115 | 1.3 / 24.6-28.7 | 0.6-0.8 / 10.2-14.3 |
| spread (4) | 1.0-1.3 / 20.5-24.6 / 66 | 1.5 / 16.4-20.5 / 82-98 | 1.3-1.5 / 24.6-28.7 | 0.6-0.8 / 12.3-14.3 |

3. Mode mark (22:50) plans the joins but reads nothing for them, so every request reads alone and
   the would-be-joined ones are counted apart. Those requests read singly take 1.5/28.7-32.8 against
   0.6-0.9/12.3-14.3 for the others, the same gap as when joined.
   - Spread: one pass 1.5-1.8/28.7-65.5, batches p95 32.8, one late batch (a disturbance, not
     repeated: the second spread pass was 1.3/24.6, batches 1.5/20.5/98.3).
   - Off: 1.3/24.6, batches 1.5/20.5.

Reading:
- The joined-against-single gap is the population: the requests that join are those of large
  batches of neighbouring ranges, which queue behind each other. Reading them singly shows the same
  gap, so it is not a cost of joining. Run 4's comparison of the two classes cannot judge merging.
- What the title waits for, all requests and whole batches, is the same off, serial and spread on
  this window. That holds in the drive's good state with 90-97 % of reads answered by the file cache
  (real offsets of data today's runs had read); the reads were not drive-bound here.
- The replay shows merging costs nothing in the good state, with either decode form; it cannot show
  the gain under the slow state.
- Judge future runs by all requests and batches in read-bound seconds, on against off, not by
  joined against single.

## 7. Concerns about the existing code

See the report of this date; the same list.
