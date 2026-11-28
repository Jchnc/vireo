package demo

data class Item(val name: String, val price: Int)

fun total(items: List<Item>): Int {
    var sum = 0
    for (item in items) {
        sum += item.price
    }
    return sum
}

fun main() {
    val items = listOf(Item("apple", 3), Item("pear", 5))
    val greet = { who: String -> "Hello, $who" }
    println(greet("Kotlin"))
    val result = total(items)
    println("total = $result")
}
