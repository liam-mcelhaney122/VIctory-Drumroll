# Streamed content arrives late (streamlag), 2026-11-28

Branch `fast/streamlag` off `fast/combined` (b5a90a352). Marks: **[code]** read in the
code of this branch, **[log]** measured in the named run's log, **[derived]** computed
from such data (how is said), **[assumed]**.

## 1. Result in short

In the two faulty runs that carry per-request or per-second streaming data, the
missing content coincides with **file reads of the title's packages taking about
145-150 ms each** (and up to 0.76 s), with every DirectStorage worker blocked in such a
read and off the processor. Our layer has at most as many reads in flight as it has workers
(six), so it then serves 13 to 945 requests a second against the 2,000-3,700 the title
asks for at a cut. The title waits for each batch before its next one, and the shot is
drawn without what those batches were to bring. Why the reads become that slow is
**not shown**: our own writes (st-fill was filling the unpacked store at the time; not shown to be the cause), page-file
traffic from the 12 GB working-set ceiling, other programs' writes to the one drive, or
the drive itself are all still open; the lag line built here separates them in one run.

- st-fill (fault) [log via `tools/streamlag`]: world 165-185 s, submit to done p50
  4.1-5.1 s, p95 7.1-12.1 s, worst 14.3 s; 499-1,735 requests per 5 s (whole runs:
  9,500-14,000 at 155-170 s); workers' wall 28.6-29.8 s per 5 s (six workers: all of it),
  28.1-28.9 s of it reading; cycles over wall 0.03-0.07 against mostly 1.3-3.3 in st-base
  (0.6-0.9 in its few read-heavier rows)
  (cycles per ns of the thread cycle counter: the workers were waiting, not running).
- combined2 (fault, finished 2026-11-28 17:07) [log, `VICTORY_DSTORAGE_LINE=1`]: world
  156-177 s, `reading_workers` 4.5-6.4 of 6, longest request 147-763 ms, 13-945 requests a
  second, up to 2,934 waiting; frame lines 411-1,132 draws (whole runs 3,700-4,300).
  From 178 s the reads come back (2,000-3,700 requests a second) and the backlog clears.
- The same read-bound state makes loading slow [derived from the seven st runs]: the
  three runs with 69-85 s from the press to the world spent 105-135 s of worker time
  reading before world second 0; the four with 49-56 s spent 9-60 s.

## 2. The streaming path (map)

| Stage | Thread | What bounds it |
|---|---|---|
| Title enqueues requests (`enqueue_request`, queue slot 0x18) | the title's streaming threads | our scheduler mutex per request; blocks while the lane is full |
| Title maps the batch's pages (`XMemMapPhysicalPages[Scatter]`, image +0xe88f0 → +0xf2c470 per the comment at dstorage.rs `half_submits`) | the title's thread (6352 in run 27's timeline) | the process address-space lock; `VICTORY_MAP_THREADS=1` in all installed runs: the caller alone |
| Title submits (`submit`, slot 0x30) | the title's thread | our scheduler mutex |
| Our scheduler starts the next read | `dstorage 0..5` (`VICTORY_DSTORAGE_WORKERS=6`), normal priority in an above-normal process | weighted round robin; staging limit 32 MiB (title's ask); **one blocking read per worker** |
| Read source from the package file | the worker | buffered `seek_read` on a per-worker handle (`VICTORY_DSTORAGE_IO` default `handles`); retries up to 8 times with sleeps (about 0.25 s) |
| Inflate (libdeflate) / BCPack unpack | the worker | CPU; scratch buffers per worker (1 MiB kept) |
| Write the destination | the worker | an address: in place, with the GPU side's guard opened (`kernel_writing`) and told (`kernel_will_write` / `title_memory_written`); physical pages: one view when consecutive, else a copy through scratch with retries up to about 1.5 s; page list re-read up to 1.5 s when not filled in |
| Status entry written | the worker, under the scheduler mutex | in queue order: after every earlier request of the queue |
| Title sees it | the title's thread polls `is_complete` (comment: a `Sleep(1)` loop) | status arrays of capacity 1 [log: 17 queues of capacity 4,159, each with one status array of capacity 1]: one batch in flight per queue |
| Usable by the card | our GPU side when the title next uses the memory | texture uploads (run 27: 3,210-12,296 textures waiting for upload [log, summary]) |

Which thread does what, priorities, queues, locks and copies are [code] unless marked;
the thread numbers are from run 27's timeline [log]. The unpacked store
(`VICTORY_UNPACKED_STORE`) sits in front of the decode: off in every installed run since
2026-11-27 [log: no such variable in the run summaries]. Per request copies: file → worker
scratch (compressed sources) → decode into the destination (in place) or into scratch and
then into the pages (scattered destinations) [code].

What the existing instruments are: `VICTORY_DSTORAGE_LOG` (a line per request, about 100 MB
a run, written through one mutex by every worker), `VICTORY_DSTORAGE_LINE=1` (a line a
second: requests, MB/s, busy and reading workers, longest request, waiting), the timeline
spans "streaming: a request", "the title's XMemMapPhysicalPages", "the title's DirectStorage
Submit" [code].

## 3. What the existing runs show

- `slow_loads` on the run lines counts **pipeline library** loads (`pipeline/library.rs`,
  `pipeline/make.rs`), not streamed data [code]. Runs with 300 or more of them: 5 of 14
  faulty, 21 of 144 whole [derived from the earlier agent's `inventory.tsv`, checked
  against its definition: suggestive of a busy drive, no more].
- No DirectStorage request failed, no read was retried, no page list was waited for, no
  commit was refused in runs 27, combined1, st-fill, st-base [log: warning census].
- Memory does not tell faulty from whole runs: commit left at 140-190 s median 2,117 MB
  (faulty) against 895 MB (whole); free memory 4,593 against 5,327 MB [derived from the
  earlier agent's `companions.tsv`]. combined2 held 22.5-23 GB private, about 11.7 GB
  resident (the 12,000 MB ceiling), 5.4-6.2 GB free through its loss [log].
- Capture does not raise the fault share: none 6 of 41 (15 %), dense 3 of 26, full 5 of
  100 [derived, `inventory.tsv`].
- Whole runs have read-bound stretches too, shorter: st-ab at 45, 50, 115 and 160 s and
  st-read at 0-15 s, single 5-s rows with submit-to-done p95 at most 2.2 s [log via
  `tools/streamlag`]. A fault needs a long one over a cut.
- Run 27's motel loss (frame lines of 809 and 1,234 draws at 100-110 s) fell in A/B
  phase 22 (102.6-112.6 s) with `VICTORY_HELPER_NORMAL` off, i.e. helpers at their raised
  priority [log]: the priority experiment does not explain it. Its only streaming sample
  near it (timeline at 104 s, 0.74 s long) shows short requests (longest 25 ms) [log]. Run
  27's loss is **not explained** by the read stall: no data cover it.
- Run 27's timeline at 114-122 s [log]: the workers idle for up to 2.16 s at a time,
  woken only by the title's submits; one frame of 4,342 ms in which the present waited
  2.96 s on the heap's views. When our render path stalls for seconds the title's thread
  that issues streaming waits too (6352's wait is ended by `title-main`) [log].
- System log [log, read-only]: two NVMe controller resets ("Reset to device,
  \Device\RaidPort1, was issued") on 2026-11-27 at 07:17:32 and 07:17:44. The drive is a
  1 TB Fanxiang S501Q (NVMe), the only disk: game files, page file (18 GB, peak use 3.8
  GB), caches, captures, logs and builds share it. That model's controller and cache are
  [assumed] (budget drive), not looked up.

## 4. Frames

- combined2 `frames-combined2\full-4430-167s.png` against run 24's
  `cap24\frame-5359.png` (same film place, the couple's kiss): run 24 shows them at a bar
  counter with patrons and a potted palm; combined2 shows the same pose with **the whole bar
  set missing** (the open night landscape behind them), green glowing patches where the
  palm's leaves are, and both characters in the **previous shot's clothes** (white T-shirt
  and sunglasses, grey top). Content of the cut never streamed in.
- combined2 163 s and 174 s (credits cards) match run 24's card at frame 5295: the flat
  dark background there is the film's own.
- combined2 158 s (the beach) has palms and people; the black blots at the sun and around
  a figure are a rendering fault, not streaming.
- Not judged: coarse meshes and flat textures frame by frame (no whole-run reference with
  full frames every second; the 960x540 frames every 16 frames are too small to judge mip
  levels); how many frames a late texture stays flat.

## 5. Ranked explanations

1. **Reads of the packages stall; our layer keeps too few in flight** (likely; firm for
   st-fill and combined2, not shown for run 27). Predicts: in faulty stretches all workers
   reading, cycles/wall near 0, requests a second down to hundreds, submit-to-done in
   seconds; the drive's read latency high. For: both measured faulty runs; loading times.
   Against: none measured; run 27 not covered. Sub-causes of the stall, open:
   a. writes to the same drive by us (st-fill was filling a new unpacked store: every
      decoded piece offered to its writer, bytes written not logged; captures and logs
      otherwise) or by other programs (builds, copies);
   b. the working-set ceiling: every page the title streams in pushes another out, dirty
      ones to the page file on the same drive (combined2: faults 11,978 a frame at the cut
      against 2-5k [log]; hard faults not counted anywhere yet);
   c. the drive itself (resets on 11-27).
2. **The title's cut waits behind our render stalls** (possible, for other faults): run
   27's 4.3 s frame with idle workers. Predicts: requests a second near 0 and workers
   idle during the loss, long frames just before it.
3. **Late textures from our upload backlog** (likely for "full textures a few frames
   later", separate from missing sets): 3,210-12,296 textures waiting for upload in run 27
   [log]; `VICTORY_TEXTURE_NO_WAIT=1` shows a texture read during a remap a frame later by
   design [code]; `VICTORY_TEXTURE_SKIP_MIPS=1` leaves the largest level out of host
   copies of textures of 1,024 texels and more for the whole run [code: flat, not late].
4. **The title's own budget tuned to the console** (open): it runs as a Series S (7,776
   MB, `console.rs`) and asks for the same ranges again and again (st-census: 110,984
   ranges asked more than once, up to 102 times [log census]); on the console those
   repeats cost a hardware decode. Whole runs repeat as much, so this sets the load, not
   the faults.
5. **Our hooks or locks hold the streaming thread** (against): the title's mapping calls
   in st-fill's bad stretch took 53-288 ms a second with at most 5 ms waiting for the lock
   [log M lines]. The title's thread may sit in our `queue()` waiting for room in a full
   lane while its batches take seconds [code; not measured].
6. **Processor load outside the process** (against for the measured faults): the workers
   were off the processor waiting on reads, not runnable; the process runs above normal
   [code]. Run 27's census of 2.2-2.7 processors outside it is not explained here.

## 6. What was built

- `tools/streamlag` (Go): per stretch of world time from a streaming log and its run log:
  requests, bytes, submit-to-done / wait / run quantiles, enqueue-to-submit, status seen,
  outstanding, mapping cost, workers' time by step and cycles over wall. `go test` passes.
- `VICTORY_STREAM_LAG=1` (`dstorage_lag.rs`): a line a second, off by default (one cached
  check per call when off). `=2` adds the three processes that read and wrote the most.
  Requests outstanding at a scene cut: not built in the process (no cut is recognised
  there); the per-second outstanding count is read against cut times afterwards.
- `VICTORY_DSTORAGE_READ_AHEAD=<n>` (`dstorage_ahead.rs`): n threads read each submitted
  request's source range ahead, through handles of their own, into the file cache; in
  diagnostics builds `VICTORY_AB` naming it alternates it. Port reasoning: the console keeps
  the drive's queue full; ours keeps six.

## 7. Concerns about the existing code

See the report of 2026-11-28 (same list): synchronous reads bound the queue depth to the
worker count (`dstorage.rs` `work`/`read_into_now`); `Io::Overlapped` waits for each read
on the issuing worker, so it adds no depth; retries and page-list waits can hold a worker
1.5 s; the streaming log's single mutex and 100 MB of writes perturb what it measures; the
working-set ceiling shares the drive with the reads; `slow_loads` is a pipeline count.

## 8. Run streamlag-1 (20261128-181525, granted; combined2's set + lag line + read-ahead A/B)

Binary fd1c4c6ef staged in bench\bindholders-exe (kept: victory-sha-ad902f3fb1ac.exe), cache
bindholders-exe\cache-own. Library key 29052ceff9eaa572 (bh-l1) became 94e57b128fdccbc5: the key
is the translation key plus the driver (pipeline/known.rs `fingerprint`, shader_cache.rs `build`),
which holds VICTORY_ROOT_CONSTANTS (bh-l1 1, combined2's set 2); commit, profile and folder are
not in it [code]. Warm: 3,268 made in 1,004 s, stored in 1,471 s (bh-l1: 69 s); plan after: 0 to
make, 0 to store [log]. Drops "being made" at world 0-11 s (57, 18, 4), none from 16 s [log].

- Read-bound stretches [log, lag lines]: 27-44 s and 169-188 s (workers on a processor 1-15 %).
- In them the disks answered reads in 5-442 ms and writes in 9-439 ms while moving 2-35 MB/s
  read and 0.2-27 MB/s written, queue 1-55; pages written out 0 all run; hard-fault pages in
  229-6,430/s (57,270/s at 157 s with reads at 4.7 ms: hard faults are not the trigger).
- Most-written process every second of the stretch: victory.exe itself, 3.6-12.1 MB/s (capture);
  T3 Code under 2 MB/s; no build, no copy. Outcome: none of the four writers; the drive is slow
  at light load.
- Read-ahead (32 threads, A/B 10 s): read-bound seconds on 14 (331 requests/s, submit-to-done
  p95 2.5 s mean, disk read 139 ms) against off 16 (928/s, 0.76 s, 42 ms); other seconds on 101
  (1,029/s, 76 ms) against off 94 (955/s, 67 ms). No gain; in the stall it did not help and may
  have added load (the stall deepened in on-phases, also at 36-37 s when it queued nothing).
- Picture: the bar scene (frames 4135-4151, 164.6-166.3 s, before the stall) whole: counter,
  neon, patrons, palm, the bar clothes; kitchen inside the stall (4335, 4463) whole. Bar draws
  3,861 (158 s line) against run 24's 4,045.
- The 18:19:58 notes copy = world 194.6 s, outside the stretch; the census cannot see a process
  that lives under a second.

## 9. Drive replay without the title (2026-11-28 18:37-18:42, one --all queue entry)

`tools/streamlag/replay`: st-base's requests of world 150-175 s (49,432; source size p50 5,783 B,
p95 134,139 B) at random new offsets in their files (60 files, about 135 GB of packages), asked at
3,000 a second, six in flight, buffered reads through per-thread handles; reads under 50 us 4-10 %
(cold as intended). Writer as the capture: 64 B + 388,800 B appended unflushed per frame, a 0.5 MB
file every 16th frame. [log: scratchpad replay1/replay.tsv]

| phase (s) | reads done/s | MB/s | read p50 | read p95 | worst | disk read ms (mean) |
|---|---|---|---|---|---|---|
| alone (60) | 718 | 23.5 | 1.6 ms | 92 ms | 228 ms | 18.6 |
| writer 8.5 MB/s (60) | 1,026 | 33.9 | 1.8 ms | 72 ms | 337 ms | 17.6 |
| alone (60) | 1,209 | 39.7 | 1.3 ms | 96 ms | 329 ms | 17.9 |
| writer 25.2 MB/s (45) | 385 | 12.4 | 2.3 ms | 148 ms | 382 ms | 42.7 |
| alone (60) | 1,412 | 46.5 | 1.4 ms | 95 ms | 420 ms | 23.5 |

(Means of the per-second figures.) From the first second, reads alone: p95 144-178 ms, 170-946
reads a second against 3,000 asked; queue wait grows to 45 s by second 60. The drive serves
cold small random reads with a share of about 150 ms outliers by itself; a writer at the
capture's rate changes nothing, at three times it makes it worse. Disk queue 6-10.

## 10. Second drive replay (2026-11-28 18:55:47-19:05:16, one --all queue entry, no writes)

`tools/streamlag/replay2` (commit 801d6574a), closed loop (each thread reads back to back), 60 s a phase,
each phase in its own ninth of every file's offsets (phases never read the same bytes). Request sizes
and batches: st-base's world 150-175 s (49,432 requests, 1,260 batches = one queue's submit in one
millisecond). Every figure [log: scratchpad replay2/replay2.tsv]; "under 50 us" = answered by the
file cache. The process list again came out empty inside the queue entry (tasklist and PowerShell print
nothing there; fsutil does); the newest bench run had ended at 18:32:41 and the entry held every slot.
The orchestrator's elevated health read (NVMe admin commands 18:59:20-23) fell on the first seconds of
the 1 MB sequential phase (its seconds 1-8, 18:59:17-24, the slowest of that phase): left out below.

Drive counters (read by the orchestrator, owner-approved, 18:59): Fanxiang S501Q 1 TB, firmware
24B5A14J, Healthy, 47 C, wear 0 %; worst latencies it recorded: read 2,760 ms, write 5,772 ms, flush
2,000 ms. Fragments (fsutil queryextents, no administrator needed): levels.rpf 22,065 extents (76 GB,
about 3.5 MB each), audio.rpf 10,572, movies.rpf 3,505, navmeshes 2,726, packs 2,119, anim 2,039.

1. Depth (cold small random reads, buffered; means of the seconds):

| in flight | reads/s | MB/s | p50 | p95 | worst | over 100 ms | cache share | disk ms/read |
|---|---|---|---|---|---|---|---|---|
| 1 | 868 | 29 | 0.5 ms | 27 ms | 363 ms | 1.9 % | 39 % | 5.1 |
| 6 | 2,888 | 94 | 0.9 ms | 37 ms | 323 ms | 4.0 % | 18 % | 10.0 |
| 32 | 522 | 17 | 79 ms | 182 ms | 732 ms | 49.8 % | 5 % | 92.1 |

Slow reads come together, not one at a time: at 6 in flight up to 6 slow reads at once, one or more in
flight 58 % of the time; at 32, 98 %. Six is near the best; 32 is five times worse (so read-ahead at 32
in the title run could only hurt).

2. Size and order:
- Sequential 1 MB and 4 MB pieces (6 in flight, 64 MB runs from random starts): the disk delivered
  352-366 MB/s at 26-38 ms a command (disk counters), against 83 MB/s for small random reads; commands
  over 100 ms 0.7 % (4 MB) and 3.2 % (1 MB, with the health-read seconds). Later seconds of both phases
  were fed by the cache's read-ahead: per byte, sequential is about four times the throughput.
- The title's batches as asked (each batch moved cold, gaps kept) against the same batches merged
  (a batch's ranges of one file joined across gaps up to 64 KiB: 49,432 reads -> 30,985, 1,623 MB ->
  1,703 MB, 4.9 % more read): the whole stretch (25 s of film) read once in about 13 s as asked, 0.43 %
  of reads over 100 ms, against about 6-7 s merged, 0.13 % (per-second figures; after one pass both
  phases re-read their list from the cache, so only the first pass counts).
- So the tail is per command: fewer, longer commands meet it less often and carry more bytes each.

3. Path: unbuffered (FILE_FLAG_NO_BUFFERING, 4 KiB aligned), small random, 6 in flight: 3,702 reads/s,
p95 117 ms, 9.5 % over 100 ms, 32.5 ms a disk command, against 4.0 % buffered. The tail is the drive's
commands, not the buffered path's page-in; unbuffered reads are no cure (worse here).

4. Another file (frames-m1\dense.vfr, 1.88 GB, 278 extents): not judged; its 208 MB slice was answered
from the cache (94 % under 50 us) - the tool's slice was too small. The game files' fragmentation is
moderate (extents of several MB), not a cause for small random reads.

Between the two replays: the first (18:37, minutes after two title runs) found p95 of 145-178 ms in
nearly every second; the second (18:56) found 37 ms at the same depth. The drive's tail comes and goes
by state [derived]; what brings it is not shown (heavy writes before, by the first replay's timing:
assumed).

## 11. Brief for the fix (for a fresh agent; nothing of it is built)

Problem: the title's streamed sets come late or not at all when package reads stall. The drive (the
only one, all files on it) answers a share of small cold reads in 100-400 ms, more of them when it is in
a bad state, at any queue depth, buffered or not; deep queues make it far worse. Our DirectStorage layer
(crates/victory-hle/src/modules/dstorage.rs) reads each title request with one blocking read on one of
six workers (`work` -> `execute` -> `read_into_now`), so a few slow commands hold the batch the title
waits for (status entries are per batch; the title has one batch in flight per queue).

What helps, by the replays: fewer and longer commands at about six in flight. Two ways, in order of
cost:

A. Merged reads (no disk space, moderate code). When a batch is submitted (`Lanes::submit`), group its
   file-sourced requests by file, sort by offset, join neighbours whose gap is at most 64 KiB (measured:
   37 % fewer reads, 4.9 % more bytes, the stretch read in about half the time). Read each joined range
   once into a buffer (a worker's scratch, or a pool bounded by the 32 MiB staging limit already in
   `Lanes`), then decode each request from its slice. Keep: status entries written in queue order (the
   existing `Lane::flush` rule), failures per request, the destination writes as they are. Keep the
   depth at six; do not raise it (`VICTORY_DSTORAGE_READ_AHEAD` showed no gain and depth 32 is five times
   worse). Measure with `VICTORY_STREAM_LAG=1` (dstorage_lag.rs) and replay2's `title`/`merged` phases
   (fix their wrap-round first: stop after one pass).

B. The unpacked store laid out in film order (disk space, more code, the larger gain). Existing code:
   `dstorage_store.rs` (`VICTORY_UNPACKED_STORE=<folder>`): pieces keyed by file, size, time, offset,
   sizes and codec; appended to 256 MiB segment files with an index; a stored piece is read straight
   into the destination with one read; misses are written to `wanted.txt` in the order they are missed
   (that is film order); `victory condition --store <dir>` fills the store from `wanted.txt` ahead of a
   run, but sorts the keys by file and offset (dstorage_store.rs, `condition`, the `sort_by` near line
   503), so the store ends up in file order, not film order. Measured on 2026-11-27 (re_notes of
   fast/storage, plan.md G4): 20.4 GB for one cutscene run (the 32 GB default cap makes it a cache of
   what was played lately), conditioned in 68 s, storage threads' processor time halved; filling it
   during a run (st-fill) gave multi-second waits. Off in every installed run; its folders under
   bench\storage-exe are gone (clean-up, 2026-11-28). To build: condition in `wanted.txt` order so the
   film's pieces lie one after the other; at the title's submit, read ahead along the segment (a few MB
   sequential at most six in flight) instead of piece by piece; memory: the read-ahead window only.

Not to build: deeper queues, unbuffered reads, a back-off queue (the stall is per command at any depth).
Owner decisions outside this: `VICTORY_TEXTURE_SKIP_MIPS=1` and `VICTORY_WORKING_SET_MAX_MB=12000` in the
installed settings; the page file becomes a fixed 64 GB at the next restart (real paging is small:
page-outs 0 in streamlag-1, peak page-file use 3.8 GB).
