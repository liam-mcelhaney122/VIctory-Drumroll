import re
import sys
p = sys.argv[1]
s = open(p, encoding="utf-8").read()
# Both conflicts: keep the fast/ownbuffer side (the name owned_resource).
pat = re.compile(r"<<<<<<< HEAD\n(.*?)=======\n(.*?)>>>>>>> fast/ownbuffer\n", re.S)
s, n = pat.subn(lambda m: m.group(2), s)
assert n == 2, n
assert "held_by_units" not in s
open(p, "w", encoding="utf-8", newline="\n").write(s)
print("resolved", n)
