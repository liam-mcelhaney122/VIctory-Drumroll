"""The records' line of a redirect run (VICTORY_OWN_BUFFER_REDIRECT_RECORDS) added up by reading place:
reads a frame from the side store (mean of the side store's lines) and out of the mapping (mean of the
mapping's lines), and the records that differed from the side store, summed. Reads only.

    python records.py <run.log with the colour codes taken out>
"""
import re,sys,collections
side=collections.Counter(); mapping=collections.Counter(); diff=collections.Counter(); lines=[0,0]
tot=[0,0,0,0]
for l in open(sys.argv[1],encoding='utf-8',errors='replace'):
    if 'own buffer redirect records (VICTORY' not in l: continue
    on = 'now the side store is read' in l
    lines[on]+=1
    m=re.search(r'differed\): \[(.*?)\]; differing since the start: (\d+)',l)
    if not m: continue
    total=int(m.group(2))
    for part in m.group(1).split(', '):
        mm=re.match(r'(\S+) ([\d.]+)/([\d.]+)/(\d+)',part)
        if not mm: continue
        s=mm.group(1)
        side[s]+=float(mm.group(2)); mapping[s]+=float(mm.group(3)); diff[s]+=int(mm.group(4))
    m2=re.search(r'compared: (\d+) differed, (\d+) more agreed',l)
    tot[0]+=int(m2.group(1)); tot[1]+=int(m2.group(2))
print('lines: mapping phases',lines[0],'side phases',lines[1],'; differed',tot[0],'agreed at second look',tot[1],'; since the start',total)
print(f"{'site':22} {'side reads/frame (mean of side lines)':>38} {'mapping reads/frame':>20} {'differed (sum)':>15}")
for s in sorted(set(side)|set(mapping),key=lambda s:-(side[s]+mapping[s])):
    print(f"{s:22} {side[s]/max(lines[1],1):38.0f} {mapping[s]/max(lines[0],1):20.0f} {diff[s]:15d}")
