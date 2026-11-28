package demo;

import static org.junit.jupiter.api.Assertions.assertEquals;

import com.google.common.collect.ImmutableList;
import org.junit.jupiter.api.Test;

class AppTest {
    @Test
    void sumsTheValues() {
        int expected = 12;
        int actual = App.sum(ImmutableList.of(2, 4, 6));
        assertEquals(expected, actual);
    }
}
