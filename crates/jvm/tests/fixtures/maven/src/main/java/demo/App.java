package demo;

import com.google.common.collect.ImmutableList;

public class App {
    static int sum(ImmutableList<Integer> values) {
        int total = 0;
        for (int value : values) {
            total += value;
        }
        return total;
    }

    public static void main(String[] args) {
        ImmutableList<Integer> values = ImmutableList.of(2, 4, 6);
        int result = sum(values);
        System.out.println("sum = " + result);
    }
}
