package demo

import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking

// The work runs on a thread of another dispatcher, so the coroutine that waits for it is not
// the next code that this thread runs: it goes on on the thread of `runBlocking`.
fun main() = runBlocking {
    val job = launch(Dispatchers.Default) {
        delay(10)
        val greeting = "hello"
        println("child says $greeting")
    }
    job.join()
    println("child is done")
}
