package demo

import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking

fun main() = runBlocking {
    val job = launch {
        delay(10)
        val greeting = "hello"
        println("child says $greeting")
    }
    job.join()
    println("child is done")
}
