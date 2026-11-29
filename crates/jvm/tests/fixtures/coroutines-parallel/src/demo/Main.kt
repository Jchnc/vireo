package demo

import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.async
import kotlinx.coroutines.delay
import kotlinx.coroutines.runBlocking

// The first coroutine waits twice as long as the second, so the second is back in the same
// code, on a thread of its own, while the first is still suspended.
suspend fun fetch(id: Int, n: Int): Int {
    delay(200L / id)
    val doubled = n * 2
    return doubled
}

suspend fun work(id: Int): Int {
    val first = fetch(id, 1)
    val second = fetch(id, 2)
    return first + second
}

fun main() = runBlocking {
    val one = async(Dispatchers.Default) { work(1) }
    val two = async(Dispatchers.Default) { work(2) }
    println("total = ${one.await() + two.await()}")
}
