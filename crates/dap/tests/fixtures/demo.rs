use std::thread;

#[derive(Debug)]
struct Point {
    x: i32,
    y: i32,
}

struct Shape {
    name: String,
    corners: Vec<Point>,
}

fn area(shape: &Shape) -> i32 {
    let mut total = 0;
    for (i, corner) in shape.corners.iter().enumerate() {
        let next = &shape.corners[(i + 1) % shape.corners.len()];
        total += corner.x * next.y - next.x * corner.y;
    }
    total.abs() / 2
}

fn main() {
    println!("starting");
    let shape = Shape {
        name: String::from("square"),
        corners: vec![
            Point { x: 0, y: 0 },
            Point { x: 4, y: 0 },
            Point { x: 4, y: 4 },
            Point { x: 0, y: 4 },
        ],
    };
    let mut counter = 0;
    for round in 0..3 {
        counter += round;
        println!("round {round}");
    }
    let handle = thread::spawn(|| {
        let mut sum = 0;
        for n in 0..5 {
            sum += n;
        }
        sum
    });
    let worked = handle.join().unwrap();
    let a = area(&shape);
    eprintln!("an error line");
    println!("{} area {} counter {} worked {}", shape.name, a, counter, worked);
}
