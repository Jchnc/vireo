package demo

import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.async
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withContext

// The work is handed to another dispatcher and is done in no time, so the coroutine can be
// started again on another thread before the thread that suspended it has left the function.
suspend fun hop(n: Int): Int {
    val doubled = withContext(Dispatchers.IO) { n * 2 }
    return doubled
}

suspend fun work(id: Int): Int {
    val first = hop(id)
    val second = hop(id + 10)
    return first + second
}

fun main() = runBlocking {
    val one = async(Dispatchers.Default) { work(1) }
    val two = async(Dispatchers.Default) { work(2) }
    println("total = ${one.await() + two.await()}")
}
