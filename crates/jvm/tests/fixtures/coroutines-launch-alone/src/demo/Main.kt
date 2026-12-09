package demo

import kotlinx.coroutines.DelicateCoroutinesApi
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.GlobalScope
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

// Nothing of the program waits for the work: it ends the program on its own.
@OptIn(DelicateCoroutinesApi::class)
fun main() {
    GlobalScope.launch(Dispatchers.Default) {
        delay(10)
        val greeting = "hello"
        println("child says $greeting")
    }
    Thread.sleep(500)
    println("main is done")
}
