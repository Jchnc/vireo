package app

import util.Calc

fun main() {
    val calc = Calc(3)
    val values = listOf(1, 2, 3).map { calc.scale(it) }
    println("scaled = $values")
}
