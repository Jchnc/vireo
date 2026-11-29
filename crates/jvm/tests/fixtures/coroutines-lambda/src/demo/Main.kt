package demo

import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withContext

suspend fun load(id: Int): String {
    val text = withContext(Dispatchers.IO) {
        delay(20)
        val raw = "item-$id"
        raw.uppercase()
    }
    return text
}

fun main() = runBlocking {
    val loaded = load(1)
    println("loaded = $loaded")
}
