package util

class Calc(private val factor: Int) {
    fun scale(value: Int): Int {
        val scaled = value * factor
        return scaled
    }
}
