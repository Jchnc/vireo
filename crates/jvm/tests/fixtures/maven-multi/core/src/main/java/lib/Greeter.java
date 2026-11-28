package lib;

public class Greeter {
    private final String greeting;

    public Greeter(String greeting) {
        this.greeting = greeting;
    }

    public String greet(String who) {
        String message = greeting + ", " + who;
        return message;
    }
}
