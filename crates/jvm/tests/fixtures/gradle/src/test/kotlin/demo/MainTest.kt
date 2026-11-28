package demo

import kotlin.test.Test
import kotlin.test.assertEquals

class MainTest {
    @Test
    fun doublesTheValues() {
        val input = listOf(1, 2, 3)
        val result = double(input)
        assertEquals(listOf(2, 4, 6), result)
    }
}
