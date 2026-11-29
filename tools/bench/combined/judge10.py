"""Run 10's verdict on one step from its run.log (streamed, one pass), before the next step starts.
Conservative: a line it cannot find, or cannot read, ends the series.

    python -I judge10.py <run.log>

Prints what it read and a last line "verdict: <go|end|repeat> (<reasons>)". Exit 0 go on, 1 end the
series, 3 repeat the step after a warm (a pipeline made or dropped being made, run 9's rule: the
library line's since-the-start counts; checked only when the device was kept).

Read in the code of fast/combined10 (13fba0c9b):
- the stage C line (list/forms.rs `line`, once a second, with the census or "title lists per frame
  (VICTORY_HOST_LISTS)" without it): "lists replayed by list threads R, host lists at submission H,
  left out without a recording M (submissions left out whole since the start E), chosen but kept in
  the stream S; textures of host lists decided at submission T (copied C, held K), at the bind B".
  M and S are per frame over the second, E since the start. The series ends if any M or S line is
  above 0, if the last E is above 0, or if an error line "a submitted list is left out" or "a
  submission is left out whole" appears (they say the same, and catch a second rounded to 0.00);
- the oracle (list/oracle.rs `line`, every fifth second, since the start): "lists compared ... ;
  not compared: ...; differences by kind: <kind n, ...>|none", and a warning "host lists oracle: a
  new kind of difference, <kind>: <first instance>" for each kind's first instance. After
  fast/hostlists1 each side's own work is counted apart ("our own work unlike ... by kind"), so
  every kind in "differences by kind" is a difference of the title's calls (hostlists1.md 6). One
  exception the brief names: "Set(Graphics|Compute)Root32BitConstants argument N has another value"
  where N is a made table's word (the title rewrote the table between its call and the stream's
  run). Such a word carries the 64-bit digest of the table's records (draw.rs `table_meaning`,
  oracle.rs `WordAs`), where every other root-constant word is a 32-bit value: a kind is taken as a
  made table's word only if its first instance names two values above 0xffffffff (derived). It is
  counted and its first instance printed; it does not end the series (the picture decides). Every
  other kind, "(other kinds)", or no oracle line at all ends it;
- host lists at all: the median of "host lists at submission" over the film's stage C lines must
  be above 0 (a selection the parser refused would otherwise read as a clean step);
- device loss: an error "device-removed data", or any line naming a removed or lost device;
- pipelines: "host pipeline library counts since the start made=M ... dropped_being_made=D" (last
  line), and frame lines after the world with "(N being made)" or "dropped N without a host
  pipeline" above 0 (printed, as run 9's rule is the since-the-start count; draws dropped without
  a host pipeline are reported apart: run 8's film had 47 such lines and was judged)."""
import re
import sys

def median(v):
    v = sorted(v)
    return v[len(v) // 2] if v else None


ESC = re.compile(r"\x1b\[[0-9;]*m")
STAMP = re.compile(r"^(\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d\.\d+)Z")
STAGE = re.compile(
    r"lists replayed by list threads ([\d.]+), host lists at submission ([\d.]+), left out without a recording ([\d.]+) "
    r"\(submissions left out whole since the start (\d+)\), chosen but kept in the stream ([\d.]+); textures of host lists "
    r"decided at submission ([\d.]+) \(copied ([\d.]+), held ([\d.]+)\), at the bind ([\d.]+)"
)
ORACLE = "host lists oracle since the start (VICTORY_HOST_LISTS_ORACLE): lists compared"
MAPPED = "host lists oracle since the start, what was mapped"
NEWKIND = "host lists oracle: a new kind of difference, "
LOST = re.compile(r"device-removed data|device (was |is )?(removed|lost)|DEVICE_REMOVED|DEVICE_HUNG|DEVICE_RESET|0x887a000[5-7]", re.I)
LEVEL = re.compile(r"Z\s+(ERROR|WARN) ")
LIBRARY = re.compile(r"host pipeline library counts since the start made=(\d+).*?dropped_being_made=(\d+)")
FRAME = re.compile(r"[\d.]+ fps, [\d.]+ ms/frame .*?, (\d+) draws/frame, dropped (\d+) without a host pipeline \((\d+) being made\)")
WORLD = "port conditions: the world began"
TABLE_KIND = re.compile(r"Set(Graphics|Compute)Root32BitConstants argument (\d+) has another value$")
VALUES = re.compile(r"host list (0x[0-9a-f]+), stream (0x[0-9a-f]+);")

stage_lines, stage_bad, last_empty = 0, [], None
host_per_frame, replayed_per_frame, late = [], [], []
left_out_errors, whole_errors = 0, 0
oracle_line, mapped_line, new_kinds = None, None, []
lost = []
library = None
world = False
made_in_film = []
dropped_in_film = []
census_last = None
census_lines = [0]
unknown = []
UNKNOWN = re.compile(r"none known host (\d+)/([\d.]+) ms stream (\d+)/([\d.]+) ms")
with open(sys.argv[1], encoding="utf-8", errors="replace") as log:
    for raw in log:
        line = ESC.sub("", raw).rstrip("\n")
        if "a submitted list is left out" in line:
            left_out_errors += 1
        if "a submission is left out whole" in line:
            whole_errors += 1
        # (host.rs's warning "no device-removed data settings" is about crash tracing, not a loss;
        # the error "device-removed data" is written when the device was removed.)
        # (Only warnings and errors: the start line "crash tracing on (device-removed data)" is not a
        # loss. A panic ends the series too.)
        if (LEVEL.search(line) and LOST.search(line) and "no device-removed data settings" not in line) or "panicked at" in line:
            lost.append(line[:400])
        if WORLD in line:
            world = True
        if (m := STAGE.search(line)) is not None:
            stage_lines += 1
            r, h, miss, empty, stayed = float(m.group(1)), float(m.group(2)), float(m.group(3)), int(m.group(4)), float(m.group(5))
            if world:
                host_per_frame.append(h)
                replayed_per_frame.append(r)
                late.append(tuple(float(m.group(i)) for i in range(6, 10)))
            last_empty = empty
            if miss > 0 or stayed > 0:
                stage_bad.append(line[:300])
            if "list calls per frame (VICTORY_LIST_CENSUS):" in line and world:
                census_last = line
                census_lines[0] += 1
                # (Lists of no known pass: the census counts their calls and time, not the lists,
                # and names the pass only among the 12 costliest of the line.)
                if (u := UNKNOWN.search(line)) is not None:
                    unknown.append((int(u.group(1)), float(u.group(2)), int(u.group(3)), float(u.group(4))))
        if ORACLE in line:
            oracle_line = line
        elif MAPPED in line:
            mapped_line = line
        elif NEWKIND in line:
            new_kinds.append(line[line.index(NEWKIND) + len(NEWKIND):])
        if (m := LIBRARY.search(line)) is not None:
            library = (int(m.group(1)), int(m.group(2)))
        if world and (m := FRAME.search(line)) is not None:
            if int(m.group(3)) > 0:
                made_in_film.append(line[:200])
            if int(m.group(2)) > 0:
                dropped_in_film.append(int(m.group(2)))


ends, notes = [], []
print(f"device: {'LOST: ' + lost[0] if lost else 'kept (no removal line)'}" + (f" ({len(lost)} lines)" if lost else ""))
if lost:
    ends.append("the device was lost")
print(f"library: made, dropped being made since the start {library}; frame lines in the film with pipelines being made {len(made_in_film)}" + (f", the first: {made_in_film[0]}" if made_in_film else ""))
print(f"frame lines in the film with draws dropped without a host pipeline: {len(dropped_in_film)} (draws a frame in them: median {median(dropped_in_film)}, most {max(dropped_in_film, default=0)}; reported, not judged: run 8 had 47 such lines)")
print(f"stage C lines {stage_lines}; in the film: host lists at submission median {median(host_per_frame)}, lists replayed median {median(replayed_per_frame)}")
if late:
    print("textures of host lists, medians in the film: decided at submission {}, copied {}, held {}, at the bind {}".format(*(median([x[i] for x in late]) for i in range(4))))
print(f"stage C: lines with 'left out without a recording' or 'chosen but kept in the stream' above 0: {len(stage_bad)}" + (f", the first: {stage_bad[0]}" if stage_bad else ""))
print(f"stage C: submissions left out whole since the start (last line) {last_empty}; error lines: a list left out {left_out_errors}, a submission left out whole {whole_errors}")
if stage_lines == 0:
    ends.append("no stage C line")
elif not median(host_per_frame):
    # (A selection the parser refused, or lists never picked, would read as a clean step.)
    ends.append(f"no host lists in the film (median {median(host_per_frame)})")
if stage_bad:
    ends.append(f"{len(stage_bad)} stage C lines with lists left out or kept in the stream")
if last_empty:
    ends.append(f"{last_empty} submissions left out whole")
if left_out_errors or whole_errors:
    ends.append(f"error lines: {left_out_errors} lists left out, {whole_errors} submissions left out whole")
if oracle_line is None:
    ends.append("no oracle line")
    print("oracle: no line")
else:
    body = oracle_line[oracle_line.index(ORACLE):]
    print(f"oracle (last): {body[:1500]}")
    if mapped_line:
        print(f"oracle mapped (last): {mapped_line[mapped_line.index(MAPPED):][:1500]}")
    kinds_text = body.split("differences by kind: ", 1)[1] if "differences by kind: " in body else None
    if kinds_text is None:
        ends.append("the oracle line has no kinds")
    elif kinds_text.strip() != "none":
        for piece in kinds_text.split(", "):
            kind, _, n = piece.rpartition(" ")
            first = next((k for k in new_kinds if k.startswith(kind + ": ")), None)
            table = False
            if (m := TABLE_KIND.search(kind.split(": ", 1)[-1])) is not None and first:
                if (v := VALUES.search(first)) is not None:
                    table = int(v.group(1), 16) > 0xFFFFFFFF and int(v.group(2), 16) > 0xFFFFFFFF
            label = "a made table's word (counted; the picture decides)" if table else "ENDS THE SERIES"
            print(f"oracle kind: {kind} {n}: {label}; first instance: {first[:600] if first else 'not found'}")
            if table:
                notes.append(f"made table rewritten: {kind} {n}")
            else:
                ends.append(f"oracle kind '{kind}' {n}")
if census_lines[0]:
    if unknown:
        print("lists of no known pass, census medians a frame over the {} of {} film seconds that name them: host {} calls {} ms, stream {} calls {} ms (their number of lists is not counted)".format(
            len(unknown), census_lines[0], *(median([x[i] for x in unknown]) for i in range(4))))
    else:
        print(f"lists of no known pass: not among the census's 12 costliest passes in any of {census_lines[0]} film seconds")
if census_last:
    print(f"census (last line in the film): {census_last[census_last.index('list calls per frame'):][:2500]}")
if ends:
    print("verdict: end (" + "; ".join(ends) + ")")
    sys.exit(1)
if library is None:
    print("verdict: end (no library line: whether a pipeline was made is unknown)")
    sys.exit(1)
if sum(library) > 0:
    print(f"verdict: repeat (pipelines made or dropped being made since the start: {library})" + (f"; also {'; '.join(notes)}" if notes else ""))
    sys.exit(3)
print("verdict: go" + (f" ({'; '.join(notes)})" if notes else ""))
sys.exit(0)
