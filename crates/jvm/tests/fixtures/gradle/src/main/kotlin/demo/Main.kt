package demo

import com.google.common.collect.ImmutableList

fun double(values: List<Int>): List<Int> {
    val out = mutableListOf<Int>()
    for (value in values) {
        out.add(value * 2)
    }
    return out
}

fun main() {
    val values = ImmutableList.of(1, 2, 3)
    val doubled = double(values)
    println("doubled = $doubled")
}
