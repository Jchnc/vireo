package main

import "testing"

func TestArea(t *testing.T) {
	square := Shape{Name: "square", Corners: []Point{{0, 0}, {2, 0}, {2, 2}, {0, 2}}}
	got := Area(square)
	if got != 4 {
		t.Fatalf("area = %d", got)
	}
}

func TestOther(t *testing.T) {
	t.Log("other")
}
