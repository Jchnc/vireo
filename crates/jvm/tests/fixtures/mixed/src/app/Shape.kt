package app

class Shape(private val side: Int) {
    fun area(): Int {
        val squared = side * side
        return squared
    }

    fun label(): String = "square"
}
