import sys
p = sys.argv[1]
s = open(p, encoding="utf-8").read()
old = r'start (?:=\s*)?(0x[0-9a-f]+)'
assert s.count(old) == 1
s = s.replace(old, r'start\s*=?\s*(0x[0-9a-f]+)')
open(p, "w", encoding="utf-8", newline="\n").write(s)
print("ok")
