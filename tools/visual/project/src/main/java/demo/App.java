package demo;

import java.util.List;

/** Greets every name it is given. */
public final class App {
    private static final String GREETING = "Hello";

    public static void main(String[] args) {
        List<String> names = List.of("Ada", "Linus", "Grace");
        for (String name : names) {
            System.out.println(greet(name));
        }
    }

    // A greeting for one name.
    static String greet(String name) {
        return GREETING + ", " + name + "!";
    }
}
