package main

import "fmt"

// Point is a corner of a shape.
type Point struct {
	X, Y int
}

// Shape is a polygon.
type Shape struct {
	Name    string
	Corners []Point
}

// Area is the area of the shape, by the shoelace formula.
func Area(shape Shape) int {
	total := 0
	for i, corner := range shape.Corners {
		next := shape.Corners[(i+1)%len(shape.Corners)]
		total += corner.X*next.Y - next.X*corner.Y
	}
	if total < 0 {
		total = -total
	}
	return total / 2
}

func main() {
	fmt.Println("starting")
	shape := Shape{Name: "square", Corners: []Point{{0, 0}, {4, 0}, {4, 4}, {0, 4}}}
	counter := 0
	for round := 0; round < 3; round++ {
		counter += round
		fmt.Println("round", round)
	}
	area := Area(shape)
	fmt.Println(shape.Name, "area", area, "counter", counter)
}
