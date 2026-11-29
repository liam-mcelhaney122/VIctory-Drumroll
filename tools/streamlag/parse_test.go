package main

import "testing"

func TestParseR(t *testing.T) {
	r, err := ParseR("R\t16\t4\t1e9f2cb71e0\t274264320\t18365\t65536\t1\t100\t110\t120\t150\t0")
	if err != nil {
		t.Fatal(err)
	}
	if r.Lane != 16 || r.Seq != 4 || r.Offset != 274264320 || r.Src != 18365 || r.Dst != 65536 || r.Options != 1 {
		t.Fatalf("fields: %+v", r)
	}
	if r.Enq != 100 || r.Sub != 110 || r.Start != 120 || r.Done != 150 || r.Failed {
		t.Fatalf("times: %+v", r)
	}
	r, err = ParseR("R\t1\t2\tff\t0\t1\t1\t200000\t1\t2\t3\t4\t8007000d")
	if err != nil || !r.Failed || r.Options != 0x200000 {
		t.Fatalf("failure and hex options: %+v %v", r, err)
	}
	if _, err := ParseR("R\t1\t2"); err == nil {
		t.Fatal("a short line must fail")
	}
}

func TestParseMP(t *testing.T) {
	m, err := ParseM("M\t1795798583404\t2\t70352\t93\t61\t7\t0\t0\t0\t0\t6721\t30\t6721\t21\t1\t17\t0\t0\t0")
	if err != nil || m.Calls != 2 || m.Pages != 70352 || m.Ms != 93 || m.LongestMs != 61 || m.WaitedMs != 7 {
		t.Fatalf("%+v %v", m, err)
	}
	p, err := ParseP("P\t1e9edf44d80\t1795798582889\t1795798582891")
	if err != nil || p.Seen-p.Written != 2 {
		t.Fatalf("%+v %v", p, err)
	}
}

func TestParseFrame(t *testing.T) {
	line := "\x1b[2m2026-11-27T20:19:56.849937Z\x1b[0m \x1b[32m INFO\x1b[0m victory_gpu::host: 30.0 fps, 33.3 ms/frame (0.2 preparing), 916 draws/frame, dropped 0"
	f, ok := ParseFrame(line)
	if !ok || f.Draws != 916 || f.At != 1795810796849 {
		t.Fatalf("%+v %v", f, ok)
	}
	if _, ok := ParseFrame("no frame here"); ok {
		t.Fatal("not a frame line")
	}
	if WorldZero([]Frame{{1, 10}, {2, 499}, {3, 500}, {4, 900}}) != 3 {
		t.Fatal("world zero is the first frame of 500 draws")
	}
}

func TestQuantiles(t *testing.T) {
	xs := []float64{5, 1, 4, 2, 3, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20}
	a, b, c := Quantiles(xs)
	if a != 10 || b != 19 || c != 20 {
		t.Fatalf("%v %v %v", a, b, c)
	}
}

func TestOutstanding(t *testing.T) {
	reqs := []Request{{Sub: 0, Done: 10}, {Sub: 5, Done: 20}, {Sub: 15, Done: 16}}
	got := Outstanding(reqs, []int64{-1, 0, 9, 10, 15, 16, 25})
	want := []int{0, 1, 2, 1, 2, 1, 0}
	for k := range want {
		if got[k] != want[k] {
			t.Fatalf("at %d: %v want %v", k, got, want)
		}
	}
}

func TestParseT(t *testing.T) {
	st, err := ParseT("T	16	4	0	0	545100	1409940	426700	82300	0	87900	104700	0")
	if err != nil || st.Lane != 16 || st.Seq != 4 || st.WallNs != 545100 || st.Cycles != 1409940 || st.Read != 426700 || st.Inflate != 82300 || st.Dest != 104700 {
		t.Fatalf("%+v %v", st, err)
	}
}
