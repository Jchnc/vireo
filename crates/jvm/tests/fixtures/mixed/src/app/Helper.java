package app;

public class Helper {
    public static String describe(Shape shape) {
        int area = shape.area();
        String text = shape.label() + " of " + area;
        return text;
    }
}
