package demo

import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking

suspend fun fetch(n: Int): Int {
    delay(20)
    val doubled = n * 2
    return doubled
}

suspend fun work(): Int {
    val first = fetch(1)
    val second = fetch(2)
    return first + second
}

fun main() = runBlocking {
    val total = work()
    println("total = $total")
    launch {
        val extra = fetch(5)
        println("extra = $extra")
    }
    println("done")
}
