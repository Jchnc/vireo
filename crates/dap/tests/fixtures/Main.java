public class Main {
    static int square(int n) {
        int result = n * n;
        return result;
    }

    public static void main(String[] args) {
        int total = 0;
        for (int i = 0; i < 3; i++) {
            total += square(i);
            System.out.println("round " + i);
        }
        System.out.println("total " + total);
    }
}
