plugins {
    kotlin("jvm") version "2.4.21"
    application
}

repositories {
    mavenCentral()
}

dependencies {
    implementation("com.google.guava:guava:33.4.0-jre")
    testImplementation(kotlin("test"))
}

application {
    mainClass.set("demo.MainKt")
}

tasks.test {
    useJUnitPlatform()
}
