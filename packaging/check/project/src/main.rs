use std::collections::HashMap;

/// A small inventory, to give the editor something to color.
#[derive(Debug, Clone)]
struct Item {
    name: String,
    quantity: u32,
    price: f64,
}

fn total(items: &[Item]) -> f64 {
    items.iter().map(|item| f64::from(item.quantity) * item.price).sum()
}

fn main() {
    let items = vec![
        Item { name: "keyboard".to_owned(), quantity: 2, price: 49.5 },
        Item { name: "monitor".to_owned(), quantity: 1, price: 219.0 },
    ];
    let mut by_name: HashMap<&str, &Item> = HashMap::new();
    for item in &items {
        by_name.insert(&item.name, item);
    }
    println!("{} items, {:.2} in all", by_name.len(), total(&items));
}
