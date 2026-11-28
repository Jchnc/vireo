import java.util.ArrayList;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;

public class Demo {
    enum Color { RED, GREEN }

    static class Person {
        String name;
        int age;

        Person(String name, int age) {
            this.name = name;
            this.age = age;
        }

        @Override
        public String toString() {
            return name + " (" + age + ")";
        }
    }

    static int counter = 5;

    static int square(int n) {
        int result = n * n;
        return result;
    }

    public static void main(String[] args) {
        int total = 0;
        List<Integer> list = new ArrayList<>(List.of(1, 2, 3));
        Map<String, Integer> map = new LinkedHashMap<>();
        map.put("a", 1);
        map.put("b", 2);
        Person ann = new Person("Ann", 30);
        int[] numbers = {4, 5, 6};
        Color color = Color.GREEN;
        String text = "hello";
        for (int i = 0; i < 3; i++) {
            total += square(i);
            System.out.println("round " + i);
        }
        Runnable run = () -> System.out.println("lambda " + counter);
        run.run();
        System.out.println("total " + total + " " + list + map + ann + numbers.length + color + text);
        throw new IllegalStateException("boom");
    }
}
