package demo;

import lib.Greeter;

public class Main {
    public static void main(String[] args) {
        Greeter greeter = new Greeter("Hello");
        System.out.println(greeter.greet("modules"));
    }
}
